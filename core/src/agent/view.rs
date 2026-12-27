//! The transcript of a [`Thread`] in a chat layout: user bubbles on the right,
//! the agent's work folded behind a "Worked for 12s" line once a turn settles,
//! and the reply as markdown below.
//!
//! The list is virtualized per turn. Streaming only remeasures the live turn;
//! a settled transcript does no work until something changes.

use crate::ui::{Type, Typography as _};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, App, AppContext as _, Bounds, ClickEvent, ClipboardItem, Context, Div,
    ElementId, Entity, EventEmitter, FocusHandle, Focusable, FollowMode, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, StyledText, Subscription, Task, TextRun, Transformation, Window, anchored,
    deferred, div, font, linear_color_stop, linear_gradient, list, point, px, radians,
};

use super::diff::{self, LineKind};
use super::markdown::{self, Block, Doc, Fade, MdStyle};
use super::plan_block::{self, BlockAction, BlockHost};
use super::search::{self, Find, Spot};
use super::secret::SecretRequest;
use super::selection::{SelText, TextMap};
use super::shell_diff::ShellChange;
use super::thread::{
    AskUserRequest, CheckAnswer, Entry, NoticeMark, NoticePlace, PermissionRequest, PlanEntry,
    PlanStatus, RewindPlan, Thread, ThreadEvent, ThreadStatus, ToolCall, ToolContent, ToolStatus,
};
use super::{AgentKind, launch};
use crate::highlight::LineSpans;
use crate::input::{InputEvent, TextInput};
use crate::keychain::{self, Known};
use crate::mascot::{Mascot, Mood};
use crate::t;
use crate::theme::{self, FontSans as _};
use crate::ui::{hover_icon, icon};

mod anim;
mod arakun_cmd;
mod artifact_cards;
mod asks;
mod cards;
mod diffs;
mod find_bar;
mod footer;
mod images;
mod jump;
mod live_work;
mod note_box;
mod outline;
mod swarm_cards;
mod tool_rows;
mod unread;

// Free helpers the split-out parts of the transcript share.
use anim::*;
use artifact_cards::*;
use asks::*;
pub use cards::permission_asks;
use cards::*;
use diffs::*;
use jump::Goal;
pub use swarm_cards::{SwarmSeen, TicketNow, WorkerSeen, standing_mark};
use tool_rows::*;

const COLUMN_W: f32 = 896.;
/// The raccoon perched on the composer: 48 px and up use the detailed parts.
const MASCOT_W: f32 = 64.;
const PREVIEW_LINES: usize = 120;
const OUTPUT_LINES: usize = 40;
/// Steps after which a live phase shows in a window pinned to its newest step.
const LIVE_WINDOW_STEPS: usize = 10;
const LIVE_WINDOW_H: f32 = 280.;
/// How long streamed-in words take to fade in.
const FADE: Duration = Duration::from_millis(360);

fn red() -> Hsla {
    theme::error().into()
}

/// What waits on the user: a permission, a question.
fn amber() -> Hsla {
    theme::needs_you()
}

fn fmt_elapsed(ms: u64) -> String {
    let secs = ((ms + 500) / 1000).max(1);
    if secs < 60 {
        format!("{secs}s")
    } else if secs.is_multiple_of(60) {
        format!("{}m", secs / 60)
    } else {
        format!("{}m {}s", secs / 60, secs % 60)
    }
}

/// What a working turn waits on while its calls run: the subagents it
/// started, or the command it ran. None while it writes or thinks.
fn waiting_on(content: &[Arc<Entry>], cwd: &Path) -> Option<(String, Option<String>)> {
    let running: Vec<&ToolCall> = content
        .iter()
        .filter_map(|e| match &**e {
            Entry::Tool(t)
                if t.parent.is_none()
                    && matches!(t.status, ToolStatus::Pending | ToolStatus::InProgress) =>
            {
                Some(t)
            }
            _ => None,
        })
        .collect();
    let agents = running.iter().filter(|t| t.is_subagent()).count();
    if agents > 0 {
        return Some((
            t!("agent-view-waiting-agents", count = agents).to_string(),
            None,
        ));
    }
    let cmds: Vec<&&ToolCall> = running.iter().filter(|t| t.kind == "execute").collect();
    match cmds.as_slice() {
        [] => None,
        [t] => Some(match tool_rows::wait_limit(t) {
            Some(tool_rows::Wait::Sleep(_)) => (t!("agent-view-waiting-timer").to_string(), None),
            _ => {
                let label = tool_rows::tool_label(t, cwd, true, false);
                // `arakun check` and the like say it all in their action.
                let cmd = if label.target.trim().is_empty() {
                    label.action.to_lowercase()
                } else {
                    label.target.lines().next().unwrap_or("").trim().to_string()
                };
                let cmd = cmd.as_str();
                (
                    t!("agent-view-waiting-command").to_string(),
                    Some(crate::redact::chat_text(cmd).0.into_owned()),
                )
            }
        }),
        many => Some((
            t!("agent-view-waiting-commands", count = many.len()).to_string(),
            None,
        )),
    }
}

/// Whether the view redraws on a timer: the session works or waits, or
/// work that is to end runs on, a worker's turn (`workers`) too. A dev server
/// left in the background would otherwise keep it redrawing for as long as
/// it runs.
fn ticks_for(status: &ThreadStatus, work: &[super::LiveWork], workers: bool) -> bool {
    matches!(
        status,
        ThreadStatus::Working | ThreadStatus::NeedsInput | ThreadStatus::Connecting
    ) || work.iter().any(|w| !w.open_ended)
        // The line above the input counts their time.
        || workers
}

fn fmt_clock(unix: u64) -> String {
    match crate::schedule::local(unix) {
        Some(tm) => format!("{:02}:{:02}", tm.hour, tm.minute),
        None => String::new(),
    }
}

fn rel_path(path: &Path, cwd: &Path) -> String {
    path.strip_prefix(cwd)
        .ok()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Drops parsed messages from `from` on whose entry is no longer a message. A
/// shrink resets the view, but a sync can replace entries in place without one.
/// Entries before `from` did not change, so a streamed chunk visits only the tail.
fn keep_docs_of<T>(docs: &mut HashMap<usize, T>, entries: &[Arc<Entry>], from: usize) {
    for (ix, entry) in entries.iter().enumerate().skip(from) {
        if !matches!(&**entry, Entry::Agent { .. } | Entry::Thought { .. }) {
            docs.remove(&ix);
        }
    }
}

/// Expanded turns with more than this many phases split into one `gpui::list`
/// row per phase so long threads virtualize instead of laying out thousands of
/// items in a single list item.
const VIRTUALIZE_PHASES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TurnSlice {
    Whole,
    Head,
    Tail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ListRow {
    Turn(usize),
    TurnHead(usize),
    TurnPhase { turn: usize, phase: usize },
    TurnTail(usize),
}

impl ListRow {
    fn turn(self) -> usize {
        match self {
            Self::Turn(t)
            | Self::TurnHead(t)
            | Self::TurnPhase { turn: t, .. }
            | Self::TurnTail(t) => t,
        }
    }
}

struct LongTurn {
    range: Range<usize>,
    live: bool,
    body_start: usize,
    content_len: usize,
    phases: Vec<Phase>,
}

fn is_live_turn(turn: usize, turns: &[Range<usize>], t: &Thread) -> bool {
    let start = turns.get(turn).map(|r| r.start);
    (start.is_some() && t.turn_entry() == start)
        || (t.is_busy() && turn + 1 == turns.len() && t.turn_entry().is_none())
}

fn build_rows(
    turns: &[Range<usize>],
    t: &Thread,
    folds: &HashSet<usize>,
) -> (Vec<ListRow>, HashMap<usize, LongTurn>) {
    build_rows_from(turns, t.entries(), |ti| is_live_turn(ti, turns, t), folds)
}

fn build_rows_from(
    turns: &[Range<usize>],
    all_entries: &[Arc<Entry>],
    is_live: impl Fn(usize) -> bool,
    folds: &HashSet<usize>,
) -> (Vec<ListRow>, HashMap<usize, LongTurn>) {
    let mut rows = Vec::with_capacity(turns.len());
    let mut long_turns = HashMap::new();
    for (ti, range) in turns.iter().enumerate() {
        let live = is_live(ti);
        let show_work = live || folds.contains(&range.start);
        if show_work {
            let entries = &all_entries[range.clone()];
            let parts = turn_parts(entries, live);
            let body = &entries[parts.body_start..];
            let content = &body[..body.len() - parts.trailing_notices];
            if !parts.work.is_empty() {
                let phases = phases_of(content, &parts.work);
                if phases.len() > VIRTUALIZE_PHASES {
                    let count = phases.len();
                    rows.push(ListRow::TurnHead(ti));
                    for phase in 0..count {
                        rows.push(ListRow::TurnPhase { turn: ti, phase });
                    }
                    rows.push(ListRow::TurnTail(ti));
                    long_turns.insert(
                        ti,
                        LongTurn {
                            range: range.clone(),
                            live,
                            body_start: parts.body_start,
                            content_len: content.len(),
                            phases,
                        },
                    );
                    continue;
                }
            }
        }
        rows.push(ListRow::Turn(ti));
    }
    (rows, long_turns)
}

/// A turn runs from a prompt, or from where the agent went on by itself, to
/// the next one.
fn turns_of(entries: &[Arc<Entry>]) -> Vec<Range<usize>> {
    let mut turns = Vec::new();
    let mut start = 0;
    for (i, e) in entries.iter().enumerate() {
        if turn_stamp(e).is_some() && i > start {
            turns.push(start..i);
            start = i;
        }
    }
    if start < entries.len() {
        turns.push(start..entries.len());
    }
    turns
}

/// Answers being put together for a pending AskUser questionnaire.
struct AskState {
    tool_call_id: String,
    /// Picked option indices, per question.
    picked: Vec<Vec<usize>>,
    /// A free-text answer per question.
    inputs: Vec<Entity<TextInput>>,
    /// Per input, whether a password question's field shows what was typed.
    revealed: Vec<bool>,
    _subs: Vec<Subscription>,
}

/// The inputs of the secret card on show (`request_secret`).
struct SecretState {
    id: u64,
    inputs: Vec<Entity<TextInput>>,
    /// Per input, whether it shows what was typed.
    revealed: Vec<bool>,
    /// Why the last Save did not go through.
    error: Option<SharedString>,
    /// Save for this project as well, under the name in `name`.
    keep: bool,
    name: Entity<TextInput>,
    /// The inputs take password manager references, not values.
    manager: bool,
    /// A read from the password manager is under way; the card waits.
    reading: bool,
    /// What the last Check found, when it worked.
    note: Option<SharedString>,
    /// Set once the keychain said it can take the secret.
    keychain: Option<KeychainForm>,
    _subs: Vec<Subscription>,
}

impl SecretState {
    fn to_keychain(&self) -> Option<&KeychainForm> {
        self.keychain.as_ref().filter(|k| k.on)
    }
}

/// "Save to keychain" on the secret card. The name is the card's.
struct KeychainForm {
    on: bool,
    /// The secret's id, the same when a save is tried again.
    id: String,
    variable: Entity<TextInput>,
    hosts: Entity<TextInput>,
    /// What the fields were last filled in for.
    filled: Option<&'static Known>,
}

/// The key a registry agent's sign-in takes, typed in the session footer.
struct KeyForm {
    /// Per variable the agent reads: its name, label, input and whether the
    /// input shows what was typed.
    fields: Vec<(String, SharedString, Entity<TextInput>, bool)>,
    /// Why the last Save did not go through.
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

/// A selection in one markdown surface, in its [`TextMap`] numbering.
struct Selection {
    surface: usize,
    anchor: usize,
    head: usize,
    dragging: bool,
    moved: bool,
}

impl Selection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// Errors listed under a notice; the agent gets them all.
const NOTICE_PLACES: usize = 5;

/// The selectable surface of the spec-mode plan card (entries use their index).
const PLAN_SURFACE: usize = usize::MAX;

/// Where the surfaces of workers' reports begin, far above any entry's index.
const REPORT_SURFACES: usize = 1 << (usize::BITS - 1);

/// The surface of the `k`-th report in entry `ix`: a prompt can hold several,
/// and each card's text is selected by itself.
fn report_surface(ix: usize, k: usize) -> usize {
    REPORT_SURFACES | (ix << 16) | k
}

pub enum ThreadViewEvent {
    /// Inline code naming a file that exists was clicked, with the line it
    /// pointed at (`src/a.rs:42`).
    OpenFile(PathBuf, Option<usize>),
    /// "Open artifact" on the row of a page the agent wrote in `artifacts/`:
    /// show it in the Artifacts tab.
    OpenArtifact(PathBuf),
    /// Selected text was added to the chat with a note (maybe empty).
    AddNote {
        surface: usize,
        range: Range<usize>,
        quote: String,
        note: String,
    },
    /// An Agent call's subagent was asked for, by its id; `None` asks for the list.
    OpenSubagent(Option<String>),
    /// A session this one started, or one that reported to it, was asked
    /// for by its id.
    OpenSession(String),
    /// Connect on a service's card in a plan or ```connect block.
    Connect { service: String },
    /// "Tell us what happened" under an agent's error: the report sent for it,
    /// if any, and the agent.
    TellUs {
        error_event: Option<String>,
        agent: String,
    },
    /// The user takes back the first prompt, which the agent never got.
    EditUnsent,
    /// The user came back to unread turns worth a recap: `agent` should
    /// answer `prompt` once with `model`, and the answer go to
    /// [`ThreadView::set_recap`] with `from`.
    Recap {
        from: usize,
        agent: AgentKind,
        model: String,
        prompt: String,
        /// Set once nobody waits for the recap: the agent writing it stops.
        stop: Arc<std::sync::atomic::AtomicBool>,
    },
}

/// Ctrl+F over the conversation: prompts, replies, and thoughts.
struct Search {
    input: Entity<TextInput>,
    query: String,
    /// Every match as (entry, index among that entry's matches), in reading order.
    hits: Vec<(usize, usize)>,
    current: Option<usize>,
    /// The transcript changed since `hits` was counted.
    stale: bool,
    /// Where focus was before the search opened.
    restore: Option<FocusHandle>,
    /// What showing the current match opened, closed again when it moves on.
    revealed: Option<Revealed>,
    _sub: Subscription,
}

/// What [`ThreadView::reveal_entry`] opened: only what was closed before.
struct Revealed {
    turn: usize,
    fold: Option<usize>,
    /// A phase group and how it was set by hand before.
    phase: Option<(usize, Option<bool>)>,
    row: Option<usize>,
}

/// The note box opened by "Add to message" on a selection.
struct NoteBox {
    surface: usize,
    range: Range<usize>,
    quote: String,
    input: Entity<TextInput>,
    at: Point<Pixels>,
    _sub: Subscription,
}

impl EventEmitter<ThreadViewEvent> for ThreadView {}

pub struct ThreadView {
    thread: Entity<Thread>,
    can_tell_us: bool,
    ask: Option<AskState>,
    secret: Option<SecretState>,
    key_form: Option<KeyForm>,
    /// The parsed spec-mode plan on screen, keyed by its text.
    plan_md: RefCell<Option<(String, Rc<Vec<Block>>)>>,
    /// Per plan block: what was checked off when its change note was written,
    /// and the note, while no prompt has taken it yet.
    plan_notes: HashMap<String, (BTreeSet<String>, String)>,
    /// See [`ThreadView::set_block_scope`]; the agent's session id until set.
    block_scope: Option<String>,
    /// The title and description of each artifact page a card shows.
    artifact_meta: RefCell<HashMap<PathBuf, PageMeta>>,
    list: ListState,
    turns: Vec<Range<usize>>,
    rows: Vec<ListRow>,
    long_turns: HashMap<usize, LongTurn>,
    /// The transcript in miniature on the right edge.
    outline: outline::Outline,
    markdown: HashMap<usize, Rc<Doc>>,
    /// Text pieces of every markdown surface rendered, for selection.
    maps: RefCell<HashMap<usize, Rc<TextMap>>>,
    /// Per markdown surface: its text length each time it grew, and when.
    arrivals: HashMap<usize, Vec<(usize, Instant)>>,
    /// A surface is mid-fade, so another frame is wanted.
    fading: bool,
    selection: Option<Selection>,
    /// Where the selection's toolbar shows (the mouse-up point), once a drag ends.
    menu_at: Option<Point<Pixels>>,
    note: Option<NoteBox>,
    /// Annotated ranges per surface, from notes waiting in the composer.
    marks: HashMap<usize, Vec<Range<usize>>>,
    /// The Spacing setting the list's turns were measured at: turn heights
    /// follow it, and the list re-measures only on a width change.
    spacing: f32,
    search: Option<Search>,
    /// Where the current match was laid out, to scroll it into view.
    spot: Spot,
    /// The entry being scrolled to from outside the transcript: its row says
    /// in `spot` where it is.
    going_to: Option<usize>,
    /// Frames waited for the current match to be laid out.
    settle_tries: u8,
    /// Phase groups opened or closed by hand, by their first entry.
    phase_open: HashMap<usize, bool>,
    /// The scroll of the live phase's window, by its first entry.
    live_scroll: Option<(usize, ScrollHandle)>,
    open: HashSet<usize>,
    /// Tool calls that read a secret file whose output the user chose to see.
    revealed: HashSet<String>,
    folds: HashSet<usize>,
    /// Turns whose changes are shown under their "Worked for" line, by first entry.
    changes_open: HashSet<usize>,
    /// The swarm around this session, as the shell last handed it over.
    swarm: SwarmSeen,
    /// Turns whose start card lists every worker, by first entry.
    starts_open: HashSet<usize>,
    focus: FocusHandle,
    restore_focus: Option<FocusHandle>,
    following: bool,
    /// The agent wrote more while the view was scrolled away from the end.
    new_below: bool,
    travel: Option<jump::Travel>,
    jump: jump::Jump,
    /// Where the transcript was drawn, for what is drawn inside it: the list
    /// can't be asked while it lays out its rows.
    jump_view: Bounds<Pixels>,
    /// The window is in front. Loops hold still behind other windows, so
    /// they draw no frames there.
    active: bool,
    /// Entries and folds still on their way in.
    entrances: Arrivals,
    /// The transcript easing down to a new entry, while it follows the end.
    glide: Option<Glide>,
    /// Redraws the live turn's elapsed time while the agent works.
    tick: Option<Task<()>>,
    /// True once `render` has painted the last notification. While false,
    /// streaming updates coalesce instead of re-measuring and notifying a
    /// hidden view (or re-running multiple times within one frame).
    rendered: bool,
    pending_reset: bool,
    pending_from: Option<usize>,
    pending_status: bool,
    /// The raccoon, shown by the shell perched on the composer under this session.
    mascot: Entity<Mascot>,
    /// How tall the pinned question and the line of live work drew, which
    /// the raccoon sits on top of when a question is pinned, and the height
    /// it was last told.
    above_input: Rc<Cell<f32>>,
    perched_on: f32,
    /// Where the turns the user has not seen start.
    unread: unread::Unread,
    /// Secrets the user clicked to see here, forgotten when the view closes.
    shown: HashSet<String>,
    /// The selection holds a hidden secret and Copy asked what to copy.
    copy_asks: bool,
    _subs: Vec<Subscription>,
}

impl Drop for ThreadView {
    fn drop(&mut self) {
        for value in &self.shown {
            crate::redact::forget(value);
        }
    }
}

/// Shows the secrets a chat hides when they are clicked, in one view.
#[derive(Clone)]
pub(super) struct Reveal(gpui::WeakEntity<ThreadView>);

impl Reveal {
    /// `d`, which shows `hidden` hidden, made to show them when clicked.
    /// Redacted mode shows no secret, so there `d` stays as it is.
    pub(super) fn on(&self, d: gpui::Stateful<Div>, hidden: Vec<String>) -> gpui::Stateful<Div> {
        if hidden.is_empty() || crate::redact::on() {
            return d;
        }
        let view = self.0.clone();
        crate::ui::labelled(d, gpui::Role::Button, t!("agent-view-show-secret"))
            .cursor_pointer()
            .tooltip(crate::ui::tip_text(t!("agent-view-show-secret")))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |this, cx| this.reveal(hidden.clone(), cx));
            })
    }

    /// `d` with `text` in it, its secrets hidden until clicked.
    pub(super) fn text(&self, d: gpui::Stateful<Div>, text: &str) -> gpui::Stateful<Div> {
        let (shown, hidden) = crate::redact::chat_text(text);
        self.on(d.child(shown.into_owned()), hidden)
    }
}

impl ThreadView {
    /// Whether a failed session offers "Tell us what happened". The shell turns
    /// it off when feedback cannot be sent.
    pub fn set_can_tell_us(&mut self, on: bool) {
        self.can_tell_us = on;
    }

    /// The id Arakun saves the session under, which plan blocks key their
    /// checkboxes by. The agent's own id can change when a session it can't
    /// load again starts over.
    pub fn set_block_scope(&mut self, scope: String) {
        self.block_scope = Some(scope);
    }

    pub fn new(thread: Entity<Thread>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let turns = turns_of(thread.read(cx).entries());
        let seen = thread.read(cx).entries().len();
        let folds = HashSet::new();
        let (rows, long_turns) = build_rows(&turns, thread.read(cx), &folds);
        let list = ListState::new(rows.len() + 1, ListAlignment::Top, px(800.));
        list.set_follow_mode(FollowMode::Tail);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |ev, _, cx| {
            let following = ev.is_following_tail;
            let _ = weak.update(cx, |this, cx| {
                // The user scrolls: the glide gives way, and stops holding the end.
                this.glide = None;
                this.travel = None;
                this.outline_stir(cx);
                if this.following != following {
                    this.following = following;
                    this.new_below &= !following;
                    cx.notify();
                }
            });
        });
        let subs = vec![
            cx.subscribe_in(&thread, window, |this, source, ev, window, cx| {
                this.thread_event(source, ev, window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                this.active = window.is_window_active();
                this.sync_tick(window, cx);
                cx.notify();
            }),
        ];
        let mut this = ThreadView {
            thread,
            can_tell_us: true,
            ask: None,
            secret: None,
            key_form: None,
            plan_md: RefCell::new(None),
            plan_notes: HashMap::new(),
            block_scope: None,
            artifact_meta: RefCell::default(),
            list,
            turns,
            rows,
            long_turns,
            outline: outline::Outline::default(),
            markdown: HashMap::new(),
            maps: RefCell::new(HashMap::new()),
            arrivals: HashMap::new(),
            fading: false,
            selection: None,
            menu_at: None,
            note: None,
            marks: HashMap::new(),
            spacing: crate::ui::space_scale(),
            search: None,
            spot: Rc::new(Cell::new(None)),
            going_to: None,
            settle_tries: 0,
            phase_open: HashMap::new(),
            live_scroll: None,
            open: HashSet::new(),
            revealed: HashSet::new(),
            folds,
            changes_open: HashSet::new(),
            swarm: SwarmSeen::default(),
            starts_open: HashSet::new(),
            focus: cx.focus_handle(),
            restore_focus: None,
            following: true,
            new_below: false,
            travel: None,
            jump: Default::default(),
            jump_view: Default::default(),
            active: window.is_window_active(),
            entrances: Arrivals::new(seen),
            glide: None,
            tick: None,
            rendered: true,
            pending_reset: false,
            pending_from: None,
            pending_status: false,
            shown: HashSet::new(),
            copy_asks: false,
            mascot: cx.new(|cx| Mascot::new(MASCOT_W, cx).dancer().shy()),
            above_input: Rc::new(Cell::new(0.)),
            perched_on: 0.,
            unread: unread::Unread::default(),
            _subs: subs,
        };
        this.sync_outline(None, cx);
        this.sync_mascot(cx);
        this.sync_tick(window, cx);
        this.sync_ask(window, cx);
        this.sync_secret(window, cx);
        this
    }

    pub fn thread(&self) -> &Entity<Thread> {
        &self.thread
    }

    /// Highlights the quotes of notes that are waiting to be sent.
    pub fn set_marks(&mut self, marks: Vec<(usize, Range<usize>)>, cx: &mut Context<Self>) {
        let mut by_surface: HashMap<usize, Vec<Range<usize>>> = HashMap::new();
        for (surface, range) in marks {
            by_surface.entry(surface).or_default().push(range);
        }
        if by_surface != self.marks {
            self.marks = by_surface;
            self.list.remeasure();
            cx.notify();
        }
    }

    fn clear_selection(&mut self) -> bool {
        self.menu_at = None;
        self.copy_asks = false;
        self.selection.take().is_some()
    }

    /// Scrolls to the newest content and follows it again.
    pub fn jump_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.glide = None;
        self.list.scroll_to_end();
        self.list.set_follow_mode(FollowMode::Tail);
        self.following = true;
        self.new_below = false;
        cx.notify();
    }

    /// Scrolls most of a screen up or down; a little stays, to keep the place.
    pub fn scroll_page(&mut self, down: bool, cx: &mut Context<Self>) {
        let page = f32::from(self.list.viewport_bounds().size.height) * 0.85;
        if !down {
            self.list.pause_following_tail();
            self.following = false;
        }
        self.go(Goal::By(if down { page } else { -page }), cx);
    }

    /// Puts the prompt before or after the one on screen at the top of the
    /// view. After the last one it goes to the end and follows again.
    pub fn go_to_prompt(&mut self, forward: bool, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        // Pressed again on the way to a prompt, it goes on from that one.
        let (row, arrived) = match self.travel.map(|t| t.goal) {
            Some(Goal::Row(row)) => (row, true),
            _ => (top.item_ix, top.offset_in_item <= px(1.)),
        };
        let Some(turn) = self
            .rows
            .get(row.min(self.rows.len().saturating_sub(1)))
            .map(|r| r.turn())
        else {
            return;
        };
        let at_start = arrived && self.rows.partition_point(|r| r.turn() < turn) == row;
        match prompt_step(turn, at_start, self.turns.len(), forward) {
            Some(turn) => self.outline_jump(turn, cx),
            None => self.glide_to_latest(cx),
        }
    }

    fn is_live(&self, turn: usize, t: &Thread) -> bool {
        let start = self.turns.get(turn).map(|r| r.start);
        (start.is_some() && t.turn_entry() == start)
            || (t.is_busy() && turn + 1 == self.turns.len() && t.turn_entry().is_none())
    }

    /// A prompt's text, its secrets hidden until clicked.
    fn user_text(&self, ix: usize, shown: String, cx: &Context<Self>) -> AnyElement {
        let (shown, hidden) = match crate::redact::in_chat(&shown) {
            Some(m) => (m.text, m.hidden.into_iter().map(|h| h.value).collect()),
            None => (shown, Vec::new()),
        };
        let text = self.user_text_found(ix, shown);
        if hidden.is_empty() || crate::redact::on() {
            return text;
        }
        Self::reveal_handle(cx)
            .on(div().id(("user-secret", ix)), hidden)
            .child(text)
            .into_any_element()
    }

    /// A prompt's text, its code in mono and the search matches painted.
    fn user_text_found(&self, ix: usize, shown: String) -> AnyElement {
        let (shown, code) = prompt_text(&shown);
        let styled = |text: SharedString| {
            let styled = StyledText::new(text.clone());
            if code.is_empty() {
                styled
            } else {
                styled.with_runs(prompt_runs(text.len(), &code))
            }
        };
        let find = self.find_for(ix);
        let hits = find
            .as_ref()
            .map(|f| search::find_all(&shown, f.query))
            .unwrap_or_default();
        let (Some(find), false) = (find, hits.is_empty()) else {
            if code.is_empty() {
                return shown.into_any_element();
            }
            return styled(shown.into()).into_any_element();
        };
        let text = SharedString::from(shown);
        let styled = styled(text.clone());
        let layout = styled.layout().clone();
        SelText::new(
            styled.into_any_element(),
            text,
            layout,
            Rc::new(Cell::new(None)),
            Vec::new(),
            None,
            theme::mix(0.08),
            theme::mix(0.5),
        )
        .hits(hits, find.current, find.spot)
        .into_any_element()
    }

    fn thread_event(
        &mut self,
        _: &Entity<Thread>,
        ev: &ThreadEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = &mut self.search
            && matches!(ev, ThreadEvent::EntriesChanged { .. } | ThreadEvent::Reset)
        {
            s.stale = true;
        }
        // Coalesce high-frequency updates while a notification is still pending
        // paint (multiple chunks in one frame, or a background tab not on screen).
        if !self.rendered {
            match ev {
                ThreadEvent::EntriesChanged { from } => {
                    if !self.pending_reset {
                        self.pending_from =
                            Some(self.pending_from.map_or(*from, |prev| prev.min(*from)));
                    }
                    return;
                }
                ThreadEvent::Reset => {
                    self.pending_reset = true;
                    self.pending_from = None;
                    return;
                }
                ThreadEvent::StatusChanged
                | ThreadEvent::Changed
                | ThreadEvent::SubagentsChanged { .. } => {
                    self.pending_status = true;
                    if !self.is_busy_for_tick(cx) {
                        self.tick = None;
                    }
                    return;
                }
                _ => {}
            }
        }
        match ev {
            ThreadEvent::EntriesChanged { from } => self.apply_entries_changed(*from, cx),
            ThreadEvent::Reset => self.apply_reset(cx),
            ThreadEvent::StatusChanged => self.apply_status_changed(window, cx),
            ThreadEvent::NeedsPermission => {
                self.remeasure_footer();
                self.sync_ask(window, cx);
                self.sync_secret(window, cx);
                if self.thread.read(cx).pending_permission().is_some()
                    && !self.focus.is_focused(window)
                {
                    self.restore_focus = window.focused(cx);
                    window.focus(&self.focus, cx);
                }
            }
            ThreadEvent::Changed => {
                self.remeasure_footer();
                self.sync_ask(window, cx);
                self.sync_secret(window, cx);
            }
            ThreadEvent::RewindChanged { entry } => self.remeasure_entry(*entry, cx),
            // A background subagent keeps the timers ticking after the turn.
            ThreadEvent::SubagentsChanged { .. } => self.sync_tick(window, cx),
            _ => {}
        }
        self.sync_mascot(cx);
        self.rendered = false;
        cx.notify();
    }

    fn apply_entries_changed(&mut self, from: usize, cx: &mut Context<Self>) {
        let t = self.thread.read(cx);
        let (len, at_work) = (t.entries().len(), t.is_busy());
        if self.entrances.entries_now(len, at_work, Instant::now()) {
            self.start_glide(cx);
        }
        self.new_below |= !self.following;
        keep_docs_of(&mut self.markdown, self.thread.read(cx).entries(), from);
        self.sync_turns(from, cx);
    }

    fn apply_reset(&mut self, cx: &mut Context<Self>) {
        self.markdown.clear();
        self.arrivals.clear();
        self.maps.borrow_mut().clear();
        self.selection = None;
        self.menu_at = None;
        self.note = None;
        self.phase_open.clear();
        self.open.clear();
        self.folds.clear();
        self.changes_open.clear();
        let t = self.thread.read(cx);
        self.entrances.reset(t.entries().len());
        self.glide = None;
        self.turns = turns_of(t.entries());
        let (rows, long_turns) = build_rows(&self.turns, t, &self.folds);
        self.rows = rows;
        self.long_turns = long_turns;
        self.list.reset(self.rows.len() + 1);
        self.list.set_follow_mode(FollowMode::Tail);
        self.reset_outline(cx);
    }

    fn apply_status_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rows(None, cx);
        self.remeasure_footer();
        if let Some(last) = self.turns.len().checked_sub(1) {
            self.remeasure_turn_rows(last);
        }
        self.sync_tick(window, cx);
        self.sync_ask(window, cx);
        self.sync_secret(window, cx);
    }

    fn flush_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reset = std::mem::take(&mut self.pending_reset);
        let from = self.pending_from.take();
        let status = std::mem::take(&mut self.pending_status);
        if reset {
            self.apply_reset(cx);
        } else if let Some(from) = from {
            self.apply_entries_changed(from, cx);
        }
        if status {
            self.apply_status_changed(window, cx);
        }
        if reset || from.is_some() || status {
            self.sync_mascot(cx);
        }
        if self.tick.is_none() && self.is_busy_for_tick(cx) {
            self.sync_tick(window, cx);
        }
    }

    fn is_busy_for_tick(&self, cx: &App) -> bool {
        let t = self.thread.read(cx);
        let workers = self.live_workers().next().is_some();
        t.is_starting() || ticks_for(&t.status(), &t.live_work(), workers)
    }

    pub fn mascot(&self) -> Entity<Mascot> {
        self.mascot.clone()
    }

    fn sync_mascot(&self, cx: &mut Context<Self>) {
        let t = self.thread.read(cx);
        let mood = match t.status() {
            _ if t.is_starting() => Mood::Working,
            // Starting up is not a turn: no "done" hop once it connects.
            ThreadStatus::Connecting | ThreadStatus::Idle => Mood::Idle,
            ThreadStatus::NeedsInput => Mood::Waiting,
            ThreadStatus::Error(_) => Mood::Error,
            ThreadStatus::Working => match t.entries().last().map(Arc::as_ref) {
                Some(Entry::Tool(_) | Entry::Agent { .. } | Entry::Plan { .. }) => Mood::Working,
                _ => Mood::Thinking,
            },
        };
        // It sits on top of the cards above the composer, never over them.
        let perch = self.queue_height(cx) + self.perched_on;
        self.mascot.update(cx, |m, _| {
            m.set_mood(mood);
            m.set_perch(perch);
        });
    }

    fn sync_turns(&mut self, from: usize, cx: &mut Context<Self>) {
        self.turns = turns_of(self.thread.read(cx).entries());
        self.sync_rows(Some(from), cx);
    }

    pub(super) fn sync_rows(&mut self, remeasure_from: Option<usize>, cx: &App) {
        let (new_rows, new_long) = build_rows(&self.turns, self.thread.read(cx), &self.folds);
        let old_len = self.rows.len();
        let new_len = new_rows.len();
        let prefix = self
            .rows
            .iter()
            .zip(new_rows.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let max_suffix = old_len.min(new_len) - prefix;
        let suffix = self.rows[prefix..]
            .iter()
            .rev()
            .zip(new_rows[prefix..].iter().rev())
            .take(max_suffix)
            .take_while(|(a, b)| a == b)
            .count();
        let spliced = prefix + suffix < old_len || prefix + suffix < new_len;
        let splice_end = new_len - suffix;
        if spliced {
            self.list
                .splice(prefix..old_len - suffix, splice_end - prefix);
        }
        self.rows = new_rows;
        self.long_turns = new_long;
        if let Some(entry) = remeasure_from
            && let Some(row_ix) = self.row_for_entry(entry, cx)
        {
            self.list.remeasure_items(row_ix..self.rows.len());
        }
        self.sync_outline(remeasure_from, cx);
    }

    pub(super) fn row_start_entry(&self, row_ix: usize) -> Option<usize> {
        let row = *self.rows.get(row_ix)?;
        match row {
            ListRow::Turn(t) | ListRow::TurnHead(t) => self.turns.get(t).map(|r| r.start),
            ListRow::TurnPhase { turn, phase } => {
                let lt = self.long_turns.get(&turn)?;
                let p = lt.phases.get(phase)?;
                let rel = p.head.or_else(|| p.steps.first().copied()).unwrap_or(0);
                Some(lt.range.start + lt.body_start + rel)
            }
            ListRow::TurnTail(t) => self.long_turns.get(&t).map_or_else(
                || self.turns.get(t).map(|r| r.start),
                |lt| {
                    let after_phases = lt
                        .phases
                        .last()
                        .and_then(|p| p.steps.last().copied().or(p.head))
                        .map_or(0, |i| i + 1);
                    Some(lt.range.start + lt.body_start + after_phases)
                },
            ),
        }
    }

    pub(super) fn row_for_entry(&self, entry: usize, cx: &App) -> Option<usize> {
        let turn = self.turns.iter().position(|t| t.contains(&entry))?;
        if let Some(lt) = self.long_turns.get(&turn) {
            let base = lt.range.start + lt.body_start;
            if entry < base {
                return self.rows.iter().position(|r| *r == ListRow::TurnHead(turn));
            }
            let mut rel = entry - base;
            if rel < lt.content_len {
                // Nested subagent tool calls render inside their parent Agent phase.
                let entries = self.thread.read(cx).entries();
                if let Some(content) = entries.get(base..base + lt.content_len)
                    && let Some(Entry::Tool(tc)) = content.get(rel).map(Arc::as_ref)
                    && let Some(parent_id) = tc.parent.as_deref()
                    && let Some(parent_rel) = content
                        .iter()
                        .position(|e| matches!(&**e, Entry::Tool(p) if p.id == parent_id))
                {
                    rel = parent_rel;
                }
                if let Some(pi) = lt
                    .phases
                    .iter()
                    .position(|p| p.head == Some(rel) || p.steps.contains(&rel))
                {
                    return self
                        .rows
                        .iter()
                        .position(|r| *r == ListRow::TurnPhase { turn, phase: pi });
                }
            }
            return self.rows.iter().position(|r| *r == ListRow::TurnTail(turn));
        }
        self.rows.iter().position(|r| *r == ListRow::Turn(turn))
    }

    pub(super) fn remeasure_turn_rows(&mut self, turn: usize) {
        let Some(first) = self.rows.iter().position(|r| r.turn() == turn) else {
            return;
        };
        let last = self
            .rows
            .iter()
            .rposition(|r| r.turn() == turn)
            .unwrap_or(first);
        self.list.remeasure_items(first..last + 1);
    }

    pub(super) fn remeasure_entry(&mut self, entry: usize, cx: &App) {
        if let Some(row_ix) = self.row_for_entry(entry, cx) {
            self.list.remeasure_items(row_ix..row_ix + 1);
        }
    }

    fn sync_tick(&mut self, window: &Window, cx: &mut Context<Self>) {
        // A background subagent's timer runs on after the turn ends.
        let busy = self.is_busy_for_tick(cx);
        if !(busy && window.is_window_active()) {
            self.tick = None;
            return;
        }
        if self.tick.is_some() {
            return;
        }
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        // Hidden views never clear `rendered`; stop ticking until rendered again.
                        if !this.rendered {
                            this.tick = None;
                            return false;
                        }
                        this.rendered = false;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn markdown_for(&mut self, ix: usize, text: &str) -> Rc<Doc> {
        let doc = self
            .markdown
            .entry(ix)
            .or_insert_with(|| Rc::new(Doc::parse(text)));
        if !doc.is_current(text) {
            Rc::make_mut(doc).update(text);
        }
        doc.clone()
    }

    /// A selectable markdown surface for entry `ix`.
    fn surface(&mut self, ix: usize, text: &str, st: MdStyle, cx: &Context<Self>) -> AnyElement {
        let doc = self.markdown_for(ix, text);
        let fade = self.fade_for(ix, text.len());
        self.surface_faded(ix, &doc.blocks, st, fade.as_ref(), self.find_for(ix), cx)
    }

    /// The fade for text that grew to `len`: each recent growth a span whose
    /// opacity rises with its age. Text seen for the first time does not fade.
    fn fade_for(&mut self, ix: usize, len: usize) -> Option<Fade> {
        let now = Instant::now();
        let settled = now.checked_sub(FADE).unwrap_or(now);
        let rec = self
            .arrivals
            .entry(ix)
            .or_insert_with(|| vec![(len, settled)]);
        let last = rec.last().map_or(0, |r| r.0);
        if len > last {
            rec.push((len, now));
        } else if len < last {
            *rec = vec![(len, settled)];
        }
        while rec.len() > 1 && rec[1].1.elapsed() >= FADE {
            rec.remove(0);
        }
        let spans: Vec<(usize, usize, f32)> = rec
            .windows(2)
            .filter_map(|w| {
                let age = w[1].1.elapsed().as_secs_f32() / FADE.as_secs_f32();
                (age < 1.).then(|| {
                    let eased = 1. - (1. - age).powi(2);
                    (len - w[0].0, len - w[1].0, 0.12 + 0.88 * eased)
                })
            })
            .collect();
        if spans.is_empty() {
            return None;
        }
        self.fading = true;
        Some(Fade(spans))
    }

    fn surface_of(
        &self,
        ix: usize,
        blocks: &[Block],
        st: MdStyle,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.surface_faded(ix, blocks, st, None, None, cx)
    }

    fn surface_faded(
        &self,
        ix: usize,
        blocks: &[Block],
        st: MdStyle,
        fade: Option<&Fade>,
        find: Option<Find>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let map = self.maps.borrow_mut().entry(ix).or_default().clone();
        let view = cx.entity().downgrade();
        let on_image: markdown::ImageClick = Rc::new(move |image, ev, window, cx| {
            let image = image.clone();
            let modifiers = ev.modifiers();
            let _ = view.update(cx, |this, cx| {
                this.click_image(image, &modifiers, window, cx)
            });
        });
        let selection = self
            .selection
            .as_ref()
            .filter(|s| s.surface == ix)
            .map(Selection::range);
        div()
            .id(("surface", ix))
            .min_w_0()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.select_start(ix, ev, window, cx)
                }),
            )
            .child(markdown::render(
                ("md", ix),
                blocks,
                st,
                &map,
                selection,
                self.marks.get(&ix).map_or(&[][..], Vec::as_slice),
                Some(self.thread.read(cx).cwd()),
                // A server's files are not here: only their copies are shown.
                Some(self.thread.read(cx))
                    .filter(|t| t.is_remote())
                    .map(|t| t.fetched_images()),
                fade,
                find,
                true,
                Some(on_image),
                self.block_host(ix, cx).as_ref(),
            ))
            .into_any_element()
    }

    /// What a plan block in entry `ix` reports to. The session's id keeps the
    /// key the same after the session is reopened. A plan in a report is its
    /// worker's, so nothing here answers it.
    fn block_host(&self, ix: usize, cx: &Context<Self>) -> Option<BlockHost> {
        if ix >= REPORT_SURFACES {
            return None;
        }
        let session = match &self.block_scope {
            Some(s) => s.as_str(),
            None => self.thread.read(cx).session_id()?,
        };
        let weak = cx.weak_entity();
        Some(BlockHost {
            scope: format!("{session}/{ix}"),
            on: Rc::new(move |action, _, cx| {
                let _ = weak.update(cx, |this, cx| this.block_action(action, cx));
            }),
        })
    }

    fn block_action(&mut self, action: BlockAction, cx: &mut Context<Self>) {
        match action {
            BlockAction::Connect { service } => cx.emit(ThreadViewEvent::Connect { service }),
            BlockAction::Toggled {
                block,
                title,
                before,
            } => {
                let after = plan_block::state::done(&block);
                let pending = self.plan_notes.remove(&block);
                let note = self.thread.update(cx, |t, _| {
                    // A note no prompt took yet is replaced, so it says the
                    // change since the agent last heard, not each click.
                    let baseline = match pending {
                        Some((base, note)) if t.remove_note(&note) => base,
                        _ => before,
                    };
                    let note = plan_block::change_note(&title, &baseline, &after)?;
                    t.add_note(note.clone());
                    Some((baseline, note))
                });
                if let Some(note) = note {
                    self.plan_notes.insert(block, note);
                }
                cx.notify();
            }
        }
    }

    fn select_start(
        &mut self,
        surface: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(map) = self.maps.borrow().get(&surface).cloned() else {
            return;
        };
        let Some(at) = map.hit(ev.position) else {
            return;
        };
        let range = match ev.click_count {
            2 => map.word_at(at),
            n if n >= 3 => map.piece_at(at),
            _ => at..at,
        };
        self.menu_at = None;
        self.copy_asks = false;
        self.selection = Some(Selection {
            surface,
            anchor: range.start,
            head: range.end,
            dragging: ev.click_count == 1,
            moved: ev.click_count > 1,
        });
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn select_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(sel) = self.selection.as_mut().filter(|s| s.dragging) else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            sel.dragging = false;
            return;
        }
        let map = self.maps.borrow().get(&sel.surface).cloned();
        if let Some(at) = map.and_then(|m| m.hit(ev.position))
            && at != sel.head
        {
            sel.head = at;
            sel.moved = true;
            cx.notify();
        }
    }

    fn select_end(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(sel) = self.selection.as_mut() else {
            return;
        };
        let was_click = sel.dragging && !sel.moved;
        sel.dragging = false;
        if !was_click {
            if !sel.range().is_empty() && self.menu_at.is_none() && self.note.is_none() {
                self.menu_at = Some(ev.position);
                cx.notify();
            }
            return;
        }
        let secret = self
            .maps
            .borrow()
            .get(&sel.surface)
            .and_then(|m| m.secret_at(sel.head));
        if let Some(secret) = secret.filter(|_| !crate::redact::on()) {
            self.reveal(vec![secret], cx);
            return;
        }
        let file = self
            .maps
            .borrow()
            .get(&sel.surface)
            .and_then(|m| m.file_at(sel.head));
        if let Some(file) = file
            && let Some(path) = self.resolve_file(&file, cx)
        {
            cx.emit(ThreadViewEvent::OpenFile(path, markdown::file_line(&file)));
        }
    }

    /// What a notice points at (a failing check's errors), each opening its file at the line.
    fn notice_places(
        &self,
        ix: usize,
        places: &[NoticePlace],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if places.is_empty() {
            return None;
        }
        let mut col = div()
            .flex()
            .flex_col()
            .pl(crate::ui::sp(12.))
            .pt(crate::ui::sp(2.))
            .ty(Type::Label);
        for (k, place) in places.iter().take(NOTICE_PLACES).enumerate() {
            let target = self.resolve_file(&place.path, cx);
            let row = div()
                .id(("notice-place", ix * 32 + k))
                .flex()
                .gap(crate::ui::sp(8.))
                .min_w_0()
                .px(crate::ui::sp(6.))
                .py(crate::ui::sp(1.))
                .rounded(crate::ui::rad(4.))
                .child(
                    div()
                        .flex_none()
                        .font_family(theme::FONT_MONO)
                        .text_color(if target.is_some() {
                            markdown::link_color()
                        } else {
                            theme::text_subtle()
                        })
                        .child(format!("{}:{}", place.path, place.line)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::text_subtle())
                        .child(place.message.clone()),
                );
            col = col.child(match target {
                Some(path) => {
                    let line = place.line as usize;
                    row.cursor_pointer()
                        .hover(|s| s.bg(theme::fill_selected()))
                        .role(gpui::Role::Button)
                        .aria_label(t!("agent-view-open-file-named", file = place.path.clone()))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ThreadViewEvent::OpenFile(path.clone(), Some(line)))
                        }))
                }
                None => row,
            });
        }
        if places.len() > NOTICE_PLACES {
            let more = places.len() - NOTICE_PLACES;
            col = col.child(
                div()
                    .px(crate::ui::sp(6.))
                    .text_color(theme::text_faint())
                    .child(t!("agent-view-notice-more-places", count = more)),
            );
        }
        Some(col.into_any_element())
    }

    /// A file reference from the transcript as an existing file, relative to the session.
    fn resolve_file(&self, name: &str, cx: &App) -> Option<PathBuf> {
        let name = markdown::file_path(name);
        let path = if let Some(rest) = name.strip_prefix("~/") {
            std::env::home_dir()?.join(rest)
        } else {
            self.thread.read(cx).cwd().join(name)
        };
        path.is_file().then_some(path)
    }

    /// The selected text; with `plain`, the secrets hidden in it as they are.
    fn selected_text(&self, plain: bool) -> Option<String> {
        let sel = self.selection.as_ref()?;
        let range = sel.range();
        if range.is_empty() {
            return None;
        }
        let text = self.maps.borrow().get(&sel.surface)?.text_in(range, plain);
        (!text.is_empty()).then_some(text)
    }

    /// Whether the selection takes in a secret the chat hides.
    fn selection_hides_secret(&self) -> bool {
        self.selection.as_ref().is_some_and(|sel| {
            self.maps
                .borrow()
                .get(&sel.surface)
                .is_some_and(|m| m.hides_in(sel.range()))
        })
    }

    /// Copies the selection. When it holds a hidden secret, the selection's
    /// menu asks first whether to copy the secret or the text as shown.
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection_hides_secret() && self.menu_at.is_some() {
            self.copy_asks = true;
            cx.notify();
            return;
        }
        // Without the menu to ask in, the copy is the text as shown.
        if let Some(text) = self.selected_text(false) {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(text),
            );
        }
    }

    /// Shows `values` in this view until it closes.
    fn reveal(&mut self, values: Vec<String>, cx: &mut Context<Self>) {
        if crate::redact::on() {
            return;
        }
        for value in values {
            if !self.shown.contains(&value) {
                crate::redact::show(&value);
                self.shown.insert(value);
            }
        }
        // Shown text can wrap differently from the stars it replaces.
        self.list.remeasure();
        cx.notify();
    }

    fn reveal_handle(cx: &Context<Self>) -> Reveal {
        Reveal(cx.weak_entity())
    }

    fn toggle_open(&mut self, entry: usize, cx: &mut Context<Self>) {
        let open = !self.open.remove(&entry);
        if open {
            self.open.insert(entry);
        }
        self.opened(Fold::Row, entry, open);
        self.remeasure_entry(entry, cx);
        cx.notify();
    }

    fn toggle_fold(&mut self, turn_start: usize, cx: &mut Context<Self>) {
        let open = !self.folds.remove(&turn_start);
        if open {
            self.folds.insert(turn_start);
        }
        self.opened(Fold::Work, turn_start, open);
        self.sync_rows(Some(turn_start), cx);
        cx.notify();
    }

    fn remeasure_last(&mut self) {
        if let Some(last) = self.turns.len().checked_sub(1) {
            self.remeasure_turn_rows(last);
        }
        self.remeasure_footer();
    }

    /// The footer shows what the agent waits on when no turn does.
    fn remeasure_footer(&mut self) {
        let n = self.rows.len();
        self.list.remeasure_items(n..n + 1);
    }

    /// Keeps the answer state in step with the questionnaire the thread is waiting on.
    fn sync_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.thread.read(cx).pending_question().map(|q| {
            let secret: Vec<bool> = q.questions.iter().map(|q| q.secret).collect();
            (q.tool_call_id.clone(), secret)
        });
        match pending {
            None => {
                if self.ask.take().is_some() {
                    self.remeasure_last();
                }
            }
            Some((id, secret)) if self.ask.as_ref().is_none_or(|a| a.tool_call_id != id) => {
                let n = secret.len();
                // Redacted mode masks every answer, not only a password.
                let inputs: Vec<Entity<TextInput>> = secret
                    .iter()
                    .map(|&secret| {
                        cx.new(|cx| {
                            let input = TextInput::new(t!("agent-view-type-answer"), cx);
                            if secret {
                                input.secret()
                            } else {
                                input.redacted()
                            }
                        })
                    })
                    .collect();
                let subs = inputs
                    .iter()
                    .map(|input| {
                        cx.subscribe_in(input, window, |this, _, ev: &InputEvent, _, cx| match ev {
                            InputEvent::Submit => this.submit_answers(cx),
                            InputEvent::Changed => cx.notify(),
                            _ => {}
                        })
                    })
                    .collect();
                self.ask = Some(AskState {
                    tool_call_id: id,
                    picked: vec![Vec::new(); n],
                    inputs,
                    revealed: vec![false; n],
                    _subs: subs,
                });
                self.remeasure_last();
            }
            Some(_) => {}
        }
    }

    /// Keeps the secret card's inputs in step with the request on show. A card
    /// that closed takes what was typed with it.
    fn sync_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self
            .thread
            .read(cx)
            .pending_secret()
            .map(|r| (r.id, r.fields.len(), r.label.clone()));
        if self.secret.as_ref().map(|s| s.id) == pending.as_ref().map(|(id, ..)| *id) {
            return;
        }
        if let Some(old) = self.secret.take() {
            for input in &old.inputs {
                input.update(cx, |i, cx| i.clear(cx));
            }
        }
        if let Some((id, n, label)) = pending {
            let inputs: Vec<Entity<TextInput>> = (0..n)
                .map(|_| cx.new(|cx| TextInput::new("", cx).secret()))
                .collect();
            let name = cx.new(|cx| {
                let mut input = TextInput::new("Name", cx);
                input.set_text(label, cx);
                input
            });
            let subs = inputs
                .iter()
                .chain([&name])
                .map(|input| {
                    cx.subscribe_in(input, window, |this, _, ev, _, cx| {
                        this.secret_typed(ev, cx)
                    })
                })
                .collect();
            self.secret = Some(SecretState {
                id,
                inputs,
                revealed: vec![false; n],
                error: None,
                keep: false,
                name,
                manager: false,
                reading: false,
                note: None,
                keychain: None,
                _subs: subs,
            });
            self.ask_keychain(id, window, cx);
        }
        self.remeasure_last();
        cx.notify();
    }

    fn secret_typed(&mut self, ev: &InputEvent, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Submit => self.save_secret(cx),
            InputEvent::Changed => {
                self.fill_known_secret(cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Offers "Save to keychain" on the card `id` once the keychain said it
    /// can take a secret from there.
    fn ask_keychain(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.thread.read(cx);
        let Some(label) = t.keychain_place().map(|l| l.map(str::to_string)) else {
            return;
        };
        let name = t.pending_secret().map(|r| r.label.clone());
        let variable = keychain::variable_for(&name.unwrap_or_default());
        cx.spawn_in(window, async move |this, cx| {
            let takes = cx
                .background_spawn(async move { keychain::agents::takes(label.as_deref()) })
                .await;
            if !takes {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(state) = this.secret.as_mut().filter(|s| s.id == id) else {
                    return;
                };
                let field = |text: String, cx: &mut Context<Self>| {
                    cx.new(|cx| {
                        let mut input = TextInput::new("", cx);
                        input.set_text(text, cx);
                        input
                    })
                };
                let (variable, hosts) = (field(variable, cx), field(String::new(), cx));
                hosts.update(cx, |i, cx| i.set_placeholder("api.example.com", cx));
                for input in [&variable, &hosts] {
                    state
                        ._subs
                        .push(cx.subscribe_in(input, window, |this, _, ev, _, cx| {
                            this.secret_typed(ev, cx)
                        }));
                }
                state.keychain = Some(KeychainForm {
                    on: false,
                    id: keychain::new_id(),
                    variable,
                    hosts,
                    filled: None,
                });
                // The value may be typed by now.
                this.fill_known_secret(cx);
                this.remeasure_last();
                cx.notify();
            });
        })
        .detach();
    }

    /// Fills in the hosts and the variable for a key that is known by how it
    /// starts. What the person typed stays.
    fn fill_known_secret(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let Some(value) = state.inputs.first().map(|i| i.read(cx).text().to_string()) else {
            return;
        };
        let (Some(form), Some(known)) = (&mut state.keychain, keychain::known(&value)) else {
            return;
        };
        if form.filled == Some(known) {
            return;
        }
        let before = form.filled.replace(known);
        let named = keychain::variable_for(state.name.read(cx).text());
        let fill =
            |field: &Entity<TextInput>, old: &[String], new: String, cx: &mut Context<Self>| {
                let text = field.read(cx).text().to_string();
                if text.is_empty() || old.contains(&text) {
                    field.update(cx, |f, cx| f.set_text(new, cx));
                }
            };
        let hosts = |k: &Known| k.hosts.join(", ");
        let old: Vec<String> = before.into_iter().map(hosts).collect();
        fill(&form.hosts, &old, hosts(known), cx);
        let mut old = vec![named];
        old.extend(before.map(|k| k.variable.to_string()));
        fill(&form.variable, &old, known.variable.into(), cx);
    }

    fn secret_ready(&self, cx: &App) -> bool {
        let filled = |i: &Entity<TextInput>| !i.read(cx).text().trim().is_empty();
        self.secret.as_ref().is_some_and(|s| {
            !s.reading
                && s.inputs.iter().all(|i| !i.read(cx).text().is_empty())
                && (!s.keep || filled(&s.name))
                && s.to_keychain()
                    .is_none_or(|k| filled(&s.name) && filled(&k.variable) && filled(&k.hosts))
        })
    }

    /// Turns "Save to keychain" on or off. The keychain already reaches this
    /// project, so it is one or the other.
    fn toggle_secret_to_keychain(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.secret.as_mut().filter(|s| !s.reading)
            && let Some(form) = &mut state.keychain
        {
            form.on = !form.on;
            state.keep &= !form.on;
            state.error = None;
        }
        self.remeasure_last();
        cx.notify();
    }

    /// Saves the card's secret to the keychain, then answers the agent: with
    /// the value here, and with its placeholder in a cloud environment.
    fn save_to_keychain(&mut self, cx: &mut Context<Self>) {
        let label = self.thread.read(cx).keychain_place();
        let label = label.flatten().map(str::to_string);
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let (Some(form), [value]) = (state.to_keychain(), state.inputs.as_slice()) else {
            return;
        };
        let text = |i: &Entity<TextInput>| i.read(cx).text().to_string();
        let draft = keychain::Draft {
            id: form.id.clone(),
            name: text(&state.name),
            variable: text(&form.variable),
            hosts: keychain::hosts_typed(&text(&form.hosts)),
            value: Some(text(value).into()),
            cloud: keychain::Cloud::Every,
            computers: true,
            was: None,
        };
        let id = state.id;
        state.reading = true;
        state.error = None;
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(
                    async move { keychain::agents::save(vec![draft], label.as_deref()) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                this.thread
                    .update(cx, |_, cx| cx.emit(ThreadEvent::KeychainSaved));
                let Some(state) = this.secret.as_mut().filter(|s| s.id == id) else {
                    return;
                };
                state.reading = false;
                match saved {
                    Ok(got) => {
                        let values = got.iter().map(|v| v.expose().to_string()).collect();
                        this.finish_secret(id, values, None, cx)
                    }
                    Err(e) => state.error = Some(e.to_string().into()),
                }
                this.remeasure_last();
                cx.notify();
            });
        })
        .detach();
        self.remeasure_last();
        cx.notify();
    }

    /// Turns "Save for this project" on or off.
    fn toggle_keep_secret(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.secret.as_mut() {
            state.keep = !state.keep;
            if let Some(form) = state.keychain.as_mut().filter(|_| state.keep) {
                form.on = false;
            }
            state.error = None;
        }
        self.remeasure_last();
        cx.notify();
    }

    /// Switches the card's inputs between values and password manager
    /// references. What was typed goes, so a value never shows as a
    /// reference does.
    fn set_secret_manager(&mut self, manager: bool, cx: &mut Context<Self>) {
        let Some(state) = self
            .secret
            .as_mut()
            .filter(|s| s.manager != manager && !s.reading)
        else {
            return;
        };
        state.manager = manager;
        // A reference stays with its project.
        if let Some(form) = &mut state.keychain {
            form.on = false;
        }
        state.error = None;
        state.note = None;
        for (input, shown) in state.inputs.iter().zip(state.revealed.iter_mut()) {
            *shown = false;
            input.update(cx, |i, cx| {
                i.clear(cx);
                i.set_revealed(manager, cx);
                i.set_placeholder(if manager { "op://vault/item/field" } else { "" }, cx);
            });
        }
        self.remeasure_last();
        cx.notify();
    }

    /// The references typed into the card, checked, or why not.
    fn secret_references(&self, cx: &App) -> Option<Result<Vec<String>, String>> {
        let state = self.secret.as_ref().filter(|s| s.manager)?;
        Some(
            state
                .inputs
                .iter()
                .map(|i| {
                    crate::password_manager::Reference::parse(i.read(cx).text())
                        .map(|r| r.as_str().to_string())
                })
                .collect(),
        )
    }

    /// Check: reads each reference again and says whether it worked, never
    /// what it read.
    fn check_secret_references(&mut self, cx: &mut Context<Self>) {
        let refs = match self.secret_references(cx) {
            Some(Ok(refs)) => refs,
            Some(Err(e)) => {
                if let Some(state) = self.secret.as_mut() {
                    state.error = Some(e.into());
                    state.note = None;
                }
                cx.notify();
                return;
            }
            None => return,
        };
        self.read_secret_references(refs, true, cx, |this, id, got, _cx| {
            if let Some(state) = this.secret.as_mut().filter(|s| s.id == id) {
                match got {
                    Ok(_) => {
                        state.error = None;
                        state.note = Some(t!("agent-view-secret-reference-works"));
                    }
                    Err(e) => state.error = Some(e.into()),
                }
            }
        });
    }

    /// Refresh: forgets what was read from the password manager in this run,
    /// so the next read asks it again, after the user unlocked it.
    fn refresh_secret_references(&mut self, cx: &mut Context<Self>) {
        crate::password_manager::refresh();
        if let Some(state) = self.secret.as_mut() {
            state.error = None;
            state.note = None;
        }
        cx.notify();
    }

    /// Reads `refs` off the UI thread, as unlocking can take a while, then
    /// hands the values, or the first error, to `then`.
    fn read_secret_references(
        &mut self,
        refs: Vec<String>,
        fresh: bool,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, u64, Result<Vec<String>, String>, &mut Context<Self>) + 'static,
    ) {
        let Some(state) = self.secret.as_mut().filter(|s| !s.reading) else {
            return;
        };
        state.reading = true;
        state.error = None;
        state.note = None;
        let id = state.id;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(async move {
                    refs.iter()
                        .map(|r| {
                            if fresh {
                                crate::password_manager::check(r)?;
                            }
                            crate::password_manager::read_text(r).map(|v| v.expose().to_string())
                        })
                        .collect::<Result<Vec<String>, String>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = this.secret.as_mut().filter(|s| s.id == id) {
                    state.reading = false;
                }
                then(this, id, got, cx);
                this.remeasure_last();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Empties the inputs before the card can close, and puts the values back
    /// if saving fails, so the user need not type them again. References are
    /// read from the password manager first.
    fn save_secret(&mut self, cx: &mut Context<Self>) {
        if !self.secret_ready(cx) {
            return;
        }
        if self
            .secret
            .as_ref()
            .is_some_and(|s| s.to_keychain().is_some())
        {
            self.save_to_keychain(cx);
            return;
        }
        match self.secret_references(cx) {
            None => {}
            Some(Err(e)) => {
                if let Some(state) = self.secret.as_mut() {
                    state.error = Some(e.into());
                    state.note = None;
                }
                cx.notify();
                return;
            }
            Some(Ok(refs)) => {
                let kept = refs.clone();
                self.read_secret_references(refs, false, cx, move |this, id, got, cx| match got {
                    Ok(values) => this.finish_secret(id, values, Some(kept), cx),
                    Err(e) => {
                        if let Some(state) = this.secret.as_mut().filter(|s| s.id == id) {
                            state.error = Some(e.into());
                        }
                    }
                });
                return;
            }
        }
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let values: Vec<String> = state
            .inputs
            .iter()
            .map(|i| i.read(cx).text().to_string())
            .collect();
        for input in &state.inputs {
            input.update(cx, |i, cx| i.clear(cx));
        }
        let id = state.id;
        self.finish_secret(id, values.clone(), None, cx);
        if let Some(state) = self
            .secret
            .as_mut()
            .filter(|s| s.id == id && s.error.is_some())
        {
            for (input, value) in state.inputs.iter().zip(values) {
                input.update(cx, |i, cx| i.set_text(value, cx));
            }
        }
        self.remeasure_last();
        cx.notify();
    }

    /// Hands the card's values to the thread; `references` when they were
    /// read from a password manager. On an error the card says why.
    fn finish_secret(
        &mut self,
        id: u64,
        values: Vec<String>,
        references: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.secret.as_mut().filter(|s| s.id == id) else {
            return;
        };
        let keep_as = state
            .keep
            .then(|| state.name.read(cx).text().trim().to_string());
        let saved = self.thread.update(cx, |t, cx| {
            t.save_secret(id, values, references.as_deref(), keep_as.as_deref(), cx)
        });
        if let Some(state) = self.secret.as_mut().filter(|s| s.id == id) {
            state.error = saved.err().map(Into::into);
        }
    }

    fn decline_secret(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_ref() else {
            return;
        };
        for input in &state.inputs {
            input.update(cx, |i, cx| i.clear(cx));
        }
        let id = state.id;
        self.thread.update(cx, |t, cx| t.decline_secret(id, cx));
        self.remeasure_last();
        cx.notify();
    }

    /// Opens the footer's form for a key method, or signs in with any other.
    fn choose_sign_in(&mut self, method: &super::auth::Method, cx: &mut Context<Self>) {
        let super::auth::How::Key { vars } = &method.how else {
            self.key_form = None;
            let id = method.id.clone();
            return self.thread.update(cx, |t, cx| t.sign_in_with(&id, cx));
        };
        let fields: Vec<_> = vars
            .iter()
            .map(|v| {
                let input = cx.new(|cx| {
                    let input = TextInput::new("", cx);
                    if v.secret { input.secret() } else { input }
                });
                let label = v.label.clone().unwrap_or_else(|| v.name.clone());
                (v.name.clone(), SharedString::from(label), input, !v.secret)
            })
            .collect();
        let subs = fields
            .iter()
            .map(|(_, _, input, _)| {
                cx.subscribe(input, |this, _, ev: &InputEvent, cx| match ev {
                    InputEvent::Submit => this.save_key(cx),
                    InputEvent::Changed => cx.notify(),
                    _ => {}
                })
            })
            .collect();
        self.key_form = Some(KeyForm {
            fields,
            error: None,
            _subs: subs,
        });
        cx.notify();
    }

    /// Keeps the typed key and signs in with it. The inputs are emptied
    /// first, and the values put back if keeping them fails.
    fn save_key(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.key_form.as_ref() else {
            return;
        };
        let typed: Vec<(String, String)> = form
            .fields
            .iter()
            .map(|(name, _, input, _)| (name.clone(), input.read(cx).text().to_string()))
            .collect();
        for (_, _, input, _) in &form.fields {
            input.update(cx, |i, cx| i.clear(cx));
        }
        let values: Vec<(&str, &str)> = typed
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        match self.thread.update(cx, |t, cx| t.submit_key(&values, cx)) {
            Ok(()) => self.key_form = None,
            Err(e) => {
                if let Some(form) = self.key_form.as_mut() {
                    form.error = Some(e);
                    for ((_, _, input, _), (_, value)) in form.fields.iter().zip(typed) {
                        input.update(cx, |i, cx| i.set_text(value, cx));
                    }
                }
            }
        }
        cx.notify();
    }

    fn toggle_key_reveal(&mut self, field: usize, cx: &mut Context<Self>) {
        let Some((_, _, input, on)) = self.key_form.as_mut().and_then(|f| f.fields.get_mut(field))
        else {
            return;
        };
        *on = !*on;
        let on = *on;
        input.update(cx, |i, cx| i.set_revealed(on, cx));
        cx.notify();
    }

    fn toggle_reveal(&mut self, field: usize, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let (Some(on), Some(input)) = (state.revealed.get_mut(field), state.inputs.get(field))
        else {
            return;
        };
        *on = !*on;
        let on = *on;
        input.update(cx, |i, cx| i.set_revealed(on, cx));
        cx.notify();
    }

    fn toggle_ask_reveal(&mut self, question: usize, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.as_mut() else {
            return;
        };
        let (Some(on), Some(input)) = (ask.revealed.get_mut(question), ask.inputs.get(question))
        else {
            return;
        };
        *on = !*on;
        let on = *on;
        input.update(cx, |i, cx| i.set_revealed(on, cx));
        cx.notify();
    }

    /// One answer per question, or None while any is still blank.
    fn answers(&self, req: &AskUserRequest, cx: &App) -> Option<Vec<String>> {
        let ask = self.ask.as_ref()?;
        req.questions
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let mut parts: Vec<String> = ask.picked[i]
                    .iter()
                    .filter_map(|&o| q.options.get(o).cloned())
                    .collect();
                let typed = ask.inputs[i].read(cx).text().trim().to_string();
                if !typed.is_empty() {
                    parts.push(typed);
                }
                (!parts.is_empty()).then(|| parts.join(", "))
            })
            .collect()
    }

    fn submit_answers(&mut self, cx: &mut Context<Self>) {
        let Some(req) = self.thread.read(cx).pending_question().cloned() else {
            return;
        };
        let Some(answers) = self.answers(&req, cx) else {
            return;
        };
        // A server's question keeps its answers until the server takes them.
        if !self.thread.read(cx).is_remote() {
            self.ask = None;
        }
        self.thread.update(cx, |t, cx| {
            t.answer_question(answers, cx);
        });
        self.remeasure_last();
        cx.notify();
    }

    fn toggle_pick(&mut self, question: usize, option: usize, multi: bool, cx: &mut Context<Self>) {
        let Some(picked) = self.ask.as_mut().and_then(|a| a.picked.get_mut(question)) else {
            return;
        };
        if let Some(pos) = picked.iter().position(|&o| o == option) {
            picked.remove(pos);
        } else if multi {
            picked.push(option);
        } else {
            *picked = vec![option];
        }
        cx.notify();
    }

    fn plan_blocks(&self, text: &str) -> Rc<Vec<Block>> {
        let mut cache = self.plan_md.borrow_mut();
        if let Some((cached, blocks)) = cache.as_ref()
            && cached == text
        {
            return blocks.clone();
        }
        let blocks = Rc::new(markdown::parse(text));
        *cache = Some((text.to_string(), blocks.clone()));
        blocks
    }

    fn after_permission(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.thread.read(cx).pending_permission().is_none()
            && let Some(handle) = self.restore_focus.take()
        {
            window.focus(&handle, cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.key == "c"
            && (ks.modifiers.control || ks.modifiers.platform)
            && !ks.modifiers.alt
            && self.selected_text(false).is_some()
        {
            self.copy_selection(cx);
            cx.stop_propagation();
            return;
        }
        let Some(options) = self
            .thread
            .read(cx)
            .pending_permission()
            .map(|p| p.options.clone())
        else {
            if ks.key == "escape" && self.clear_selection() {
                cx.stop_propagation();
                cx.notify();
            } else if ks.key == "escape" && self.search.is_some() {
                cx.stop_propagation();
                self.close_search(window, cx);
            }
            return;
        };
        let key = ev.keystroke.key.as_str();
        match key {
            "enter" => self.thread.update(cx, |t, cx| t.allow_permission(cx)),
            "escape" => self.thread.update(cx, |t, cx| t.reject_permission(cx)),
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
                let n = (k.as_bytes()[0] - b'0') as usize;
                let Some(opt) = n.checked_sub(1).and_then(|i| options.get(i)) else {
                    return;
                };
                let id = opt.id.clone();
                self.thread
                    .update(cx, |t, cx| t.respond_permission(&id, cx));
            }
            _ => return,
        }
        cx.stop_propagation();
        self.after_permission(window, cx);
    }

    // ---- rendering -------------------------------------------------------

    fn render_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cx: &Context<Self> = cx;
        let body = if let Some(&row) = self.rows.get(ix) {
            match row {
                ListRow::Turn(ti) => self.render_turn(ti, window, cx),
                ListRow::TurnHead(ti) => self.render_turn_head(ti, window, cx),
                ListRow::TurnPhase { turn, phase } => {
                    self.render_turn_phase(turn, phase, window, cx)
                }
                ListRow::TurnTail(ti) => self.render_turn_tail(ti, window, cx),
            }
        } else {
            let footer = self.render_footer(cx);
            match self.unshown_asks(window, cx) {
                Some(asks) => div()
                    .flex()
                    .flex_col()
                    .child(asks)
                    .child(footer)
                    .into_any_element(),
                None => footer,
            }
        };
        // Fades and entrances: on the motion clock, not at the display's rate,
        // since text streams in for as long as the agent writes.
        if std::mem::take(&mut self.fading) {
            crate::ui::motion::redraw_on_tick(window);
        }
        div()
            .id(("turn", ix))
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN_W))
                    .px(crate::ui::sp(6.))
                    .when(ix == 0, |d| d.pt(crate::ui::sp(16.)))
                    .child(body),
            )
            .into_any_element()
    }

    /// What the agent waits on when no turn shows it. A server sends its
    /// questions apart from the transcript, which may not load at all.
    fn unshown_asks(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.thread.read(cx);
        if (0..self.turns.len()).any(|ix| self.is_live(ix, t)) {
            return None;
        }
        let permission = t.pending_permission().filter(|p| {
            !t.entries()
                .iter()
                .any(|e| matches!(&**e, Entry::Tool(tc) if tc.id == p.tool_call_id))
        });
        // The question has its card above the input.
        let secret = t.pending_secret();
        if permission.is_none() && secret.is_none() {
            return None;
        }
        let cwd = t.shown_cwd().to_path_buf();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(16.))
                .children(permission.map(|p| {
                    self.waiting_card(self.permission_card(p, None, &cwd, window, cx), cx)
                }))
                .children(secret.map(|r| self.waiting_secret(r, cx)))
                .into_any_element(),
        )
    }

    fn render_turn_head(&mut self, ix: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        self.render_turn_slice(ix, TurnSlice::Head, window, cx)
    }

    fn render_turn_tail(&mut self, ix: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        self.render_turn_slice(ix, TurnSlice::Tail, window, cx)
    }

    fn render_turn_phase(
        &mut self,
        turn: usize,
        phase_ix: usize,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some((range, live, body_start, content_len, phase, is_last)) =
            self.long_turns.get(&turn).and_then(|lt| {
                lt.phases.get(phase_ix).cloned().map(|p| {
                    (
                        lt.range.clone(),
                        lt.live,
                        lt.body_start,
                        lt.content_len,
                        p,
                        phase_ix + 1 == lt.phases.len(),
                    )
                })
            })
        else {
            return div().into_any_element();
        };
        let thread = self.thread.clone();
        let t = thread.read(cx);
        let cwd = t.shown_cwd().to_path_buf();
        let permission = t.pending_permission().cloned();
        let base = range.start + body_start;
        let Some(content) = t.entries().get(base..base + content_len) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .px(crate::ui::sp(16.))
            .child(self.render_phase(
                &phase,
                content,
                base,
                &cwd,
                live,
                live && is_last,
                permission.as_ref(),
                window,
                cx,
            ))
            .into_any_element()
    }

    fn render_turn(&mut self, ix: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        self.render_turn_slice(ix, TurnSlice::Whole, window, cx)
    }

    fn render_turn_slice(
        &mut self,
        ix: usize,
        slice: TurnSlice,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let range = self.turns[ix].clone();
        let thread = self.thread.clone();
        let t = thread.read(cx);
        let kind = t.kind();
        let cwd = t.shown_cwd().to_path_buf();
        let entries = &t.entries()[range.clone()];
        let live = self.is_live(ix, t);
        let permission = t.pending_permission().cloned();
        let question = t.pending_question().cloned();
        let secret = t.pending_secret().cloned();
        let status = t.status();
        let cancelling = t.is_cancelling();
        let elapsed_live = t.turn_elapsed();
        // A subagent whose live updates don't come still shows it works.
        let working_label = t
            .trail()
            .map(|a| a.label(super::rpc::unix_now()))
            .unwrap_or_else(|| t!("agent-view-thinking").to_string());

        let mut col = div()
            .group(SharedString::from(format!("turn-{ix}")))
            .flex()
            .flex_col()
            .when(slice != TurnSlice::Head, |d| d.pb(crate::ui::sp(8.)));

        let TurnParts {
            body_start,
            trailing_notices,
            reply,
            plan,
            work,
        } = turn_parts(entries, live);
        let stamp = entries.first().and_then(|e| turn_stamp(e));
        let elapsed_ms = stamp.and_then(|s| s.elapsed_ms);
        let auto = matches!(
            entries.first().map(Arc::as_ref),
            Some(Entry::AutoTurn { .. })
        );
        let cause = match entries.first().map(Arc::as_ref) {
            Some(Entry::AutoTurn { cause: Some(c), .. }) => Some(shown_cause(c)),
            _ => None,
        };
        if slice != TurnSlice::Tail
            && let Some(divider) = self.unread_divider(ix, t)
        {
            col = col.child(divider);
        }
        if slice != TurnSlice::Tail
            && let Some(Entry::User { text, at, .. }) = entries.first().map(Arc::as_ref)
        {
            let rewind = t.can_rewind(range.start) && t.rewind_plan().is_none();
            // A worker's report came as a prompt, and is no word of the person's.
            let prompt = match self.report_cards(range.start, text, *at, cx) {
                Some(cards) => cards,
                None => self.user_bubble(range.start, text, *at, rewind, cx),
            };
            col = col.child(self.arrive(range.start, prompt, cx));
            if let Some(plan) = t.rewind_plan().filter(|p| p.entry == range.start) {
                col = col.child(self.rewind_card(plan, &cwd, cx));
            }
        }

        let body = &entries[body_start..];
        // A turn the agent started by itself and ended with nothing to show,
        // nor what woke it; one that says is its row alone.
        if !live && body.is_empty() && auto && cause.is_none() {
            return div().into_any_element();
        }
        let content = &body[..body.len() - trailing_notices];
        let base = range.start + body_start;

        if slice != TurnSlice::Tail {
            if live {
                let waiting_on = waiting_on(content, &cwd);
                col = col.child(self.live_header(
                    kind,
                    &status,
                    cancelling,
                    question.is_some(),
                    elapsed_live,
                    waiting_on,
                    window,
                ));
            }

            let show_work = live || self.folds.contains(&range.start);
            let label = match elapsed_ms {
                Some(ms) => t!("agent-view-worked-for", time = fmt_elapsed(ms)).to_string(),
                None => t!("agent-view-worked").to_string(),
            };
            let fold_name = label.clone();
            if !live && !work.is_empty() {
                let turn_start = range.start;
                let group: SharedString = format!("fold-{turn_start}").into();
                let shell = match entries.first().map(Arc::as_ref) {
                    Some(Entry::User { shell_changes, .. }) => shell_changes.as_slice(),
                    _ => &[],
                };
                let edits = turn_edits(shell, content);
                let changes_shown =
                    !edits.files.is_empty() && self.changes_open.contains(&turn_start);
                let changes_chip = (!edits.files.is_empty()).then(|| {
                    let n = edits.files.len();
                    div()
                        .id(("changes", turn_start))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(24.))
                        .px(crate::ui::sp(6.))
                        .rounded(crate::ui::rad(8.))
                        .cursor_pointer()
                        .when(changes_shown, |d| d.bg(theme::fill_selected()))
                        .hover(|s| s.bg(theme::fill_selected()))
                        .child(icon("file-diff", 13.).text_color(theme::text_subtle()))
                        .child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(t!("agent-view-files-changed", count = n)),
                        )
                        .child(diff_counts(edits.added, edits.removed))
                        .role(gpui::Role::Button)
                        .aria_label(t!("agent-view-files-changed", count = n))
                        .aria_expanded(changes_shown)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_changes(turn_start, cx);
                        }))
                });
                col = col.child(
                    div()
                        .id(("fold", turn_start))
                        .group(group.clone())
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .px(crate::ui::sp(16.))
                        .py(crate::ui::sp(4.))
                        .cursor_pointer()
                        .child(
                            div()
                                .relative()
                                .size(px(14.))
                                .flex_none()
                                .when(!show_work, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .size_full()
                                            .group_hover(group.clone(), |s| s.opacity(0.))
                                            .child(kind.icon(14.)),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .size_full()
                                        .when(!show_work, |d| {
                                            d.opacity(0.)
                                                .group_hover(group.clone(), |s| s.opacity(1.))
                                        })
                                        .child(chevron(
                                            ("fold-chevron", turn_start),
                                            show_work,
                                            icon("arrow-right01", 14.)
                                                .text_color(theme::text_subtle()),
                                        )),
                                ),
                        )
                        .when_some(cause.clone(), |d, c| d.child(woke_by(c)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .ty(Type::Body)
                                .text_color(theme::text_subtle())
                                .group_hover(group, |s| s.text_color(theme::text_muted()))
                                .child(label),
                        )
                        .when_some(changes_chip, |d, chip| d.child(chip))
                        .role(gpui::Role::Button)
                        .aria_label(fold_name.clone())
                        .aria_expanded(show_work)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_fold(turn_start, cx)),
                        ),
                );
                if changes_shown
                    || (!edits.files.is_empty() && self.shutting(Fold::Changes, turn_start, cx))
                {
                    let changes = self.turn_changes(&edits, turn_start, base, &cwd, cx);
                    col = col.child(self.unfold(Fold::Changes, turn_start, changes, cx));
                }
            } else if !live && auto {
                // With no prompt above it, the row is what sets the turn apart
                // from the one before, even with no work to fold.
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .px(crate::ui::sp(16.))
                        .py(crate::ui::sp(4.))
                        .child(div().size(px(14.)).flex_none().child(kind.icon(14.)))
                        .when_some(cause, |d, c| d.child(woke_by(c)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .ty(Type::Body)
                                .text_color(theme::text_subtle())
                                .child(label),
                        ),
                );
            }

            if live && content.is_empty() && status == ThreadStatus::Working && !cancelling {
                col = col.child(
                    div()
                        .px(crate::ui::sp(16.))
                        .py(crate::ui::sp(4.))
                        .ty(Type::Body)
                        .child(shimmer(
                            self.active,
                            &working_label,
                            theme::text_faint(),
                            theme::text_muted(),
                        )),
                );
            }

            if live && let Some(retry) = t.retry_status() {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .mx(px(16.))
                        .my(px(4.))
                        .px(crate::ui::sp(8.))
                        .py(crate::ui::sp(6.))
                        .rounded(crate::ui::rad(12.))
                        .bg(theme::fill_raised())
                        .ty(Type::Body)
                        .text_color(theme::text_muted())
                        .child(spinner(self.active, 12., theme::text_subtle()))
                        .child(div().min_w_0().truncate().child(retry.to_string())),
                );
            }

            if slice == TurnSlice::Head {
                return col.into_any_element();
            }

            if show_work && !work.is_empty() {
                let phases = phases_of(content, &work);
                let last = phases.len() - 1;
                let mut trail = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .px(crate::ui::sp(16.))
                    .py(crate::ui::sp(2.));
                for (pi, phase) in phases.iter().enumerate() {
                    trail = trail.child(self.render_phase(
                        phase,
                        content,
                        base,
                        &cwd,
                        live,
                        live && pi == last,
                        permission.as_ref(),
                        window,
                        cx,
                    ));
                }
                let trail = self.unfold(Fold::Work, range.start, trail.into_any_element(), cx);
                col = col.child(trail);
            }
        }

        for (k, e) in content.iter().enumerate() {
            if let Entry::Tool(tc) = &**e
                && let Some(answer) = answered_with(tc)
            {
                col = col.child(answered_line(base + k, &answer));
            }
        }

        if let Some(p) = plan
            && let Entry::Plan { entries: plan } = &*content[p]
        {
            // Done and settled, the card is one line; with work left, or
            // while the turn runs, what is left is the news and it stays open.
            let key = base + p;
            let folds = !live && plan_done(plan);
            let open = !folds || self.open.contains(&key);
            let head = plan_head(plan, folds.then_some(open)).id(("tasks", key));
            let head = if folds {
                crate::ui::labelled(head, gpui::Role::Button, t!("agent-view-tasks"))
                    .aria_expanded(open)
                    .cursor_pointer()
                    .map(crate::ui::focusable)
                    // action: none, opens this card in place.
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(key, cx)))
            } else {
                head
            };
            let mut card = div()
                .flex()
                .flex_col()
                .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
                .bg(theme::raised())
                .overflow_hidden()
                .child(head);
            if open || (folds && self.shutting(Fold::Row, key, cx)) {
                let rows = plan_rows(plan);
                card = card.child(if folds {
                    self.unfold(Fold::Row, key, rows, cx)
                } else {
                    rows
                });
            }
            col = col.child(
                div()
                    .px(crate::ui::sp(16.))
                    .py(crate::ui::sp(4.))
                    .child(card),
            );
        }

        for (k, e) in content[reply.clone()].iter().enumerate() {
            let entry_ix = base + reply.start + k;
            if let Entry::Agent { text } = &**e {
                let reply = div()
                    .id(("reply", entry_ix))
                    .map(|d| crate::ui::article(d, kind.label(), text.trim().to_string()))
                    .min_w_0()
                    .px(crate::ui::sp(16.))
                    .pt(crate::ui::sp(12.))
                    .pb(crate::ui::sp(4.))
                    .child(self.surface(entry_ix, text, MdStyle::reply(), cx))
                    .into_any_element();
                col = col.child(self.arrive(entry_ix, reply, cx));
            }
        }

        // The workers this turn started, under its reply.
        let began = match entries.first().map(Arc::as_ref) {
            Some(Entry::User { at, .. } | Entry::AutoTurn { at, .. }) => Some(*at),
            _ => None,
        };
        if let Some(card) = self.start_card((ix, range.start), began, content, cx) {
            col = col.child(card);
        }

        // The pages this turn made or changed, under its reply. A command's
        // writes are known once the turn ends.
        let shell = match entries.first().map(Arc::as_ref) {
            Some(Entry::User { shell_changes, .. }) => shell_changes.as_slice(),
            _ => &[],
        };
        let pages = turn_artifacts(shell, content, &cwd);
        if let Some(cards) = self.artifact_cards(range.start, pages, cx) {
            col = col.child(cards);
        }

        if !live && let Some(TurnStamp { at, tokens, .. }) = stamp {
            let reply = content[reply.clone()]
                .iter()
                .filter_map(|e| match &**e {
                    Entry::Agent { text } => Some(text.trim()),
                    _ => None,
                })
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            if !reply.is_empty() {
                // Shown once: on the "Worked for" row when the turn has one.
                let elapsed = (work.is_empty() && !auto).then_some(elapsed_ms).flatten();
                let latest = ix + 1 == self.turns.len();
                col = col.child(turn_footer(ix, reply, at, tokens, elapsed, latest));
            }
        }

        // A permission for a tool this turn never announced still needs a card.
        if let Some(p) = &permission
            && live
            && !entries
                .iter()
                .any(|e| matches!(&**e, Entry::Tool(tc) if tc.id == p.tool_call_id))
        {
            col = col.child(
                div()
                    .px(crate::ui::sp(16.))
                    .child(self.waiting_card(self.permission_card(p, None, &cwd, window, cx), cx)),
            );
        }

        // The card itself waits above the input.
        if live && let Some(q) = &question {
            col = col.child(asked_line(q.asked));
        }

        if live && let Some(r) = &secret {
            col = col.child(
                div()
                    .px(crate::ui::sp(16.))
                    .child(self.waiting_secret(r, cx)),
            );
        }

        let notices_from = body.len() - trailing_notices;
        for (k, e) in body[notices_from..].iter().enumerate() {
            match &**e {
                Entry::Notice { text, error, .. }
                    if !*error && legacy_compaction(text).is_some() =>
                {
                    col = col.child(compaction_divider(
                        legacy_compaction(text).unwrap_or(0),
                        None,
                        None,
                    ));
                }
                Entry::Notice {
                    text,
                    error,
                    mark,
                    places,
                } => {
                    let ix = base + notices_from + k;
                    col = col.child(notice_row(text, *error, *mark));
                    if let Some(places) = self.notice_places(ix, places, cx) {
                        col = col.child(
                            div()
                                .px(crate::ui::sp(16.))
                                .pb(crate::ui::sp(4.))
                                .child(places),
                        );
                    }
                }
                Entry::Compacted {
                    removed,
                    before,
                    after,
                } => {
                    col = col.child(compaction_divider(*removed, *before, *after));
                }
                _ => {}
            }
        }
        col.into_any_element()
    }

    fn user_bubble(
        &self,
        ix: usize,
        full: &str,
        at: u64,
        rewind: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let group: SharedString = format!("user-{ix}").into();
        let (typed, pastes) = super::attach::split_pastes(full);
        let thread = self.thread.read(cx);
        let (typed, images) = if thread.is_remote() {
            // A server's files are not here: its mentions show the copies that came.
            let fetched = thread.fetched_images();
            super::attach::split_mentions(&typed, |m| fetched.get(m).cloned())
        } else {
            super::attach::split_images(&typed, thread.cwd())
        };
        // A server's PDFs are not here to open, so their mentions stay text.
        let (typed, documents) = if thread.is_remote() {
            (typed, Vec::new())
        } else {
            super::attach::split_documents(&typed, thread.cwd())
        };
        let single_image = images.len() == 1;
        let text = typed.as_str();
        let expanded = self.open.contains(&ix);
        let long = prompt_is_long(text);
        let shown = folded_prompt(text, expanded).unwrap_or_else(|| text.to_string());
        let single = !text.contains('\n')
            && text.chars().count() < 70
            && pastes.is_empty()
            && images.is_empty()
            && documents.is_empty();
        let copy = full.to_string();
        div()
            .id(("user", ix))
            .map(|d| crate::ui::article(d, t!("agent-view-you"), full.trim().to_string()))
            .group(group.clone())
            .flex()
            .flex_col()
            .items_end()
            .pl(crate::ui::sp(56.))
            .pr(crate::ui::sp(16.))
            .pt(crate::ui::sp(6.))
            .pb(crate::ui::sp(16.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .items_end()
                    .max_w_full()
                    .child(
                        div()
                            .max_w(px(576.))
                            .px(crate::ui::sp(12.))
                            .py(crate::ui::sp(8.))
                            .rounded(crate::ui::rad(if single { 18. } else { 12. }))
                            .bg(theme::raised())
                            // What the person wrote reads at the reply's size.
                            .text_size(px(MdStyle::reply().size))
                            .line_height(px(20.))
                            .text_color(theme::content())
                            .when(!text.is_empty(), |d| d.child(self.user_text(ix, shown, cx)))
                            .when(!images.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .justify_end()
                                        .gap(crate::ui::sp(6.))
                                        .when(!text.is_empty(), |d| d.mt(px(8.)))
                                        .children(images.into_iter().enumerate().map(
                                            |(n, path)| {
                                                let open = path.clone();
                                                let (max_w, max_h) = if single_image {
                                                    (400., 220.)
                                                } else {
                                                    (200., 120.)
                                                };
                                                crate::ui::labelled(
                                                    div().id(("user-image", ix * 64 + n)),
                                                    gpui::Role::Button,
                                                    crate::t!("agent-view-open-attached-image"),
                                                )
                                                .map(|d| {
                                                    match thumb_size(&path, max_w, max_h) {
                                                        Some((w, h)) => d.w(px(w)).h(px(h)),
                                                        // Unknown size: the old box, the image fit inside.
                                                        None => d
                                                            .h(px(max_h))
                                                            .max_w(px(max_w))
                                                            .min_w(px(48.)),
                                                    }
                                                })
                                                .rounded(crate::ui::rad(12.))
                                                .overflow_hidden()
                                                .border_1()
                                                .border_color(theme::border_strong())
                                                .bg(theme::fill_hover())
                                                .cursor_pointer()
                                                .child(
                                                    gpui::img(path)
                                                        .object_fit(gpui::ObjectFit::Contain)
                                                        .size_full()
                                                        .with_fallback(|| {
                                                            div()
                                                                .p(crate::ui::sp(8.))
                                                                .ty(Type::Caption)
                                                                .text_color(theme::text_subtle())
                                                                .child(t!(
                                                                    "agent-view-image-not-found"
                                                                ))
                                                                .into_any_element()
                                                        }),
                                                )
                                                .on_click(cx.listener(
                                                    move |this, ev: &ClickEvent, window, cx| {
                                                        this.click_image(
                                                            crate::image_viewer::ViewerImage::file(
                                                                open.clone(),
                                                            ),
                                                            &ev.modifiers(),
                                                            window,
                                                            cx,
                                                        )
                                                    },
                                                ))
                                            },
                                        )),
                                )
                            })
                            .when(!documents.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .justify_end()
                                        .gap(crate::ui::sp(6.))
                                        .when(!text.is_empty(), |d| d.mt(px(6.)))
                                        .children(
                                            documents.into_iter().enumerate().map(|(n, path)| {
                                                document_chip(ix * 64 + n, path, cx)
                                            }),
                                        ),
                                )
                            })
                            .when(!pastes.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .justify_end()
                                        .gap(crate::ui::sp(6.))
                                        .when(!text.is_empty(), |d| d.mt(px(6.)))
                                        .children(pastes.into_iter().enumerate().map(|(n, p)| {
                                            let copied = markdown::was_copied(&p);
                                            let lines = p.lines().count();
                                            div()
                                                .id(("user-paste", ix * 64 + n))
                                                .flex()
                                                .items_center()
                                                .gap(crate::ui::sp(6.))
                                                .h(px(24.))
                                                .px(crate::ui::sp(8.))
                                                .rounded(crate::ui::rad(8.))
                                                .bg(theme::fill_selected())
                                                .ty(Type::Label)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::mix(0.14)))
                                                .child(
                                                    icon(
                                                        if copied { "tick02" } else { "file01" },
                                                        12.,
                                                    )
                                                    .text_color(theme::text_subtle()),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(theme::text_muted())
                                                        .child(t!("agent-view-pasted-text")),
                                                )
                                                .child(
                                                    div().text_color(theme::text_subtle()).child(
                                                        if copied {
                                                            t!("agent-view-pasted-copied")
                                                                .to_string()
                                                        } else {
                                                            t!(
                                                                "agent-view-pasted-lines",
                                                                count = lines
                                                            )
                                                            .to_string()
                                                        },
                                                    ),
                                                )
                                                .role(gpui::Role::Button)
                                                .aria_label(t!("agent-view-pasted-copy"))
                                                .on_click(move |_, window, cx| {
                                                    markdown::copy_with_feedback(&p, window, cx)
                                                })
                                        })),
                                )
                            })
                            .when(long, |d| {
                                d.child(
                                    div()
                                        .id(("user-more", ix))
                                        .mt(px(4.))
                                        .px(crate::ui::sp(4.))
                                        .py(crate::ui::sp(2.))
                                        .rounded(crate::ui::rad(4.))
                                        .ty(Type::Label)
                                        .text_color(theme::text_subtle())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::fill_selected())
                                                .text_color(theme::content())
                                        })
                                        .child(if expanded {
                                            t!("agent-view-show-less")
                                        } else {
                                            t!("agent-view-show-more")
                                        })
                                        .role(gpui::Role::Button)
                                        .aria_label(if expanded {
                                            t!("agent-view-show-less")
                                        } else {
                                            t!("agent-view-show-more")
                                        })
                                        .aria_expanded(expanded)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_open(ix, cx)
                                        })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_full()
                            .right_0()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(4.))
                            .px(crate::ui::sp(4.))
                            .pt(crate::ui::sp(2.))
                            .child(if markdown::is_asking(&copy) {
                                // It asks whether to copy the secret too: always in view.
                                markdown::copy_button_sized(("user-copy", ix), copy, 24., 14.)
                            } else {
                                let copied = markdown::was_copied(&copy);
                                crate::ui::icon_button(
                                    ("user-copy", ix),
                                    if copied { "tick02" } else { "copy01" },
                                    14.,
                                    t!("agent-view-prompt-copy"),
                                )
                                .opacity(0.)
                                .group_hover(group.clone(), |s| s.opacity(1.))
                                .map(crate::ui::shown_on_focus)
                                // action: none, copies this prompt's text.
                                .on_click(move |_, window, cx| {
                                    markdown::copy_or_ask(&copy, window, cx)
                                })
                                .into_any_element()
                            })
                            .when(rewind, |d| {
                                d.child(
                                    crate::ui::icon_button(
                                        ("user-rewind", ix),
                                        "undo",
                                        14.,
                                        t!("agent-view-prompt-rewind"),
                                    )
                                    .opacity(0.)
                                    .group_hover(group.clone(), |s| s.opacity(1.))
                                    .map(crate::ui::shown_on_focus)
                                    // action: none, opens the rewind card of this prompt.
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.thread.update(cx, |t, cx| t.begin_rewind(ix, cx))
                                        },
                                    )),
                                )
                            })
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_faint())
                                    .opacity(0.)
                                    .group_hover(group, |s| s.opacity(1.))
                                    .child(fmt_clock(at)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn live_header(
        &self,
        kind: AgentKind,
        status: &ThreadStatus,
        cancelling: bool,
        question: bool,
        elapsed: Option<Duration>,
        waiting_on: Option<(String, Option<String>)>,
        window: &Window,
    ) -> AnyElement {
        let label = if cancelling {
            t!("agent-view-stopping").to_string()
        } else if *status == ThreadStatus::NeedsInput && question {
            t!("agent-view-waiting-answer").to_string()
        } else if *status == ThreadStatus::NeedsInput {
            t!("agent-view-waiting-approval").to_string()
        } else {
            match elapsed {
                Some(d) if d.as_millis() >= 1000 => t!(
                    "agent-view-working-for",
                    time = fmt_elapsed(d.as_millis() as u64)
                )
                .to_string(),
                _ => t!("agent-view-working").to_string(),
            }
        };
        let waiting = *status == ThreadStatus::NeedsInput;
        // Nothing beats in a background window, so nothing draws there.
        let state = if cancelling || !window.is_window_active() {
            Beacon::Still
        } else if waiting {
            Beacon::Waiting
        } else {
            Beacon::Working
        };
        let color = if waiting {
            amber()
        } else if cancelling {
            theme::text_faint()
        } else {
            theme::working()
        };
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(16.))
            .py(crate::ui::sp(4.))
            .ty(Type::Body)
            .text_color(theme::text_subtle())
            .child(beacon(state, color))
            .child(div().flex_none().child(kind.label()))
            .child(div().text_color(theme::text_faint()).child("·"))
            .child(
                div()
                    .flex_none()
                    .when(waiting, |d| d.text_color(amber()))
                    .child(label),
            )
            .when_some(
                waiting_on.filter(|_| *status == ThreadStatus::Working && !cancelling),
                |d, (what, cmd)| {
                    d.child(div().flex_none().text_color(theme::text_faint()).child("·"))
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme::text_faint())
                                .child(what),
                        )
                        .when_some(cmd, |d, cmd| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::FONT_MONO)
                                    .ty(Type::Mono)
                                    .text_color(theme::text_subtle())
                                    .child(cmd),
                            )
                        })
                },
            )
            .into_any_element()
    }

    fn toggle_phase(&mut self, key: usize, open: bool, cx: &mut Context<Self>) {
        self.phase_open.insert(key, !open);
        self.opened(Fold::Phase, key, !open);
        self.remeasure_entry(key, cx);
        cx.notify();
    }

    /// One phase of the work trail: the prose that opened it, then a summary
    /// line that folds the steps under a curved rail.
    #[allow(clippy::too_many_arguments)]
    fn render_phase(
        &mut self,
        phase: &Phase,
        content: &[Arc<Entry>],
        base: usize,
        cwd: &Path,
        live: bool,
        active: bool,
        permission: Option<&PermissionRequest>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut col = div().flex().flex_col().min_w_0();
        if let Some(h) = phase.head
            && let Entry::Agent { text } = &*content[h]
        {
            let head = div()
                .min_w_0()
                .pt(crate::ui::sp(8.))
                .pb(crate::ui::sp(4.))
                .child(self.surface(base + h, text, MdStyle::reply(), cx))
                .into_any_element();
            col = col.child(self.arrive(base + h, head, cx));
        }
        if phase.steps.is_empty() {
            return col.into_any_element();
        }
        if phase.head.is_none() && phase.steps.len() == 1 {
            let i = phase.steps[0];
            return col
                .child(self.step(i, content, base, cwd, live, permission, window, cx))
                .into_any_element();
        }
        // A subagent's call waiting for an answer opens its Agent call's phase.
        let asking_parent = permission.and_then(|p| {
            content.iter().find_map(|e| match &**e {
                Entry::Tool(t) if t.id == p.tool_call_id => t.parent.clone(),
                _ => None,
            })
        });
        let asking = permission.is_some_and(|p| {
            phase.steps.iter().any(|&i| {
                matches!(&*content[i], Entry::Tool(t)
                    if t.id == p.tool_call_id || asking_parent.as_deref() == Some(t.id.as_str()))
            })
        });
        let key = base + phase.head.unwrap_or(phase.steps[0]);
        let open = self
            .phase_open
            .get(&key)
            .copied()
            .unwrap_or(active || asking);
        let steps: Vec<&Entry> = phase.steps.iter().map(|&i| &*content[i]).collect();
        let (glyph, summary) = phase_summary(&steps);
        let failed = phase_failed(&steps);
        let phase_name = summary.clone();
        let group: SharedString = format!("phase-{key}").into();
        col = col.child(
            div()
                .id(("phase", key))
                .group(group.clone())
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .py(crate::ui::sp(4.))
                .min_w_0()
                .cursor_pointer()
                .child(icon(glyph, 14.).text_color(theme::text_subtle()))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Body)
                        .text_color(theme::text_subtle())
                        .group_hover(group.clone(), |s| s.text_color(theme::text_muted()))
                        .child(summary),
                )
                // Folded, a failure inside would go unseen.
                .when(!open && failed > 0, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(crate::ui::sp(4.))
                            .ty(Type::Body)
                            .text_color(theme::error())
                            .child(icon("cancel01", 12.).text_color(theme::error()))
                            .child(t!("agent-view-work-failed", count = failed)),
                    )
                })
                .child(chevron(
                    ("phase-chevron", key),
                    open,
                    icon("arrow-right01", 12.)
                        .text_color(theme::text_faint())
                        .group_hover(group, |s| s.text_color(theme::text_muted())),
                ))
                .role(gpui::Role::Button)
                .aria_label(phase_name)
                .aria_expanded(open)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_phase(key, open, cx))),
        );
        if !open && !self.shutting(Fold::Phase, key, cx) {
            return col.into_any_element();
        }
        let n = phase.steps.len();
        let mut rail = div().flex().flex_col().flex_none().min_w_0();
        for (k, &i) in phase.steps.iter().enumerate() {
            let row = self.step(i, content, base, cwd, live, permission, window, cx);
            rail = rail.child(rail_step(k + 1 == n, row));
        }
        let rail = self.unfold(Fold::Phase, key, rail.into_any_element(), cx);
        // A long live phase scrolls inside a window that follows its newest
        // step until scrolled up, and again once back at the bottom.
        if active && !asking && n >= LIVE_WINDOW_STEPS {
            let scroll = match &self.live_scroll {
                Some((k, h)) if *k == key => h.clone(),
                _ => {
                    let h = ScrollHandle::new();
                    self.live_scroll = Some((key, h.clone()));
                    h
                }
            };
            let at_bottom = scroll.offset().y <= -scroll.max_offset().y + px(2.);
            if at_bottom {
                scroll.scroll_to_bottom();
            }
            let hidden_above = scroll.offset().y < -px(1.);
            let wheel = scroll.clone();
            col.child(
                div()
                    .relative()
                    .min_w_0()
                    // The window takes the wheel while it can move that way;
                    // at either end the conversation scrolls instead.
                    .on_scroll(move |ev: &ScrollEvent, window, cx| {
                        let page = wheel.bounds().size;
                        let dy = ev.delta.pixel_delta(window.line_height(), page).y;
                        let before = wheel.offset().y - dy;
                        let max = wheel.max_offset().y;
                        if (dy > px(0.) && before < px(0.)) || (dy < px(0.) && before > -max) {
                            cx.stop_propagation();
                        }
                    })
                    .child(
                        div()
                            .id(("phase-window", key))
                            .max_h(px(LIVE_WINDOW_H))
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .child(rail),
                    )
                    .when(hidden_above, |d| {
                        d.child(div().absolute().top_0().left_0().right_0().h(px(32.)).bg(
                            linear_gradient(
                                180.,
                                linear_color_stop(theme::background(), 0.),
                                linear_color_stop(theme::background().opacity(0.), 1.),
                            ),
                        ))
                    }),
            )
            .into_any_element()
        } else {
            col.child(rail).into_any_element()
        }
    }
}

impl ThreadView {
    /// A step of the trail; an Agent call carries its subagent's calls beneath
    /// it while it runs, while one of them waits for an answer, or when opened.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        i: usize,
        content: &[Arc<Entry>],
        base: usize,
        cwd: &Path,
        live: bool,
        permission: Option<&PermissionRequest>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row = self.activity_row(base + i, &content[i], cwd, live, permission, window, cx);
        let Entry::Tool(agent) = &*content[i] else {
            return row;
        };
        let calls = subagent_calls(content, &agent.id);
        if calls.is_empty() {
            return row;
        }
        let running = live && matches!(agent.status, ToolStatus::Pending | ToolStatus::InProgress);
        let asking = permission.is_some_and(|p| {
            calls
                .iter()
                .any(|&c| matches!(&*content[c], Entry::Tool(t) if t.id == p.tool_call_id))
        });
        if !(running
            || asking
            || self.open.contains(&(base + i))
            || self.shutting(Fold::Row, base + i, cx))
        {
            return row;
        }
        let n = calls.len();
        let mut rail = div().flex().flex_col().min_w_0().pl(crate::ui::sp(4.));
        for (k, &c) in calls.iter().enumerate() {
            let child = self.activity_row(base + c, &content[c], cwd, live, permission, window, cx);
            rail = rail.child(rail_step(k + 1 == n, child));
        }
        let rail = self.unfold(Fold::Row, base + i, rail.into_any_element(), cx);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(row)
            .child(rail)
            .into_any_element()
    }
}

/// Steps in the trail between two stretches of prose.
#[derive(Clone)]
struct Phase {
    /// The prose that opened the phase.
    head: Option<usize>,
    steps: Vec<usize>,
}

/// The entries of a turn shown as its reply: the agent messages it ends with.
/// A settled turn that ends in tool calls instead (Droid ticks its todo list
/// after writing the summary) keeps its last agent messages as the reply, so
/// the summary doesn't fold away with the work.
fn reply_span(content: &[Arc<Entry>], settled: bool) -> Range<usize> {
    let run_start = |end: usize| {
        content[..end]
            .iter()
            .rposition(|e| !matches!(&**e, Entry::Agent { .. }))
            .map_or(0, |i| i + 1)
    };
    let tail = run_start(content.len());
    let tail_has_text = content[tail..]
        .iter()
        .any(|e| matches!(&**e, Entry::Agent { text } if !text.trim().is_empty()));
    if !settled || tail_has_text {
        return tail..content.len();
    }
    match content
        .iter()
        .rposition(|e| matches!(&**e, Entry::Agent { text } if !text.trim().is_empty()))
    {
        Some(last) => run_start(last)..last + 1,
        None => content.len()..content.len(),
    }
}

/// How a turn's entries split on screen.
struct TurnParts {
    /// 1 when the turn opens with the user's prompt or an [`Entry::AutoTurn`].
    body_start: usize,
    /// Notices and compactions drawn after everything else.
    trailing_notices: usize,
    /// The rest, the content, is indexed from `body_start`: its reply,
    reply: Range<usize>,
    /// the plan kept above the reply once settled,
    plan: Option<usize>,
    /// and the work folded behind "Worked for".
    work: Vec<usize>,
}

/// What the entry that opens a turn records about it: when it started, and
/// once it settled, how long it took and the tokens it used.
#[derive(Clone, Copy)]
struct TurnStamp {
    at: u64,
    elapsed_ms: Option<u64>,
    tokens: Option<u64>,
}

/// The stamp of `e` when it opens a turn: a prompt, or an [`Entry::AutoTurn`].
fn turn_stamp(e: &Entry) -> Option<TurnStamp> {
    match *e {
        Entry::User {
            at,
            elapsed_ms,
            tokens,
            ..
        }
        | Entry::AutoTurn {
            at,
            elapsed_ms,
            tokens,
            ..
        } => Some(TurnStamp {
            at,
            elapsed_ms,
            tokens,
        }),
        _ => None,
    }
}

fn turn_parts(entries: &[Arc<Entry>], live: bool) -> TurnParts {
    let body_start = usize::from(entries.first().and_then(|e| turn_stamp(e)).is_some());
    let body = &entries[body_start..];
    let trailing_notices = body
        .iter()
        .rev()
        .take_while(|e| matches!(&***e, Entry::Notice { .. } | Entry::Compacted { .. }))
        .count();
    let content = &body[..body.len() - trailing_notices];
    let reply = reply_span(content, !live);
    // While the agent works the latest plan sits in the trail; once settled it
    // stays visible above the reply rather than folding away with the work.
    let plan = (!live)
        .then(|| {
            (0..content.len())
                .rev()
                .filter(|i| !reply.contains(i))
                .find(|&i| matches!(*content[i], Entry::Plan { .. }))
        })
        .flatten();
    let work = (0..content.len())
        .filter(|&i| !reply.contains(&i) && Some(i) != plan && !nested(content, i))
        .collect();
    TurnParts {
        body_start,
        trailing_notices,
        reply,
        plan,
        work,
    }
}

/// A turn split into phases: prose starts one, thoughts and tool calls join the current one.
fn phases_of(content: &[Arc<Entry>], work: &[usize]) -> Vec<Phase> {
    let mut phases: Vec<Phase> = Vec::new();
    for &i in work {
        match &*content[i] {
            Entry::Agent { .. } => phases.push(Phase {
                head: Some(i),
                steps: Vec::new(),
            }),
            _ => match phases.last_mut() {
                Some(p) => p.steps.push(i),
                None => phases.push(Phase {
                    head: None,
                    steps: vec![i],
                }),
            },
        }
    }
    phases
}

/// The calls a subagent made, nested under its Agent call rather than in the trail.
fn subagent_calls(content: &[Arc<Entry>], parent: &str) -> Vec<usize> {
    (0..content.len())
        .filter(|&i| matches!(&*content[i], Entry::Tool(t) if t.parent.as_deref() == Some(parent)))
        .collect()
}

/// A call whose Agent call is in the same turn: it shows under that one.
fn nested(content: &[Arc<Entry>], i: usize) -> bool {
    let Entry::Tool(t) = &*content[i] else {
        return false;
    };
    t.parent.as_deref().is_some_and(|p| {
        content
            .iter()
            .any(|e| matches!(&**e, Entry::Tool(o) if o.id == p))
    })
}

/// The icon of a phase's main kind of work and a line of what it did:
/// "Edited 2 files · Ran a command".
/// How many steps of a phase failed: a tool that reported it, or a command
/// that ended with another code than 0.
fn phase_failed(steps: &[&Entry]) -> usize {
    steps
        .iter()
        .filter(|e| {
            matches!(e, Entry::Tool(t)
                if t.status == ToolStatus::Failed || t.exit_code.is_some_and(|c| c != 0))
        })
        .count()
}

fn phase_summary(steps: &[&Entry]) -> (&'static str, String) {
    let mut files: HashSet<String> = HashSet::new();
    let (mut edits, mut runs, mut reads, mut searches, mut agents, mut other, mut plans) =
        (0, 0, 0, 0, 0, 0, 0);
    for e in steps {
        match e {
            Entry::Tool(t) if t.is_subagent() => agents += 1,
            Entry::Tool(t) => match t.kind.as_str() {
                "edit" | "delete" | "move" => {
                    edits += 1;
                    let path = t.locations.first().cloned().or_else(|| {
                        t.content.iter().find_map(|c| match c {
                            ToolContent::Diff { path, .. } => Some(path.clone()),
                            _ => None,
                        })
                    });
                    files.insert(path.map_or_else(|| t.title.clone(), |p| p.display().to_string()));
                }
                "execute" => runs += 1,
                "read" => reads += 1,
                "search" | "fetch" => searches += 1,
                "think" => {}
                _ => other += 1,
            },
            Entry::Plan { .. } => plans += 1,
            _ => {}
        }
    }
    let mut parts = Vec::new();
    if edits > 0 {
        parts.push(t!("agent-view-work-edited", count = files.len().max(1)).to_string());
    }
    if reads > 0 && searches == 0 {
        parts.push(t!("agent-view-work-read", count = reads).to_string());
    } else if reads + searches > 0 {
        parts.push(t!("agent-view-work-explored").to_string());
    }
    if runs > 0 {
        parts.push(t!("agent-view-work-ran-commands", count = runs).to_string());
    }
    if agents > 0 {
        parts.push(t!("agent-view-work-ran-agents", count = agents).to_string());
    }
    if other > 0 {
        parts.push(t!("agent-view-work-used-tools", count = other).to_string());
    }
    if plans > 0 {
        parts.push(t!("agent-view-work-plan").to_string());
    }
    if parts.is_empty() {
        parts.push(t!("agent-view-work-thought").to_string());
    }
    // Ties go to the kind listed first.
    let kinds = [
        (edits, "pencil-edit01"),
        (runs, "computer-terminal01"),
        (reads + searches, "search01"),
        (agents, "bot"),
        (other, "wrench01"),
    ];
    let glyph = kinds
        .iter()
        .fold(
            (0, "ai-idea"),
            |best, &(n, g)| if n > best.0 { (n, g) } else { best },
        )
        .1;
    (glyph, parts.join(" · "))
}

/// A step under a phase: a spine down the left that curves into the row.
fn rail_step(last: bool, row: AnyElement) -> AnyElement {
    crate::ui::tree_item(last, 15., 0., row)
}

/// Under a settled reply: copy it, and when it was sent and what it used.
/// Shown on hover, and always for the latest turn.
fn turn_footer(
    ix: usize,
    reply: String,
    at: u64,
    tokens: Option<u64>,
    elapsed_ms: Option<u64>,
    latest: bool,
) -> AnyElement {
    let mut meta = vec![fmt_clock(at)];
    if let Some(ms) = elapsed_ms {
        meta.push(fmt_elapsed(ms));
    }
    if let Some(n) = tokens {
        meta.push(t!("agent-view-tokens", count = super::thread::fmt_count(n)).to_string());
    }
    let meta: Vec<String> = meta.into_iter().filter(|m| !m.is_empty()).collect();
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .h(px(28.))
        .px(crate::ui::sp(8.))
        .when(!latest, |d| {
            d.opacity(0.)
                .group_hover(SharedString::from(format!("turn-{ix}")), |s| s.opacity(1.))
        })
        .child(markdown::copy_button(("reply-copy", ix), reply))
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_faint())
                .child(meta.join(" · ")),
        )
        .into_any_element()
}

/// How many messages an older "Compacted the conversation (n messages
/// summarized)." notice speaks of, for transcripts from before the marker.
fn legacy_compaction(text: &str) -> Option<u64> {
    let rest = text.strip_prefix("Compacted the conversation (")?;
    rest.split_whitespace().next()?.parse().ok()
}

/// A rule across the transcript where the conversation was summarized: what
/// is above it is no longer in the agent's context word for word.
fn compaction_divider(removed: u64, before: Option<u64>, after: Option<u64>) -> AnyElement {
    let mut parts = vec![t!("agent-view-compacted")];
    if removed > 0 {
        parts.push(t!("agent-view-compacted-messages", count = removed));
    }
    match (before, after) {
        (Some(b), Some(a)) => parts.push(t!(
            "agent-view-compacted-context-change",
            before = b,
            after = a
        )),
        (Some(b), None) => parts.push(t!("agent-view-compacted-context-was", before = b)),
        (None, Some(a)) => parts.push(t!("agent-view-compacted-context-now", after = a)),
        (None, None) => {}
    }
    let label = parts.join(" · ");
    rule_divider(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .child(icon("archive02", 13.).text_color(theme::text_subtle()))
            .child(label)
            .into_any_element(),
    )
}

/// What woke the agent, in a turn's row: "cuota finished" for Claude Code's
/// `Agent "cuota" completed`, else its words as they are.
fn shown_cause(cause: &str) -> String {
    let cause = crate::redact::chat_text(cause).0.into_owned();
    match finished_name(&cause) {
        Some(name) => t!("agent-view-turn-cause-finished", name = name).to_string(),
        None => cause,
    }
}

/// The name in a summary of the form `<kind> "<name>" completed…`, as
/// Claude Code says a subagent, a command or a workflow ended.
fn finished_name(cause: &str) -> Option<&str> {
    let (kind, rest) = cause.split_once(" \"")?;
    let (name, after) = rest.rsplit_once("\" completed")?;
    let plain = |s: &str| !s.contains('"');
    (plain(kind) && !name.is_empty() && plain(after)).then_some(name)
}

/// What woke the agent, ahead of its turn's "Worked for": brighter than the
/// row, as the part that differs from turn to turn.
fn woke_by(cause: String) -> AnyElement {
    div()
        .flex()
        .flex_shrink(1.)
        .min_w_0()
        .items_center()
        .gap(crate::ui::sp(6.))
        .ty(Type::Body)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(theme::text_muted())
                .child(cause),
        )
        .child(div().flex_none().text_color(theme::text_faint()).child("·"))
        .into_any_element()
}

/// A rule across the transcript with `label` in its middle.
fn rule_divider(label: AnyElement) -> AnyElement {
    let rule = || div().flex_1().h(px(1.)).bg(theme::fill_selected());
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(12.))
        .child(rule())
        .child(label)
        .child(rule())
        .into_any_element()
}

fn notice_row(text: &str, error: bool, mark: Option<NoticeMark>) -> AnyElement {
    let glyph = match (error, mark) {
        (true, _) => icon("alert-circle", 14.)
            .text_color(red().opacity(0.85))
            .into_any_element(),
        (false, Some(NoticeMark::Busy)) => {
            crate::ui::spinner(14., theme::mix(0.45)).into_any_element()
        }
        (false, Some(NoticeMark::Passed)) => icon("checkmark-circle02", 14.)
            .text_color(theme::success())
            .into_any_element(),
        (false, None) => icon("pause", 14.)
            .text_color(theme::text_faint())
            .into_any_element(),
    };
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(6.))
        .ty(Type::Body)
        .text_color(if error {
            red().opacity(0.85)
        } else {
            theme::text_subtle()
        })
        .child(glyph)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(crate::redact::chat_text(text).0.into_owned()),
        )
        .into_any_element()
}

impl Focusable for ThreadView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered = true;
        self.flush_pending(window, cx);
        self.step_glide(window);
        self.step_travel(window, cx);
        let spacing = crate::ui::space_scale();
        if spacing != self.spacing {
            self.spacing = spacing;
            self.list.remeasure();
        }
        self.refresh_search(cx);
        self.sync_unread(window, cx);
        let search_bar = self.render_search_bar(cx);
        let jump_button = self.jump_layer(window, cx);
        let queue = self.render_queue(cx);
        let pinned = self.pinned_question(window, cx);
        let live_work = self.render_live_work(cx);
        if pinned.is_none() && live_work.is_none() {
            self.above_input.set(0.);
        }
        // The live work row has no card to sit on and leaves room for the
        // raccoon at its end: alone, it stays down on the input.
        let above = if pinned.is_some() {
            self.above_input.get()
        } else {
            0.
        };
        if (above - self.perched_on).abs() >= 0.5 {
            self.perched_on = above;
            self.sync_mascot(cx);
        }
        let above_input = (pinned.is_some() || live_work.is_some()).then(|| {
            let measured = self.above_input.clone();
            let me = cx.entity_id();
            div()
                .relative()
                .flex()
                .flex_col()
                .children(pinned)
                .children(live_work)
                .child(
                    gpui::canvas(
                        move |bounds, _, cx| {
                            let h = f32::from(bounds.size.height);
                            // Drawn again, the raccoon moves to the new height.
                            if (h - measured.replace(h)).abs() >= 0.5 {
                                cx.notify(me);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
        });
        let menu = self.render_selection_menu(cx);
        let note = self.render_note_box(cx);
        let outline_room = self.outline_room(window, cx);
        let outline = self.render_outline(cx);
        div()
            .id("thread-view")
            .key_context("ThreadView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.note.is_some() {
                        this.finish_note(false, window, cx);
                    }
                    if this.clear_selection() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev, _, cx| this.select_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev, _, cx| this.select_end(ev, cx)),
            )
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .font_sans()
            .text_color(theme::content())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // The list stops short of the outline's lane when the
                        // session is too narrow to hold it in its margin.
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .right(outline_room)
                            .child(
                                list(self.list.clone(), cx.processor(Self::render_item))
                                    .size_full(),
                            ),
                    )
                    .children(outline)
                    .when_some(search_bar, |d, bar| d.child(bar))
                    .children(jump_button),
            )
            .when_some(above_input, |d, a| d.child(a))
            .when_some(queue, |d, q| d.child(q))
            .when_some(menu, |d, m| d.child(m))
            .when_some(note, |d, n| d.child(n))
    }
}

/// The turn whose prompt the view goes to from `turn`, the one at its top.
/// Back from the middle of a turn goes to that turn's own prompt first. None
/// is past the last prompt: the end of the session.
fn prompt_step(turn: usize, at_start: bool, turns: usize, forward: bool) -> Option<usize> {
    if forward {
        Some(turn + 1).filter(|&t| t < turns)
    } else if at_start {
        Some(turn.saturating_sub(1))
    } else {
        Some(turn)
    }
}

/// A PDF sent with a prompt, by name; a click opens it.
fn document_chip(id: usize, path: PathBuf, cx: &Context<ThreadView>) -> AnyElement {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    div()
        .id(("user-document", id))
        .map(|d| crate::ui::labelled(d, gpui::Role::Button, format!("Open {name}")))
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .h(px(24.))
        .max_w(px(280.))
        .px(crate::ui::sp(8.))
        .rounded(crate::ui::rad(8.))
        .bg(theme::fill_selected())
        .ty(Type::Label)
        .cursor_pointer()
        .hover(|s| s.bg(theme::mix(0.14)))
        .child(icon("pdf01", 12.).text_color(theme::text_subtle()))
        .child(div().truncate().text_color(theme::text_muted()).child(name))
        .on_click(
            cx.listener(move |_, _, _, cx| cx.emit(ThreadViewEvent::OpenFile(path.clone(), None))),
        )
        .into_any_element()
}

/// The box an image sent in a message shows in: its own size, scaled down to
/// fit `max_w` by `max_h` and never up, so a small image is not stretched
/// across a tall box. None when the file's size can't be read.
fn thumb_size(path: &Path, max_w: f32, max_h: f32) -> Option<(f32, f32)> {
    thread_local! {
        static SIZES: RefCell<HashMap<PathBuf, Option<(f32, f32)>>> = RefCell::new(HashMap::new());
    }
    let natural = SIZES.with(|m| {
        *m.borrow_mut().entry(path.to_path_buf()).or_insert_with(|| {
            imagesize::size(path)
                .ok()
                .map(|s| (s.width as f32, s.height as f32))
        })
    })?;
    Some(fit(natural, max_w, max_h))
}

/// `natural` scaled down to fit `max_w` by `max_h`, keeping its shape.
fn fit((w, h): (f32, f32), max_w: f32, max_h: f32) -> (f32, f32) {
    if w <= 0. || h <= 0. {
        return (max_w.min(48.), max_h.min(48.));
    }
    let scale = (max_w / w).min(max_h / h).min(1.);
    ((w * scale).round().max(1.), (h * scale).round().max(1.))
}

/// A prompt long enough to show folded under a "Show more".
fn prompt_is_long(text: &str) -> bool {
    text.lines().count() > 8 || text.len() > 700
}

/// What a folded prompt shows: its first lines, cut short. `None` when it
/// shows whole.
fn folded_prompt(text: &str, expanded: bool) -> Option<String> {
    if expanded || !prompt_is_long(text) {
        return None;
    }
    let mut cut: String = text.lines().take(6).collect::<Vec<_>>().join("\n");
    if let Some((i, _)) = cut.char_indices().nth(560) {
        // Long lines: stop at the last space before the limit, not in a word.
        let end = cut[..i].rfind(char::is_whitespace).unwrap_or(i);
        cut.truncate(end);
    }
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    Some(cut)
}

/// A prompt as it is drawn: what was typed, without the backticks and the
/// fence lines, and where the code between them sits. Nothing else is read as
/// Markdown, so `*args` and `# no heading` stay as typed.
pub(super) fn prompt_text(typed: &str) -> (String, Vec<Range<usize>>) {
    if !typed.contains('`') {
        return (typed.to_string(), Vec::new());
    }
    let (mut out, mut code) = (String::with_capacity(typed.len()), Vec::new());
    let mut fence: Option<usize> = None;
    for line in typed.split('\n') {
        if line.trim_start().starts_with("```") {
            match fence.take() {
                Some(start) => code.push(start..out.len().max(start)),
                None => fence = Some(out.len()),
            }
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        if fence.is_some() {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(open) = rest.find('`') {
            let after = &rest[open + 1..];
            // A lone backtick, or two with nothing between, is not code.
            let Some(close) = after.find('`').filter(|&c| c > 0) else {
                break;
            };
            out.push_str(&rest[..open]);
            code.push(out.len()..out.len() + close);
            out.push_str(&after[..close]);
            rest = &after[close + 1..];
        }
        out.push_str(rest);
    }
    // A fence still open, as in a folded prompt: code to the end.
    if let Some(start) = fence {
        code.push(start..out.len());
    }
    code.retain(|r| !r.is_empty());
    (out, code)
}

/// The text runs of a prompt of `len` bytes: mono over `code`, sans elsewhere.
fn prompt_runs(len: usize, code: &[Range<usize>]) -> Vec<TextRun> {
    let run = |len: usize, mono: bool| TextRun {
        len,
        font: if mono {
            gpui::font(theme::FONT_MONO)
        } else {
            theme::sans()
        },
        color: theme::content(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let (mut runs, mut at) = (Vec::new(), 0);
    for r in code {
        if r.start > at {
            runs.push(run(r.start - at, false));
        }
        runs.push(run(r.len(), true));
        at = r.end;
    }
    if len > at {
        runs.push(run(len - at, false));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_counts_the_steps_that_failed() {
        let tool = |status: &str, code: Option<i64>| {
            let mut t: ToolCall = serde_json::from_value(serde_json::json!({
                "id": "t", "title": "npm test", "kind": "execute", "status": status,
            }))
            .unwrap();
            t.exit_code = code;
            Entry::Tool(t)
        };
        let (ok, failed, exited) = (
            tool("completed", Some(0)),
            tool("failed", None),
            tool("completed", Some(1)),
        );
        assert_eq!(phase_failed(&[&ok, &failed, &exited]), 2);
        assert_eq!(phase_failed(&[&ok]), 0);
    }

    #[test]
    fn code_in_a_prompt_is_marked_and_nothing_else_is_read() {
        let (text, code) = prompt_text("run `npm test` with *args\n# no heading");
        assert_eq!(text, "run npm test with *args\n# no heading");
        assert_eq!(&text[code[0].clone()], "npm test");
        assert_eq!(code.len(), 1);
        // The fence's own lines are not drawn.
        let (text, code) = prompt_text("see:\n```ts\nlet a = 1;\nlet b = 2;\n```\nok?");
        assert_eq!(text, "see:\nlet a = 1;\nlet b = 2;\nok?");
        assert_eq!(&text[code[0].clone()], "\nlet a = 1;\nlet b = 2;");
        // A lone backtick stays; a fence cut by the fold is code to the end.
        assert_eq!(prompt_text("it`s fine"), ("it`s fine".to_string(), vec![]));
        let (text, code) = prompt_text("x\n```\nTypeError: y");
        assert_eq!(&text[code[0].clone()], "\nTypeError: y");
        // The runs cover the text, whatever the ranges.
        let runs = prompt_runs(text.len(), &code);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), text.len());
    }

    #[test]
    fn a_long_prompt_folds_at_a_line_and_never_inside_a_word() {
        let lines: Vec<String> = (1..=12).map(|n| format!("line {n}")).collect();
        let folded = folded_prompt(&lines.join("\n"), false).unwrap();
        assert_eq!(folded, "line 1\nline 2\nline 3\nline 4\nline 5\nline 6…");
        let folded = folded_prompt(&"word ".repeat(200), false).unwrap();
        assert!(folded.ends_with("word…"), "{folded}");
        assert_eq!(folded_prompt("short", false), None);
    }

    #[test]
    fn shift_page_keys_step_through_the_prompts() {
        // Back from the middle of the third turn goes to its own prompt first.
        assert_eq!(prompt_step(2, false, 4, false), Some(2));
        assert_eq!(prompt_step(2, true, 4, false), Some(1));
        assert_eq!(prompt_step(0, true, 4, false), Some(0));
        assert_eq!(prompt_step(2, true, 4, true), Some(3));
        // After the last prompt comes the end of the session.
        assert_eq!(prompt_step(3, false, 4, true), None);
    }

    #[test]
    fn a_sent_image_keeps_its_shape_and_is_never_enlarged() {
        // A small strip stays its own size instead of filling a tall box.
        assert_eq!(fit((73., 18.), 400., 220.), (73., 18.));
        // A big screenshot shrinks to the box, keeping its shape.
        assert_eq!(fit((1254., 1254.), 400., 220.), (220., 220.));
        assert_eq!(fit((1600., 400.), 400., 220.), (400., 100.));
        // A broken header doesn't give a zero-sized box.
        assert_eq!(fit((0., 0.), 400., 220.), (48., 48.));
    }

    fn agent(text: &str) -> Arc<Entry> {
        Arc::new(Entry::Agent { text: text.into() })
    }

    fn tool(title: &str) -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "type": "tool", "id": title, "title": title, "kind": "other", "status": "completed",
            }))
            .unwrap(),
        )
    }

    #[test]
    fn a_finished_task_is_named_by_its_name() {
        assert_eq!(finished_name("Agent \"cuota\" completed"), Some("cuota"));
        assert_eq!(
            finished_name("Background command \"npm test\" completed (exit code 0)"),
            Some("npm test")
        );
        assert_eq!(
            finished_name("Agent \"say \"hi\" twice\" completed"),
            Some("say \"hi\" twice")
        );
        assert_eq!(finished_name("A scheduled wakeup fired"), None);
        assert_eq!(
            finished_name("Background command \"x\" failed with exit code 1"),
            None
        );
        assert_eq!(
            shown_cause("A scheduled wakeup fired"),
            "A scheduled wakeup fired"
        );
    }

    #[test]
    fn only_work_that_is_to_end_keeps_the_view_redrawing() {
        let work = |open_ended: bool| super::super::LiveWork {
            name: "x".into(),
            started: 0,
            subagent: None,
            open_ended,
        };
        assert!(!ticks_for(&ThreadStatus::Idle, &[], false));
        assert!(ticks_for(&ThreadStatus::Working, &[], false));
        assert!(ticks_for(&ThreadStatus::NeedsInput, &[], false));
        assert!(ticks_for(&ThreadStatus::Idle, &[work(false)], false));
        // A worker's time counts on in the line above the input.
        assert!(ticks_for(&ThreadStatus::Idle, &[], true));
        assert!(
            !ticks_for(&ThreadStatus::Idle, &[work(true)], false),
            "a dev server in the background"
        );
        assert!(ticks_for(
            &ThreadStatus::Idle,
            &[work(true), work(false)],
            false
        ));
    }

    #[test]
    fn docs_of_removed_or_replaced_entries_are_dropped() {
        let entries = [
            agent("kept"),
            tool("Read"),
            Arc::new(Entry::Thought {
                text: "kept too".into(),
            }),
        ];
        let docs = || -> HashMap<usize, ()> { [(0, ()), (1, ()), (2, ())].into() };
        let left = |mut docs: HashMap<usize, ()>| {
            let mut left: Vec<usize> = docs.drain().map(|(ix, _)| ix).collect();
            left.sort();
            left
        };

        let mut all = docs();
        keep_docs_of(&mut all, &entries, 0);
        assert_eq!(left(all), [0, 2]);

        let mut tail = docs();
        keep_docs_of(&mut tail, &entries, 2);
        assert_eq!(left(tail), [0, 1, 2]);

        let mut past_the_end = docs();
        keep_docs_of(&mut past_the_end, &entries, 9);
        assert_eq!(left(past_the_end), [0, 1, 2]);
    }

    #[test]
    fn reply_is_the_agent_messages_a_turn_ends_with() {
        let content = [
            tool("Read"),
            agent("looking"),
            tool("Grep"),
            agent("summary"),
            agent("more"),
        ];
        assert_eq!(reply_span(&content, true), 3..5);
        assert_eq!(reply_span(&content, false), 3..5);
    }

    #[test]
    fn settled_reply_survives_tool_calls_after_it() {
        let content = [
            tool("Read"),
            agent("summary"),
            agent("more"),
            tool("TodoWrite"),
            agent("  "),
        ];
        assert_eq!(reply_span(&content, false), 4..5);
        assert_eq!(reply_span(&content, true), 1..3);
        let content = &content[..4];
        assert_eq!(reply_span(content, true), 1..3);
        assert_eq!(reply_span(content, false), 4..4);
    }

    #[test]
    fn long_expanded_turn_splits_into_per_phase_list_rows() {
        let mut entries = vec![Arc::new(Entry::User {
            text: "do 1000 steps".into(),
            at: 0,
            elapsed_ms: None,
            tokens: None,
            message_id: None,
            shell_changes: Vec::new(),
        })];
        for i in 0..1000 {
            entries.push(agent(&format!("step {i}")));
            entries.push(tool("Read"));
        }
        entries.push(agent("LONGTHREAD-END"));
        let turns = turns_of(&entries);
        assert_eq!(turns.len(), 1);

        // Folded finished turn stays a single list row.
        let empty = HashSet::new();
        let (rows, long) = build_rows_from(&turns, &entries, |_| false, &empty);
        assert_eq!(rows, vec![ListRow::Turn(0)]);
        assert!(long.is_empty());

        // Live or unfolded 1000-phase turn splits into Head + 1000 Phases + Tail.
        let (rows, long) = build_rows_from(&turns, &entries, |_| true, &empty);
        assert_eq!(rows.len(), 1002);
        assert_eq!(rows[0], ListRow::TurnHead(0));
        assert_eq!(rows[1], ListRow::TurnPhase { turn: 0, phase: 0 });
        assert_eq!(
            rows[1000],
            ListRow::TurnPhase {
                turn: 0,
                phase: 999
            }
        );
        assert_eq!(rows[1001], ListRow::TurnTail(0));
        assert_eq!(long[&0].phases.len(), 1000);
    }

    #[test]
    fn a_turn_the_agent_took_by_itself_is_its_own_turn() {
        let user = Arc::new(Entry::User {
            text: "how is it going?".into(),
            at: 100,
            elapsed_ms: Some(7_000),
            tokens: None,
            message_id: None,
            shell_changes: Vec::new(),
        });
        let woke = |at: u64, ms: u64| {
            Arc::new(Entry::AutoTurn {
                at,
                elapsed_ms: Some(ms),
                tokens: None,
                cause: None,
            })
        };
        let entries = vec![
            user,
            tool("Run"),
            agent("first report"),
            woke(200, 12_000),
            tool("Run"),
            tool("Run"),
            agent("the subagent finished"),
            woke(300, 3_000),
            agent("the second one too"),
        ];
        let turns = turns_of(&entries);
        assert_eq!(turns, vec![0..3, 3..7, 7..9]);
        // Each report is the reply of its turn, not work folded into the first.
        for (range, reply) in turns.iter().zip([
            "first report",
            "the subagent finished",
            "the second one too",
        ]) {
            let slice = &entries[range.clone()];
            let parts = turn_parts(slice, false);
            assert_eq!(parts.body_start, 1);
            let body = &slice[parts.body_start..];
            let shown: Vec<_> = body[parts.reply.clone()]
                .iter()
                .filter_map(|e| match &**e {
                    Entry::Agent { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(shown, [reply]);
        }
        // Each keeps the time it took.
        let stamps: Vec<_> = turns
            .iter()
            .map(|r| turn_stamp(&entries[r.start]).map(|s| s.elapsed_ms))
            .collect();
        assert_eq!(
            stamps,
            [Some(Some(7_000)), Some(Some(12_000)), Some(Some(3_000))]
        );
    }

    #[test]
    fn turn_without_agent_text_has_no_reply() {
        let content = [tool("Read"), tool("Grep")];
        assert_eq!(reply_span(&content, true), 2..2);
        assert_eq!(reply_span(&[], true), 0..0);
    }

    fn edit(path: &str, old: Option<&str>, new: &str, added: u32, status: &str) -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "type": "tool", "id": path, "title": "Edit", "kind": "edit", "status": status,
                "content": [{"type": "diff", "path": path, "old_text": old, "new_text": new}],
                "added": added,
            }))
            .unwrap(),
        )
    }

    #[test]
    fn turn_edits_group_finished_diffs_by_file() {
        let content = [
            edit("a.rs", Some("x"), "x\ny", 1, "completed"),
            tool("Read"),
            edit("b.rs", None, "new", 1, "completed"),
            edit("a.rs", Some("y"), "y\nz", 1, "completed"),
            edit("c.rs", None, "nope", 9, "failed"),
        ];
        let shell = [ShellChange {
            path: "/w/gen.rs".into(),
            old: Some("a".into()),
            new: "b".into(),
            added: 1,
            removed: 1,
        }];
        let edits = turn_edits(&shell, &content);
        let files: Vec<(&Path, usize)> = edits.files.iter().map(|(p, d)| (*p, d.len())).collect();
        assert_eq!(
            files,
            [
                (Path::new("a.rs"), 2),
                (Path::new("b.rs"), 1),
                (Path::new("/w/gen.rs"), 1)
            ]
        );
        assert_eq!(edits.files[0].1[1].at, DiffAt::Tool(3, 0));
        assert_eq!(edits.files[2].1[0].at, DiffAt::Shell(0));
        assert_eq!((edits.added, edits.removed), (4, 1));
    }

    #[test]
    fn changed_line_finds_the_snippet_in_the_file() {
        let file = "a\nb\nfn main() {\n    hola();\n}\n";
        assert_eq!(
            changed_line(file, Some("fn main() {\n}"), "fn main() {\n    hola();\n}"),
            Some(4)
        );
        assert_eq!(changed_line(file, None, "a\nb"), Some(1));
        assert_eq!(changed_line(file, Some("x"), "gone"), None);
    }

    fn work(kind: &str, file: Option<&str>) -> Entry {
        serde_json::from_value(serde_json::json!({
            "type": "tool",
            "id": kind,
            "title": kind,
            "kind": kind,
            "status": "completed",
            "locations": file.map(|f| vec![f]).unwrap_or_default(),
        }))
        .unwrap()
    }

    #[test]
    fn a_phase_names_its_main_kind_of_work_and_counts_distinct_files() {
        let (a, b) = (work("edit", Some("a.rs")), work("edit", Some("b.rs")));
        let run = work("execute", None);
        let (glyph, text) = phase_summary(&[&a, &b, &run]);
        assert_eq!(glyph, "pencil-edit01");
        assert!(text.starts_with("Edited 2 files"), "{text}");
        assert!(text.contains(" · "), "{text}");

        // Two edits to one file are still one file.
        let same = work("edit", Some("a.rs"));
        assert_eq!(phase_summary(&[&a, &same]).1, "Edited a file");
        assert_eq!(phase_summary(&[&a]).1, "Edited a file");

        let reads = [work("read", None), work("read", None)];
        let (glyph, text) = phase_summary(&[&reads[0], &reads[1]]);
        assert_eq!(glyph, "search01");
        assert_eq!(text, "Read 2 files");

        assert_eq!(phase_summary(&[]), ("ai-idea", "Thought".to_string()));
    }
}
