//! The outline of a session: the transcript in miniature on the right edge,
//! with a box over the part on screen. It is the screen made small: a turn
//! takes in the outline the height it takes in the list, so the box is as big
//! as the viewport and dragging it scrolls evenly, as a code minimap does. A
//! click on a turn outside the box brings its prompt to the top.
//!
//! It is one column of short lines at a fixed pitch, against the right edge:
//! a long one where a prompt is and short ones for what the agent does after
//! it. The long lines count the turns, and the short ones between two of them
//! say how long a turn is. A prompt's line is the color of text and the
//! agent's are grey, wherever they are. Of each kind, what is on screen is the
//! brightest, and the lines fade from the box toward both ends. The whole
//! outline rests a step dimmer, and wakes while the pointer is on it or the
//! session scrolls. Every line lands on whole screen pixels, so it stays sharp
//! at any display scale.
//!
//! The miniature keeps one size and grows down from the top as the session
//! does. Once it fills the lane it is squeezed to fit. It shows only when the
//! session is at least two screens long.
//!
//! The list only knows the height of the rows it has drawn, so a row not seen
//! yet is given the height its content should take and corrected once drawn.
//!
//! It costs little by design: a row's model is rebuilt only when its entries
//! change, the layout is kept until a height changes, and one canvas paints it.

use crate::ui::Type;
use gpui::{BorderStyle, Bounds, DispatchPhase, ListOffset, canvas, fill, quad, size};

use super::*;

/// The lane the pointer reaches, and the room the list leaves it when the
/// session is too narrow to hold it in its margin.
const LANE_W: f32 = 12.;
const LANE_ROOM: f32 = 20.;
const LANE_INSET: f32 = 12.;
const LANE_RIGHT: f32 = 4.;
/// A mark is a line this tall, against the right of the lane: long for a
/// prompt, short for the rest.
const MARK_H: f32 = 2.;
const MARK_W: f32 = 4.;
const PROMPT_W: f32 = 10.;
const MARK_RIGHT: f32 = 1.;
/// From one mark to the next: a line of text while the miniature still fits,
/// closer once it is squeezed.
const PITCH: f32 = 5.;
const PITCH_TIGHT: f32 = 4.;
/// The box never gets too small to take hold of.
const BOX_MIN: f32 = 12.;
/// Lane pixels per pixel of transcript while the miniature still fits: a
/// line of text every five pixels.
const NATURAL: f32 = 0.25;
/// The outline shows from this many screens of transcript on, and stays until
/// the session is well under that, so folding a turn does not flicker it.
const SHOW_AT: f32 = 2.;
const HIDE_AT: f32 = 1.6;
const CARD_W: f32 = 236.;
/// The fade from the box runs to the end of the miniature, and over no less
/// than this, so a short side does not go dark at once.
const REACH: f32 = 160.;
/// How long the outline stays awake after the session last scrolled.
const HOLD: Duration = Duration::from_millis(900);

/// How strongly a kind of mark is drawn, at rest and awake: inside the box, at
/// its edge and at the far end of the fade. `lit` is the turn under the
/// pointer.
struct Tones {
    seen: [f32; 2],
    edge: [f32; 2],
    far: [f32; 2],
    lit: f32,
}

// A prompt's line reads as text and the agent's as grey: each of a prompt's
// tones is above the agent's, so a prompt is the brighter line anywhere. Awake,
// a mark outside the box stays under what the box holds at rest for its kind.
const PROMPTS: Tones = Tones {
    seen: [0.95, 1.],
    edge: [0.62, 0.72],
    far: [0.18, 0.26],
    lit: 1.,
};
const AGENT: Tones = Tones {
    seen: [0.5, 0.6],
    edge: [0.24, 0.32],
    far: [0.03, 0.06],
    lit: 0.72,
};

impl Tones {
    /// The strength of a mark at `y`, with the box over `seen` in a miniature
    /// `extent` tall, `awake` of the way from resting to awake.
    fn at(&self, y: f32, seen: Option<(f32, f32)>, extent: f32, awake: f32) -> f32 {
        let of = |pair: [f32; 2]| pair[0] + (pair[1] - pair[0]) * awake;
        let Some((top, end)) = seen else {
            return of(self.far);
        };
        if y >= top && y <= end {
            return of(self.seen);
        }
        let (away, side) = if y < top {
            (top - y, top)
        } else {
            (y - end, extent - end)
        };
        let t = (away / side.max(REACH)).min(1.);
        // It falls fast out of the box and slows toward the end.
        let t = 1. - (1. - t) * (1. - t);
        of(self.edge) + (of(self.far) - of(self.edge)) * t
    }
}

// What the transcript's pieces measure, to guess the height of a row the list
// has not drawn yet: a line of text, a character, a tool call, the air above a
// prompt and between blocks, and a prompt's bubble.
const LINE: f32 = 20.;
const CHAR_W: f32 = 6.4;
const STEP_H: f32 = 32.;
const TURN_GAP: f32 = 48.;
const BLOCK_GAP: f32 = 12.;
const BUBBLE_W: f32 = 576.;

/// What one list row shows: the height that should take, and its prompt when
/// it has one, as its top and its height in the row's own guessed pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RowModel {
    h: f32,
    prompt: Option<(f32, f32)>,
}

/// The lines `text` takes at `cpl` characters a line.
fn measure(text: &str, cpl: f32) -> f32 {
    let mut lines = 0.0_f32;
    for line in text.split('\n') {
        let len = line.len() as f32;
        // An empty line is the air between two paragraphs.
        lines += if len == 0. { 0.6 } else { (len / cpl).ceil() };
    }
    lines.max(1.)
}

/// Builds a row's model top to bottom.
struct Sketch {
    y: f32,
    prompt: Option<(f32, f32)>,
    /// The width of the transcript's column, and the characters a line holds.
    col_w: f32,
    cpl: f32,
}

impl Sketch {
    fn new(col_w: f32) -> Self {
        let col_w = col_w.max(120.);
        Sketch {
            y: 0.,
            prompt: None,
            col_w,
            cpl: (col_w / CHAR_W).max(20.),
        }
    }

    fn put(&mut self, h: f32, after: f32) {
        self.y += h + after;
    }

    /// A prompt as its bubble shows it: pasted text is a chip, and a long
    /// prompt shows its first lines until it is `open`.
    fn prompt(&mut self, text: &str, first: bool, open: bool) {
        self.y += if first { LINE } else { TURN_GAP };
        // A worker's report: a card as wide as the column for each.
        let reports = crate::agent::swarm::reports(text);
        if !reports.is_empty() {
            let mut h = 0.;
            for r in &reports {
                let shown = folded_prompt(r.message, open);
                let lines = measure(shown.as_deref().unwrap_or(r.message), self.cpl);
                let more = if prompt_is_long(r.message) { 26. } else { 0. };
                h += 36. + lines * LINE + more + 8.;
            }
            self.prompt = Some((self.y, h));
            return self.put(h, BLOCK_GAP);
        }
        let cpl = ((BUBBLE_W.min(self.col_w) - 24.) / CHAR_W).max(20.);
        let (typed, pastes) = crate::agent::attach::split_pastes(text);
        let shown = folded_prompt(&typed, open);
        let mut h = measure(shown.as_deref().unwrap_or(&typed), cpl) * LINE + 16.;
        if !pastes.is_empty() {
            h += 30.;
        }
        if prompt_is_long(&typed) {
            h += 26.;
        }
        self.prompt = Some((self.y, h));
        self.put(h, BLOCK_GAP);
    }

    fn entry(&mut self, e: &Entry) {
        match e {
            Entry::Agent { text } => self.put(measure(text, self.cpl) * LINE, BLOCK_GAP),
            Entry::Tool(_) | Entry::Thought { .. } => self.put(LINE, STEP_H - LINE),
            Entry::Plan { entries } => {
                let rows = entries.len().clamp(1, 12) as f32;
                self.put(44. + 28. * rows, BLOCK_GAP);
            }
            Entry::Notice { .. } | Entry::Compacted { .. } => self.y += 28.,
            Entry::User { .. } | Entry::AutoTurn { .. } | Entry::Unknown(_) => {}
        }
    }

    /// The "Worked for" line a turn's work folds behind.
    fn work_line(&mut self) {
        self.put(LINE, STEP_H - LINE);
    }

    fn done(self) -> RowModel {
        RowModel {
            h: self.y + 8.,
            prompt: self.prompt,
        }
    }
}

/// One mark of the miniature: a long line where a prompt is, a short one
/// otherwise.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    turn: usize,
    /// Its middle, from the top of the lane.
    y: f32,
    prompt: bool,
}

/// A row to lay out: its turn, what it shows and the height it has.
struct Row<'a> {
    turn: usize,
    model: &'a RowModel,
    h: f32,
}

/// The miniature laid out for one lane height.
#[derive(Debug)]
pub(super) struct Laid {
    lane_h: f32,
    /// Screen pixels per pixel: the pitch is a whole number of them.
    scale: f32,
    /// The height of the whole transcript, and lane pixels per pixel of it.
    total: f32,
    k: f32,
    /// The height the miniature takes in the lane, from its top.
    extent: f32,
    /// Where each row starts in the transcript; one more closes the last.
    tops: Vec<f32>,
    row_turn: Vec<usize>,
    marks: Vec<Mark>,
}

/// Lays the rows out from the top of a lane `lane_h` tall. The miniature keeps
/// its natural size while it fits and is squeezed once it would pass the lane.
///
/// The marks run in one column at one pitch: each prompt's line goes where
/// the prompt starts, and short lines fill the way to the next one. A prompt's
/// line never moves up, so squeezed until they no longer fit, a prompt is left
/// out rather than pushed down the lane.
fn lay(rows: &[Row<'_>], footer: f32, lane_h: f32, scale: f32) -> Laid {
    let mut tops = Vec::with_capacity(rows.len() + 1);
    let mut y = 0.0_f32;
    for r in rows {
        tops.push(y);
        y += r.h;
    }
    tops.push(y);
    let total = y + footer;
    let k = if total > 0. {
        (lane_h / total).min(NATURAL)
    } else {
        NATURAL
    };
    let extent = total * k;
    // A pitch of whole screen pixels, so every mark lands on them the same way
    // however the display is scaled.
    let step = if k < NATURAL * 0.8 {
        PITCH_TIGHT
    } else {
        PITCH
    };
    let pitch = ((step * scale).round() / scale).max(MARK_H + 1.);
    // What to draw, top to bottom: each prompt and where its line goes, at the
    // top of the prompt, after what the transcript holds before the first one.
    let lead = rows.first().filter(|r| r.model.prompt.is_none());
    let stops = rows.iter().enumerate().filter_map(|(i, r)| {
        let (top, _) = r.model.prompt?;
        let stretch = if r.model.h > 0. { r.h / r.model.h } else { 1. };
        Some((r.turn, Some((tops[i] + top * stretch) * k + MARK_H / 2.)))
    });
    let parts: Vec<(usize, Option<f32>)> = lead
        .map(|r| (r.turn, None))
        .into_iter()
        .chain(stops)
        .collect();
    let mut marks: Vec<Mark> = Vec::new();
    let next = |marks: &[Mark]| marks.last().map_or(MARK_H / 2., |m| m.y + pitch);
    for (i, &(turn, prompt)) in parts.iter().enumerate() {
        if let Some(want) = prompt {
            let y = want.round().max(next(&marks));
            if y - want <= pitch + MARK_H && y + MARK_H / 2. <= lane_h + 0.5 {
                marks.push(Mark {
                    turn,
                    y,
                    prompt: true,
                });
            }
        }
        // Short lines as far as lets the next prompt land nearest its place.
        let last = match parts.get(i + 1) {
            Some(&(_, Some(prompt))) => prompt - pitch / 2.,
            _ => extent - MARK_H / 2.,
        };
        loop {
            let y = next(&marks);
            if y > last || y + MARK_H / 2. > lane_h + 0.5 {
                break;
            }
            marks.push(Mark {
                turn,
                y,
                prompt: false,
            });
        }
    }
    Laid {
        lane_h,
        scale,
        total,
        k,
        extent,
        tops,
        row_turn: rows.iter().map(|r| r.turn).collect(),
        marks,
    }
}

impl Laid {
    /// The row holding transcript pixel `px`, held inside the rows.
    fn row_of(&self, px: f32) -> Option<usize> {
        let n = self.row_turn.len();
        if n == 0 {
            return None;
        }
        Some(
            self.tops[..n]
                .partition_point(|&top| top <= px)
                .saturating_sub(1),
        )
    }

    /// The turn drawn at `y`, counted from the top of the lane.
    fn turn_at(&self, y: f32) -> Option<usize> {
        if y < 0. || y > self.extent || self.k <= 0. {
            return None;
        }
        Some(self.row_turn[self.row_of(y / self.k)?])
    }

    /// Where `turn` starts in the lane.
    fn turn_y(&self, turn: usize) -> Option<f32> {
        let row = self.row_turn.partition_point(|&t| t < turn);
        (row < self.row_turn.len()).then(|| self.tops[row] * self.k)
    }
}

/// The button held down on the lane.
struct Drag {
    /// Where it went down. A press that never leaves this spot is a click.
    from: Point<Pixels>,
    moved: bool,
    /// How far under the top of the box the pointer holds it, so the box does
    /// not jump under the pointer when the drag starts.
    grip: f32,
    /// It went down on the box: a click there has nowhere to go.
    on_box: bool,
}

/// How awake the outline is: 0 at rest, 1 while the pointer is on it or the
/// session scrolls, eased between the two.
#[derive(Default)]
struct Wake {
    /// When the session last scrolled.
    stirred: Option<Instant>,
    /// Redraws the view once the hold after that scroll is over.
    hold: Option<Task<()>>,
    up: bool,
    /// The level it left when it last turned, and when that was.
    from: f32,
    since: Option<Instant>,
}

impl Wake {
    /// The level at `at`, and whether it is still on its way.
    fn level(&self, at: Instant) -> (f32, bool) {
        let to = if self.up { 1. } else { 0. };
        let Some(since) = self.since else {
            return (to, false);
        };
        // It wakes fast, as a hover does, and settles back slowly.
        let time = if self.up {
            crate::ui::motion::FAST
        } else {
            crate::ui::motion::SLOW
        };
        let t = at.saturating_duration_since(since).as_secs_f32() / time.as_secs_f32();
        if t >= 1. {
            return (to, false);
        }
        let eased = crate::ui::motion::ease_out(t);
        (self.from + (to - self.from) * eased, true)
    }

    /// Turns toward awake or rest when `want` changes, and says where it is.
    /// With motion reduced it is where it is going at once, even mid-way.
    fn step(&mut self, want: bool, at: Instant, reduced: bool) -> (f32, bool) {
        if reduced {
            self.since = None;
        }
        if want != self.up {
            self.from = self.level(at).0;
            self.up = want;
            self.since = (!reduced).then_some(at);
        }
        self.level(at)
    }
}

/// What the outline keeps between frames.
#[derive(Default)]
pub(super) struct Outline {
    /// What each list row shows, row by row.
    models: Vec<RowModel>,
    /// The heights of the rows the list has drawn, and of what follows them.
    measured: RefCell<HashMap<ListRow, f32>>,
    footer: Cell<f32>,
    /// The width the models were made for: text wraps by it.
    col_w: f32,
    laid: RefCell<Option<Rc<Laid>>>,
    /// Where the lane was painted, to tell what the pointer is over.
    at: Cell<Bounds<Pixels>>,
    hover: Option<usize>,
    over_box: bool,
    /// The pointer is on the lane.
    near: bool,
    drag: Option<Drag>,
    /// A row the drag scrolled to before the list had measured it, and how
    /// far into it to go once it has.
    settle: Option<(usize, f32)>,
    /// The session is long enough for the outline to be worth showing.
    shown: bool,
    /// The session is too narrow to hold the lane in its margin, so the list
    /// leaves it room.
    own_room: bool,
    wake: Wake,
    /// How awake it is this frame.
    awake: f32,
    /// The window's screen pixels per pixel.
    scale: Cell<f32>,
}

/// What one frame paints.
struct Frame {
    laid: Rc<Laid>,
    /// The part of the transcript on screen, as lane positions.
    span: Option<(f32, f32)>,
    hover: Option<usize>,
    /// The box is under the pointer or held.
    held: bool,
    dragging: bool,
    settle: bool,
    awake: f32,
}

fn paint(bounds: Bounds<Pixels>, frame: &Frame, window: &mut Window) {
    let laid = &frame.laid;
    // Whole screen pixels, so the marks are as sharp at any display scale.
    let s = window.scale_factor();
    let snap = |v: f32| (v * s).round() / s;
    let (ox, oy) = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0)))
    };
    if let Some((top, end)) = frame.span {
        // The box has an edge only while it is held or about to be.
        let (ground, edge) = if frame.held {
            (theme::border_strong(), theme::border_strong())
        } else {
            let ground =
                crate::ui::motion::mix(theme::fill_hover(), theme::fill_selected(), frame.awake);
            (ground, gpui::transparent_black())
        };
        window.paint_quad(quad(
            rect(snap(ox), snap(oy + top), snap(ox + LANE_W), snap(oy + end)),
            px(LANE_W / 2.),
            ground,
            px(if frame.held { 1. } else { 0. }),
            edge,
            BorderStyle::Solid,
        ));
    }
    let h = (MARK_H * s).round().max(1.) / s;
    let right = snap(ox + LANE_W - MARK_RIGHT);
    for m in &laid.marks {
        let tones = if m.prompt { &PROMPTS } else { &AGENT };
        let tone = if frame.hover == Some(m.turn) {
            tones.lit
        } else {
            tones.at(m.y, frame.span, laid.extent, frame.awake)
        };
        let w = (if m.prompt { PROMPT_W } else { MARK_W } * s).round() / s;
        let top = snap(oy + m.y - MARK_H / 2.);
        window.paint_quad(fill(
            rect(right - w, top, right, top + h),
            theme::text().opacity(tone),
        ));
    }
}

impl ThreadView {
    /// What list row `row` shows: its prompt, the "Worked for" line with the
    /// work behind it when that is open, the plan and the reply.
    fn row_model(&self, row: ListRow, t: &Thread) -> RowModel {
        let turn = row.turn();
        let Some(range) = self.turns.get(turn).cloned() else {
            return RowModel::default();
        };
        let Some(entries) = t.entries().get(range.clone()) else {
            return RowModel::default();
        };
        let live = is_live_turn(turn, &self.turns, t);
        let open = self.open.contains(&range.start);
        let parts = turn_parts(entries, live);
        let body = &entries[parts.body_start..];
        let content = &body[..body.len() - parts.trailing_notices];
        let mut s = Sketch::new(self.outline.col_w);
        let head = |s: &mut Sketch| {
            if let Some(Entry::User { text, .. }) = entries.first().map(|e| e.as_ref()) {
                s.prompt(text, turn == 0, open);
            }
            let auto = matches!(
                entries.first().map(|e| e.as_ref()),
                Some(Entry::AutoTurn { .. })
            );
            if !parts.work.is_empty() || auto {
                s.work_line();
            }
        };
        let tail = |s: &mut Sketch| {
            if let Some(plan) = parts.plan {
                s.entry(&content[plan]);
            }
            for i in parts.reply.clone() {
                s.entry(&content[i]);
            }
            s.y += 28. * (parts.trailing_notices + usize::from(parts.unknown)) as f32;
        };
        match row {
            ListRow::Turn(_) => {
                head(&mut s);
                if live || self.folds.contains(&range.start) {
                    for &i in &parts.work {
                        s.entry(&content[i]);
                    }
                }
                tail(&mut s);
            }
            ListRow::TurnHead(_) => head(&mut s),
            ListRow::TurnPhase { phase, .. } => {
                let phase = self
                    .long_turns
                    .get(&turn)
                    .and_then(|long| long.phases.get(phase));
                if let Some(phase) = phase {
                    for &i in phase.head.iter().chain(&phase.steps) {
                        if let Some(e) = content.get(i) {
                            s.entry(e);
                        }
                    }
                }
            }
            ListRow::TurnTail(_) => tail(&mut s),
        }
        s.done()
    }

    /// Rebuilds the models of the rows holding entry `from` and later; all of
    /// them with `None`. A streamed chunk therefore visits only the last turn,
    /// and the layout is thrown away only when a row really changed.
    pub(super) fn sync_outline(&mut self, from: Option<usize>, cx: &App) {
        let t = self.thread.read(cx);
        let first = match from {
            Some(from) => {
                let turn = self.turns.partition_point(|r| r.end <= from);
                self.rows.partition_point(|r| r.turn() < turn)
            }
            None => 0,
        }
        .min(self.outline.models.len())
        .min(self.rows.len());
        let fresh: Vec<RowModel> = self.rows[first..]
            .iter()
            .map(|&row| self.row_model(row, t))
            .collect();
        if self.outline.models.len() == self.rows.len() && self.outline.models[first..] == fresh {
            return;
        }
        // A row whose content changed off screen has a height nobody measured.
        {
            let mut measured = self.outline.measured.borrow_mut();
            for (i, model) in fresh.iter().enumerate() {
                if self.outline.models.get(first + i) != Some(model) {
                    measured.remove(&self.rows[first + i]);
                }
            }
        }
        self.outline.models.truncate(first);
        self.outline.models.extend(fresh);
        self.outline.laid.take();
        if self.outline.hover.is_some_and(|t| t >= self.turns.len()) {
            self.outline.hover = None;
        }
    }

    /// Forgets every height: the transcript is another one, or wraps anew.
    pub(super) fn reset_outline(&mut self, cx: &App) {
        self.outline.measured.borrow_mut().clear();
        self.outline.footer.set(0.);
        self.outline.settle = None;
        self.outline.drag = None;
        self.sync_outline(None, cx);
    }

    /// Whether the outline shows: only when there is scrolling worth the name.
    fn outline_shown(&self) -> bool {
        self.outline.shown
    }

    /// The height the lane has for the miniature.
    fn outline_lane(&self) -> f32 {
        (self.list.viewport_bounds().size.height.as_f32() - 2. * LANE_INSET).max(0.)
    }

    /// The room the list leaves the lane. Wide sessions have it in their
    /// margin already, so their column stays centered under the composer.
    pub(super) fn outline_room(&mut self, window: &Window, cx: &App) -> Pixels {
        self.outline.scale.set(window.scale_factor());
        let had = if self.outline.own_room { LANE_ROOM } else { 0. };
        let width = self.list.viewport_bounds().size.width.as_f32();
        if width > 0. {
            // Text wraps by the column's width, and so do the guessed heights.
            let col_w = width.min(COLUMN_W) - 12.;
            if (col_w - self.outline.col_w).abs() > 8. {
                self.outline.col_w = col_w;
                self.reset_outline(cx);
            }
        }
        // Worth showing from two screens of transcript on.
        if self.outline_measure() {
            self.outline.laid.take();
        }
        let view_h = self.list.viewport_bounds().size.height.as_f32();
        let screens = if view_h > 0. && !self.turns.is_empty() {
            self.outline_laid(self.outline_lane()).total / view_h
        } else {
            0.
        };
        let least = if self.outline.shown { HIDE_AT } else { SHOW_AT };
        self.outline.shown = screens >= least;
        if !self.outline_shown() {
            self.outline.own_room = false;
            return px(0.);
        }
        if width > 0. {
            self.outline.own_room = width + had < COLUMN_W + 2. * LANE_ROOM;
        }
        self.outline_wake(window, cx);
        px(if self.outline.own_room { LANE_ROOM } else { 0. })
    }

    /// Works out how awake the outline is this frame, and keeps the frames
    /// coming while that changes.
    fn outline_wake(&mut self, window: &Window, cx: &App) {
        let now = Instant::now();
        let o = &mut self.outline;
        let stirred = o
            .wake
            .stirred
            .is_some_and(|at| now.saturating_duration_since(at) < HOLD);
        let want = o.near || o.drag.is_some() || stirred;
        let (level, moving) = o.wake.step(want, now, cx.reduce_motion());
        o.awake = level;
        if moving {
            window.request_animation_frame();
        }
    }

    /// The session scrolled: the outline wakes, and rests again a moment
    /// after the last scroll.
    pub(super) fn outline_stir(&mut self, cx: &mut Context<Self>) {
        if !self.outline.shown {
            return;
        }
        self.outline.wake.stirred = Some(Instant::now());
        self.outline.wake.hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        if !self.outline.wake.up {
            cx.notify();
        }
    }

    /// Takes the heights of the rows the list has laid out. True when one
    /// changed, so the miniature has to be laid out again.
    fn outline_measure(&self) -> bool {
        let mut measured = self.outline.measured.borrow_mut();
        let view = self.list.viewport_bounds();
        let mut changed = false;
        let mut ix = self.list.logical_scroll_top().item_ix;
        while let Some(&row) = self.rows.get(ix) {
            let Some(b) = self.list.bounds_for_item(ix) else {
                return changed;
            };
            let h = b.size.height.as_f32();
            if measured
                .insert(row, h)
                .is_none_or(|old| (old - h).abs() > 0.5)
            {
                changed = true;
            }
            if b.top() > view.bottom() {
                return changed;
            }
            ix += 1;
        }
        // What the list draws after its last row: the status line and asks.
        if let Some(b) = self.list.bounds_for_item(ix) {
            let h = b.size.height.as_f32();
            if (self.outline.footer.replace(h) - h).abs() > 0.5 {
                changed = true;
            }
        }
        changed
    }

    fn outline_laid(&self, lane_h: f32) -> Rc<Laid> {
        let scale = self.outline.scale.get().max(0.5);
        let mut slot = self.outline.laid.borrow_mut();
        if let Some(laid) = &*slot
            && laid.lane_h == lane_h
            && laid.scale == scale
        {
            return laid.clone();
        }
        let measured = self.outline.measured.borrow();
        let rows: Vec<Row<'_>> = self
            .rows
            .iter()
            .zip(&self.outline.models)
            .map(|(row, model)| Row {
                turn: row.turn(),
                model,
                h: measured.get(row).copied().unwrap_or(model.h),
            })
            .collect();
        let laid = Rc::new(lay(&rows, self.outline.footer.get(), lane_h, scale));
        *slot = Some(laid.clone());
        laid
    }

    /// The part of the transcript on screen, in the lane.
    fn outline_box(&self, laid: &Laid) -> Option<(f32, f32)> {
        let view_h = self.list.viewport_bounds().size.height.as_f32();
        if view_h <= 0. || laid.tops.is_empty() {
            return None;
        }
        let top = self.list.logical_scroll_top();
        let row = top.item_ix.min(laid.tops.len() - 1);
        let scroll = laid.tops[row] + top.offset_in_item.as_f32();
        let (a, b) = (
            scroll * laid.k,
            ((scroll + view_h) * laid.k).min(laid.extent),
        );
        if b - a >= BOX_MIN {
            return Some((a, b));
        }
        let a = ((a + b - BOX_MIN) / 2.).clamp(0., (laid.extent - BOX_MIN).max(0.));
        Some((a, a + BOX_MIN))
    }

    /// Runs after the list is laid out, so the box is where the list is now.
    fn outline_frame(&self, bounds: Bounds<Pixels>) -> Frame {
        self.outline.at.set(bounds);
        if self.outline_measure() {
            self.outline.laid.take();
        }
        let laid = self.outline_laid(self.outline_lane());
        Frame {
            span: self.outline_box(&laid),
            laid,
            hover: self.outline.hover,
            held: self.outline.over_box || self.outline.drag.is_some(),
            dragging: self.outline.drag.is_some(),
            settle: self.outline.settle.is_some(),
            awake: self.outline.awake,
        }
    }

    /// Where `at` falls in the lane, and whether that is on the box.
    fn outline_spot(&self, at: Point<Pixels>) -> Option<(Rc<Laid>, f32, bool)> {
        let laid = self.outline.laid.borrow().clone()?;
        let y = (at.y - self.outline.at.get().top()).as_f32();
        let on_box = self
            .outline_box(&laid)
            .is_some_and(|(top, end)| y >= top && y <= end);
        Some((laid, y, on_box))
    }

    fn outline_hover(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        // A drag owns the lane: no card comes and goes under it.
        if self.outline.drag.is_some() {
            return;
        }
        let on_lane = at.filter(|at| self.outline.at.get().contains(at));
        let near = on_lane.is_some();
        let spot = on_lane.and_then(|at| self.outline_spot(at));
        // The box is what is on screen already, so it shows no card.
        let (hover, over_box) = match spot {
            Some((_, _, true)) => (None, true),
            Some((laid, y, false)) => (laid.turn_at(y), false),
            None => (None, false),
        };
        let o = &mut self.outline;
        if hover != o.hover || over_box != o.over_box || near != o.near {
            o.hover = hover;
            o.over_box = over_box;
            o.near = near;
            cx.notify();
        }
    }

    /// Brings the prompt of `turn` to the top.
    pub(super) fn outline_jump(&mut self, turn: usize, cx: &mut Context<Self>) {
        let row = self.rows.partition_point(|r| r.turn() < turn);
        self.outline.settle = None;
        self.go(Goal::Row(row), cx);
    }

    /// Whether the list has measured `row` as it is now.
    pub(super) fn outline_knows(&self, row: &ListRow) -> bool {
        self.outline.measured.borrow().contains_key(row)
    }

    /// The button went down on the lane: a drag starts, or a click.
    fn outline_press(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((laid, y, on_box)) = self.outline_spot(at) else {
            return;
        };
        // Held by the box it keeps its place under the pointer; pressed
        // anywhere else, the box centers on the pointer once it moves.
        let grip = match self.outline_box(&laid) {
            Some((top, _)) if on_box => y - top,
            Some((top, end)) => (end - top) / 2.,
            None => 0.,
        };
        self.outline.drag = Some(Drag {
            from: at,
            moved: false,
            grip,
            on_box,
        });
        self.outline.hover = None;
        cx.notify();
    }

    /// The pointer moved with the button down: the transcript follows it.
    fn outline_drag(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        // The button came up outside the window, where no event said so.
        if ev.pressed_button != Some(MouseButton::Left) {
            self.outline.drag = None;
            cx.notify();
            return;
        }
        let Some(drag) = &mut self.outline.drag else {
            return;
        };
        if !drag.moved && (ev.position.y - drag.from.y).abs() < px(3.) {
            return;
        }
        drag.moved = true;
        let grip = drag.grip;
        let Some(laid) = self.outline.laid.borrow().clone() else {
            return;
        };
        let view_h = self.list.viewport_bounds().size.height.as_f32();
        let top = (ev.position.y - self.outline.at.get().top()).as_f32() - grip;
        let scroll = top / laid.k;
        if scroll >= laid.total - view_h - 1. {
            // Dragged to the end: it follows new content again.
            self.outline.settle = None;
            self.jump_to_bottom(cx);
        } else {
            self.outline_scroll_to(&laid, scroll.max(0.), cx);
        }
    }

    /// The button came up: a press that never moved was a click on a turn.
    fn outline_release(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.outline.drag.take() else {
            return;
        };
        if !drag.moved
            && !drag.on_box
            && let Some((laid, y, _)) = self.outline_spot(drag.from)
            && let Some(turn) = laid.turn_at(y)
        {
            self.outline_jump(turn, cx);
        }
        self.outline_hover(Some(at), cx);
        cx.notify();
    }

    /// Puts transcript pixel `scroll` at the top of the list. A row's height
    /// is known only once the list measured it, so a row reached for the first
    /// time shows its start and settles a frame later.
    fn outline_scroll_to(&mut self, laid: &Laid, scroll: f32, cx: &mut Context<Self>) {
        let Some(row) = laid.row_of(scroll) else {
            return;
        };
        let Some(&key) = self.rows.get(row) else {
            return;
        };
        let inner = (scroll - laid.tops[row]).max(0.);
        let known = self.outline.measured.borrow().contains_key(&key);
        let offset = if known {
            self.outline.settle = None;
            inner
        } else {
            let guessed = laid.tops[row + 1] - laid.tops[row];
            let into = if guessed > 0. { inner / guessed } else { 0. };
            self.outline.settle = Some((row, into.clamp(0., 1.)));
            0.
        };
        self.glide = None;
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(offset),
        });
        self.following = false;
        cx.notify();
    }

    /// Finishes a scroll to a row whose height was not known when it started.
    fn outline_settle(&mut self, cx: &mut Context<Self>) {
        let Some((row, into)) = self.outline.settle.take() else {
            return;
        };
        if self.list.logical_scroll_top().item_ix != row {
            return;
        }
        if let Some(b) = self.list.bounds_for_item(row) {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: b.size.height * into,
            });
            cx.notify();
        }
    }

    /// The lane, as tall as the miniature so that the rest of the edge does
    /// nothing, and the card of the turn the pointer is over.
    pub(super) fn render_outline(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.outline_shown() {
            return Vec::new();
        }
        let extent = self.outline_laid(self.outline_lane()).extent;
        let mut parts = Vec::new();
        if self.outline.own_room {
            // The room the list left is no part of the list: the wheel still
            // scrolls the session there.
            let room = div()
                .id("session-outline-room")
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(LANE_ROOM))
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                    let page = this.list.viewport_bounds().size;
                    let delta = ev.delta.pixel_delta(window.line_height(), page);
                    this.glide = None;
                    this.list.scroll_by(-delta.y);
                    this.following = this.list.is_following_tail();
                    this.outline_stir(cx);
                    cx.notify();
                }));
            parts.push(room.into_any_element());
        }
        let (this, held) = (cx.entity(), cx.entity());
        let lane = crate::ui::labelled(
            div().id("session-outline"),
            gpui::Role::Button,
            t!("agent-view-outline-name"),
        )
        .absolute()
        .top(px(LANE_INSET))
        .h(px(extent))
        .right(px(LANE_RIGHT))
        .w(px(LANE_W))
        .cursor_pointer()
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
            this.outline_hover(Some(ev.position), cx);
        }))
        .on_hover(cx.listener(|this, over: &bool, _, cx| {
            if !*over {
                this.outline_hover(None, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.outline_press(ev.position, cx);
            }),
        )
        .child(
            canvas(
                move |bounds, _, cx| this.read(cx).outline_frame(bounds),
                move |bounds, frame, window, _| {
                    paint(bounds, &frame, window);
                    if frame.settle {
                        let view = held.clone();
                        window.on_next_frame(move |_, cx| {
                            view.update(cx, |this, cx| this.outline_settle(cx));
                        });
                    }
                    if !frame.dragging {
                        return;
                    }
                    // A drag goes on wherever the pointer is, off the lane
                    // too, and nothing under it reacts meanwhile.
                    let view = held.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            view.update(cx, |this, cx| this.outline_drag(ev, cx));
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            held.update(cx, |this, cx| this.outline_release(ev.position, cx));
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .size_full(),
        );
        let lane = crate::ui::motion::enter(
            lane,
            "session-outline-in",
            crate::ui::motion::From::Above,
            0.,
            crate::ui::motion::BASE,
        );
        parts.push(lane.into_any_element());
        parts.extend(self.render_outline_card(cx));
        parts
    }

    /// The prompt of the turn under the pointer, with its number, its time
    /// and what the turn took.
    fn render_outline_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let turn = self.outline.hover?;
        let laid = self.outline.laid.borrow().clone()?;
        let range = self.turns.get(turn)?.clone();
        let t = self.thread.read(cx);
        let entries = t.entries().get(range)?;
        let Entry::User { text, at, .. } = entries.first()?.as_ref() else {
            return None;
        };
        // Prompts are counted: a turn the agent took by itself is not one, nor
        // is a first turn with no prompt when the transcript starts mid-session.
        let number = self.turns[..turn]
            .iter()
            .filter(|r| {
                matches!(
                    t.entries().get(r.start).map(|e| e.as_ref()),
                    Some(Entry::User { .. })
                )
            })
            .count()
            + 1;
        // A worker's report is named, not read out as the prompt it came as.
        let shown = match swarm_cards::reports_line(text) {
            Some(line) => line,
            None => crate::redact::chat_text(text).0.into_owned(),
        };
        let mut line: String = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((cut, _)) = line.char_indices().nth(200) {
            line.truncate(cut);
            line.push('…');
        }
        let steps = entries
            .iter()
            .filter(|e| matches!(e.as_ref(), Entry::Tool(_)))
            .count();
        let failed = entries
            .iter()
            .filter(|e| matches!(e.as_ref(), Entry::Tool(c) if c.status == ToolStatus::Failed))
            .count();
        let plural = |n: usize, one: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {one}s")
            }
        };
        let mut took = Vec::new();
        if steps > 0 {
            took.push(plural(steps, "step"));
        }
        if failed > 0 {
            took.push(plural(failed, "error"));
        }
        let top = (LANE_INSET + laid.turn_y(turn)? - 9.)
            .min(LANE_INSET + laid.lane_h - 72.)
            .max(4.);
        Some(
            div()
                .absolute()
                .top(px(top))
                .right(px(LANE_RIGHT + LANE_W + 6.))
                .w(px(CARD_W))
                .px(crate::ui::sp(10.))
                .py(crate::ui::sp(8.))
                .rounded(crate::ui::rad(crate::ui::RADIUS))
                .border_1()
                .border_color(theme::border())
                .bg(theme::dialog())
                .flex()
                .flex_col()
                .gap(crate::ui::sp(4.))
                .ty(Type::Caption)
                .text_color(theme::text_muted())
                .child(div().line_clamp(3).text_ellipsis().child(line))
                .child(
                    div()
                        .flex()
                        .gap(crate::ui::sp(8.))
                        .font_family(theme::FONT_MONO)
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(format!("{number:02}"))
                        .child(crate::when::clock(*at))
                        .child(div().flex_1())
                        .child(took.join(" · ")),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion;

    fn agent(len: usize) -> Entry {
        Entry::Agent {
            text: "a".repeat(len),
        }
    }

    fn turn(reply_chars: usize) -> RowModel {
        let mut s = Sketch::new(640.);
        s.prompt("Fix the tooltip", false, false);
        s.work_line();
        s.entry(&agent(reply_chars));
        s.done()
    }

    /// Where the line of a `turn()` row starting at `top` belongs in the lane.
    fn prompt_place(top: f32, scale: f32, k: f32) -> f32 {
        (top + TURN_GAP * scale) * k + MARK_H / 2.
    }

    fn air(w: &[Mark]) -> f32 {
        w[1].y - w[0].y - MARK_H
    }

    #[test]
    fn a_row_is_as_tall_as_what_it_shows() {
        // 640 px hold 100 characters a line.
        assert_eq!(measure(&"a".repeat(250), 100.), 3.);
        assert_eq!(measure("one\n\ntwo", 100.), 2.6);
        let short = turn(80);
        let long = turn(800);
        // Seven more lines of reply are seven lines more of height.
        assert_eq!(long.h - short.h, 7. * LINE);
        // The prompt sits under the air above it, one line tall.
        assert_eq!(short.prompt, Some((TURN_GAP, LINE + 16.)));
        // A prompt of two lines is a line taller.
        let mut s = Sketch::new(640.);
        s.prompt("one\ntwo", true, false);
        assert_eq!(s.done().prompt, Some((LINE, 2. * LINE + 16.)));
        // A long prompt is as tall as the lines it shows folded, and as all of
        // them once open. Pasted text is a chip, whatever it holds.
        let note = "a line of a long handoff note\n".repeat(200);
        let height = |text: &str, open: bool| {
            let mut s = Sketch::new(640.);
            s.prompt(text, true, open);
            s.done().prompt.unwrap().1
        };
        assert_eq!(height(&note, false), 6. * LINE + 16. + 26.);
        assert!(height(&note, true) > 150. * LINE);
        let pasted = format!("look at this\n<pasted-text>{note}</pasted-text>");
        assert_eq!(height(&pasted, false), LINE + 16. + 30.);
    }

    #[test]
    fn the_first_prompt_line_is_at_the_top_however_tall_its_prompt() {
        // A session that starts with a long prompt opened in full.
        let mut s = Sketch::new(640.);
        s.prompt(&"a line of a long handoff note\n".repeat(200), true, true);
        s.work_line();
        s.entry(&agent(400));
        let (first, next) = (s.done(), turn(80));
        let rows = [
            Row {
                turn: 0,
                model: &first,
                h: first.h,
            },
            Row {
                turn: 1,
                model: &next,
                h: next.h,
            },
        ];
        let laid = lay(&rows, 0., 600., 1.);
        let m = laid.marks[0];
        assert!(m.prompt && m.turn == 0);
        assert!(m.y <= LINE * laid.k + MARK_H);
        // Its prompt is drawn under its line, as short lines.
        assert!(laid.marks[1..].iter().take(10).all(|m| !m.prompt));
    }

    #[test]
    fn the_miniature_keeps_its_size_and_the_rows_in_proportion() {
        let (a, b) = (turn(80), turn(800));
        let rows = [
            Row {
                turn: 0,
                model: &a,
                h: a.h,
            },
            Row {
                turn: 1,
                model: &b,
                // The list measured this row at twice what was guessed.
                h: b.h * 2.,
            },
        ];
        let laid = lay(&rows, 40., 600., 1.);
        assert_eq!(laid.total, a.h + b.h * 2. + 40.);
        // It fits, so it keeps its natural size and leaves the rest of the lane.
        assert_eq!(laid.k, NATURAL);
        assert_eq!(laid.extent, laid.total * NATURAL);
        assert_eq!(laid.tops, [0., a.h, a.h + b.h * 2.]);
        // A long line a prompt, each where its prompt starts.
        let prompts: Vec<&Mark> = laid.marks.iter().filter(|m| m.prompt).collect();
        assert_eq!(prompts.iter().map(|m| m.turn).collect::<Vec<_>>(), [0, 1]);
        assert!(laid.marks[0].prompt);
        assert_eq!(prompts[0].y, prompt_place(0., 1., NATURAL).round());
        assert!((prompts[1].y - prompt_place(a.h, 2., NATURAL)).abs() <= PITCH);
        // One column to the end of the miniature. The air after a mark is the
        // same, but for a prompt's line that waits for its place.
        assert!(
            laid.marks
                .windows(2)
                .all(|w| (PITCH - MARK_H..2. * PITCH).contains(&air(w)))
        );
        let last = laid.marks.last().unwrap();
        assert!(!last.prompt && last.y > laid.extent - PITCH - MARK_H);
        assert!(laid.marks.iter().all(|m| m.y <= laid.extent));
        // A point in the lane is the turn drawn there.
        assert_eq!(laid.turn_at(0.), Some(0));
        assert_eq!(laid.turn_at(a.h * laid.k + 1.), Some(1));
        assert_eq!(laid.turn_at(laid.extent - 1.), Some(1));
        // Under the miniature there is nothing to point at.
        assert_eq!(laid.turn_at(laid.extent + 1.), None);
        assert_eq!(laid.turn_y(1), Some(a.h * laid.k));
        assert_eq!(laid.row_of(a.h + 5.), Some(1));
    }

    #[test]
    fn what_comes_before_the_first_prompt_is_drawn_too() {
        // A transcript that starts mid-session: a reply with no prompt above.
        let mut s = Sketch::new(640.);
        s.entry(&agent(800));
        let (orphan, next) = (s.done(), turn(80));
        let rows = [
            Row {
                turn: 0,
                model: &orphan,
                h: orphan.h,
            },
            Row {
                turn: 1,
                model: &next,
                h: next.h,
            },
        ];
        let laid = lay(&rows, 0., 600., 1.);
        assert!(!laid.marks[0].prompt && laid.marks[0].turn == 0);
        assert_eq!(laid.marks.iter().filter(|m| m.prompt).count(), 1);
    }

    #[test]
    fn a_long_session_is_squeezed_and_never_paints_more_than_fits() {
        let model = turn(4000);
        let rows: Vec<Row<'_>> = (0..400)
            .map(|turn| Row {
                turn,
                model: &model,
                h: model.h,
            })
            .collect();
        let laid = lay(&rows, 0., 760., 1.);
        assert_eq!(laid.tops.len(), 401);
        assert_eq!(laid.extent, 760.);
        assert!(laid.marks.len() as f32 <= 760. / PITCH_TIGHT + 1.);
        assert!(laid.marks.iter().all(|m| m.y + MARK_H / 2. <= 760.5));
        // The marks keep their air however many prompts there are.
        assert!(
            laid.marks
                .windows(2)
                .all(|w| air(w) >= PITCH_TIGHT - MARK_H)
        );
        // More prompts than fit: some are left out, and no prompt's line is far from
        // its own.
        let prompts: Vec<&Mark> = laid.marks.iter().filter(|m| m.prompt).collect();
        assert!(prompts.len() > 100 && prompts.len() < 400);
        assert!(prompts.iter().all(|m| {
            let late = m.y - prompt_place(laid.tops[m.turn], 1., laid.k);
            late > -1. && late <= PITCH_TIGHT + MARK_H
        }));
    }

    #[test]
    fn every_mark_lands_on_whole_screen_pixels_at_any_scale() {
        let model = turn(800);
        let rows: Vec<Row<'_>> = (0..12)
            .map(|turn| Row {
                turn,
                model: &model,
                h: model.h,
            })
            .collect();
        for scale in [1., 1.25, 1.5, 1.2, 2.] {
            let laid = lay(&rows, 0., 600., scale);
            // A prompt's line starts where its prompt is; after it, the
            // short lines keep a step of whole screen pixels.
            let steps: Vec<f32> = laid
                .marks
                .windows(2)
                .filter(|w| !w[1].prompt)
                .map(|w| (w[1].y - w[0].y) * scale)
                .collect();
            assert!(!steps.is_empty());
            assert!(steps.iter().all(|s| (s - s.round()).abs() < 1e-3));
        }
    }

    #[test]
    fn marks_fade_from_the_box_and_what_is_on_screen_stays_the_brightest() {
        let (seen, extent) = (Some((300., 400.)), 800.);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
        for tones in [&PROMPTS, &AGENT] {
            let at = |y: f32, awake: f32| tones.at(y, seen, extent, awake);
            assert!(close(at(350., 0.), tones.seen[0]));
            // Fainter the farther from the box, on both sides, down to the
            // far tone at the ends.
            assert!(at(299., 0.) < at(350., 0.));
            assert!(at(150., 0.) < at(299., 0.));
            assert!(at(600., 0.) < at(401., 0.));
            assert!(close(at(0., 0.), tones.far[0]));
            assert!(close(at(800., 0.), tones.far[0]));
            // Awake it is a step up, and still under what is on screen.
            assert!(at(299., 1.) > at(299., 0.));
            assert!(at(299., 1.) < at(350., 0.));
            // A short side fades as slowly as a long one, so it stays well
            // above the far tone.
            let near_top = Some((40., 140.));
            let (edge, far) = (tones.edge[0], tones.far[0]);
            assert!(tones.at(0., near_top, 800., 0.) > far + (edge - far) / 2.);
        }
    }

    #[test]
    fn a_prompt_is_brighter_than_the_agent_everywhere() {
        let extent = 800.;
        for seen in [None, Some((300., 400.)), Some((0., 100.))] {
            for awake in [0., 0.5, 1.] {
                for y in (0..=800).step_by(10).map(|y| y as f32) {
                    let prompt = PROMPTS.at(y, seen, extent, awake);
                    let agent = AGENT.at(y, seen, extent, awake);
                    assert!(prompt > agent + 0.1, "y {y}, awake {awake}");
                }
            }
        }
    }

    // Under the pointer an agent line still stands out from the box, and
    // stays under a prompt.
    const _: () = assert!(PROMPTS.lit > AGENT.lit && AGENT.lit > AGENT.seen[1]);

    #[test]
    fn the_outline_wakes_fast_and_settles_back() {
        let start = Instant::now();
        let mut w = Wake::default();
        assert_eq!(w.step(false, start, false), (0., false));
        assert_eq!(w.step(true, start, false), (0., true));
        let (mid, moving) = w.step(true, start + motion::FAST / 2, false);
        assert!(mid > 0.5 && mid < 1. && moving);
        assert_eq!(w.step(true, start + motion::FAST, false), (1., false));
        let later = start + Duration::from_secs(2);
        assert_eq!(w.step(false, later, false), (1., true));
        assert_eq!(w.step(false, later + motion::SLOW, false), (0., false));
        // With motion reduced it switches at once.
        assert_eq!(w.step(true, later + motion::SLOW, true), (1., false));
        // Reduced mid-way, it stops where it was going.
        let again = later + Duration::from_secs(2);
        assert_eq!(w.step(false, again, false), (1., true));
        assert_eq!(w.step(false, again + motion::SLOW / 4, true), (0., false));
    }
}
