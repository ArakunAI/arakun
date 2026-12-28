//! Ctrl+K: one place to jump to anything, run any command, change a setting,
//! ask an agent or get a quick answer. The shell hands it what it knows
//! (`Seed`); the palette searches it with the project's files, symbols and
//! memory, ranks by match and by what the person opens (frecency), and tells
//! the shell what to do through `PaletteEvent`.
//!
//! Pure parts live beside it with their tests: `rank` (fuzzy match,
//! frecency), `query` (prefixes and chips), `clip` (clipboard), `pins`,
//! `sources` (files, symbols, memory), `actions` (what → offers),
//! `answer` (quick answers), `cloud` (work for the cloud agent), `now` (the
//! home: requests, the session on screen, profiles). `view` draws it, `top`
//! the row it is on. Sentences are read by `automation::sentence`.

pub mod actions;
pub mod answer;
pub mod clip;
pub mod cloud;
pub mod item;
pub mod now;
pub mod pins;
pub mod preview;
pub mod query;
pub mod rank;
pub mod sources;
pub mod tips;
pub mod todos;
mod top;
mod view;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    ScrollHandle, SharedString, Subscription, Task, Window,
};

use crate::automation::{self, sentence};
use crate::input::{InputEvent, TextInput};
use crate::l10n::Text;
use crate::memory::Scope as MemScope;
use crate::t;
use crate::ui::Tint;
pub use item::{Item, Kind, Lead, Preview, Tab, Target};
use query::{Chip, Lead as QueryLead, Scope};

gpui::actions!(
    palette,
    [
        MarkRow, TogglePin, PinUp, PinDown, Pinned1, Pinned2, Pinned3, Pinned4, Pinned5, Pinned6,
        Pinned7, Pinned8, Pinned9
    ]
);

/// How far left and right move the sidebar's edge, in pixels.
const WIDTH_STEP: f32 = 10.;
/// How long a new request takes no click.
const SETTLE: Duration = Duration::from_millis(400);
/// Longer than a keyboard waits before a held key repeats.
const HELD: Duration = Duration::from_millis(700);

/// Numbered lines of a file and how many lines it has.
pub type Snippet = (Vec<(u32, String)>, usize);

/// What the shell knows when the palette opens.
#[derive(Default)]
pub struct Seed {
    pub items: Vec<Item>,
    /// The visible environment's directory: files, symbols and memory come from it.
    pub root: Option<PathBuf>,
    pub project: String,
    pub branch: String,
    /// `owner/name` of the visible project on GitHub.
    pub repo: Option<String>,
    /// (project name, `owner/name`) of every project on GitHub: where `#86`
    /// is looked for, and what `#arakun 86` narrows to.
    pub repos: Vec<(String, String)>,
    pub branches: Vec<String>,
    /// (id, title) of every session, for "when X finishes".
    pub sessions: Vec<(String, String)>,
    pub read_only: bool,
    /// The head commit GitHub last showed for each pull request read in full.
    /// A merge from here is pinned to the one the confirmation shows.
    pub heads: HashMap<crate::github::pr::ItemRef, String>,
    /// The agent new sessions start with, as it reads: "Opus 5.6".
    pub agent: String,
    /// The latest failed run per branch.
    pub failures: Vec<Failure>,
    pub clipboard: Option<String>,
    /// The local hour, for what the person opens at this time of day.
    pub hour: usize,
    /// The requests, the session on screen and the profiles.
    pub now: now::Now,
    pub look: Look,
    /// arakun-pilot, when its `client.json` exists: "cloud: …" sends it work.
    pub pilot: Option<cloud::PilotSeed>,
}

/// The color schemes and the sidebar's width, which change in the palette.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// The id of the scheme in use.
    pub scheme: String,
    pub schemes: Vec<crate::theme::Palette>,
    pub width: f32,
    /// The narrowest and the widest.
    pub widths: (f32, f32),
}

/// A change shown in the window before it is kept.
#[derive(Clone, Debug, PartialEq)]
pub enum Tweak {
    /// A color scheme, by id.
    Scheme(String),
    RailWidth(f32),
    /// The profile the sidebar shows; `None` for All projects.
    Profile(Option<String>),
}

/// A failed CI run the palette can offer as context.
#[derive(Clone, Debug, Default)]
pub struct Failure {
    pub branch: String,
    /// `relay CI #4812 failed 1h ago`.
    pub what: String,
    /// The end of the failing step's log.
    pub log: Vec<String>,
    pub root: PathBuf,
    pub id: u64,
}

pub enum PaletteEvent {
    /// Do this. `keep` leaves the palette open (a setting turned in place).
    Run {
        target: Target,
        keep: bool,
    },
    /// Several marked rows at once.
    Bulk {
        op: Bulk,
        targets: Vec<Target>,
    },
    /// Tab on an answer: a session that starts from the question and the answer.
    KeepChatting {
        question: String,
        answer: String,
    },
    /// A confirmed automation.
    AddRule(sentence::Draft),
    /// A confirmed merge from the palette, of the head commit the
    /// confirmation showed: a push since then is not merged unseen.
    Merge {
        item: crate::github::pr::ItemRef,
        head: String,
    },
    /// Work for the cloud agent; the shell answers with `cloud_sent`.
    CloudTask(crate::github::pilot::TaskRequest),
    PinsChanged,
    /// An answer to what a session waits on: request `call`, its choice.
    Answer {
        env: PathBuf,
        session: SharedString,
        call: String,
        choice: usize,
    },
    /// Show this in the window, without keeping it.
    Try(Tweak),
    /// Undo what was tried.
    PutBack,
    /// Keep what was tried.
    Keep,
    /// `#86` with no such pull request listed: look it up in these repositories.
    FindPull {
        number: u64,
        repos: Vec<String>,
    },
    Dismissed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bulk {
    Open,
    Pin,
    Copy,
    Summarize,
}

/// A drill-down page: the palette shows what is inside one thing.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Project { index: usize, name: String },
    Person { login: String },
    Branches { project: String },
}

impl Page {
    fn crumbs(&self) -> Vec<(Option<&'static str>, String)> {
        match self {
            Page::Project { name, .. } => vec![(Some("folder01"), name.clone())],
            Page::Person { login } => vec![(Some("user"), login.clone())],
            Page::Branches { project } => vec![
                (None, project.clone()),
                (Some("git-branch"), t!("palette-crumb-branches").to_string()),
            ],
        }
    }

    fn placeholder(&self) -> String {
        match self {
            Page::Project { name, .. } => t!("palette-filter-project", name = name.clone()).into(),
            Page::Person { login } => t!("palette-filter-person", login = login.clone()).into(),
            Page::Branches { .. } => t!("palette-filter-branches").into(),
        }
    }
}

/// A card made for what was typed.
#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    /// The pile of requests agents wait on, at the one it is on.
    Need,
    /// "move maps to harbor".
    Move(Box<now::Move>),
    Clip(clip::Clip),
    Ask,
    Remember(sources::MemoryHit),
    Answer,
    /// A question: Enter sends it for a quick answer. Nothing goes out before.
    OfferAnswer,
    /// A sentence the parser could not read as a rule: Enter has the model read it.
    OfferRule,
    Rule(sentence::Draft),
    /// "to-do: …": Enter adds it.
    Todo(String),
    /// A merge to confirm: the pull request, its title and the head commit
    /// that Enter merges.
    Confirm(crate::github::pr::ItemRef, String, String),
    /// "cloud: …": the task for the cloud agent, and where it goes.
    Cloud(String),
}

/// The head commit a merge from the palette is pinned to: the one read when
/// it opened. None when it wasn't read, so nothing is merged.
fn head_to_merge(
    heads: &HashMap<crate::github::pr::ItemRef, String>,
    item: &crate::github::pr::ItemRef,
) -> Option<String> {
    heads.get(item).filter(|h| !h.is_empty()).cloned()
}

/// A commit as the confirmation names it: its first seven characters.
fn short_head(head: &str) -> &str {
    head.get(..7).unwrap_or(head)
}

/// A row as shown: its item, what matched, and the card it is if it is one.
#[derive(Clone, Debug)]
pub struct Entry {
    pub item: Item,
    pub ranges: Vec<Range<usize>>,
    pub card: Option<Card>,
}

/// What the list draws, in order.
#[derive(Clone, Debug)]
pub enum Row {
    Section {
        label: SharedString,
        count: Option<String>,
    },
    Pins,
    /// What to type for more, under an empty palette.
    Tips,
    Entry(usize),
    /// Entries side by side: left and right move in it.
    Strip(Strip, Range<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    /// What to do with the session on screen.
    Here,
    Profiles,
}

/// The open actions menu (→).
pub struct Menu {
    pub key: String,
    pub title: String,
    pub actions: Vec<actions::Action>,
    pub selected: usize,
}

pub struct Palette {
    /// (`owner/name`, number) already looked up for `#86`, so each is asked once.
    asked_pulls: HashSet<(String, u64)>,
    input: Entity<TextInput>,
    seed: Seed,
    files: Option<Arc<Vec<String>>>,
    symbols: Option<Arc<Vec<sources::Symbol>>>,
    indexing: bool,
    memory: Vec<(MemScope, crate::memory::Store)>,
    /// The words of each memory store, read once: searching memory runs on every keystroke.
    memory_docs: Vec<Vec<Vec<String>>>,
    /// Read off the UI thread: typing must never wait on the disk. The render
    /// path and `refilter` only look these up; a miss starts a read.
    line_counts: HashMap<String, usize>,
    counting: HashSet<String>,
    snippets: HashMap<(PathBuf, Option<u32>), Option<Snippet>>,
    reading: HashSet<(PathBuf, Option<u32>)>,
    frecency: rank::Frecency,
    pub pins: pins::Pins,
    todos: todos::Todos,
    clip: Option<clip::Clip>,
    scope: Option<Scope>,
    chips: Vec<Chip>,
    pages: Vec<Page>,
    tab: Tab,
    tabs: Vec<(Tab, usize)>,
    entries: Vec<Entry>,
    rows: Vec<Row>,
    selected: usize,
    /// Arrows moved the selection since the last keystroke: Space marks.
    nav: bool,
    marked: HashSet<String>,
    menu: Option<Menu>,
    answer: Option<answer::Answer>,
    answer_task: Option<Task<()>>,
    /// A rule the small model read from a sentence the parser could not: (sentence, rule).
    model_rule: Option<(String, sentence::Draft)>,
    rule_task: Option<Task<()>>,
    /// The sentence the model is reading as a rule, while it reads.
    reading_rule: Option<String>,
    /// Where the pile of requests is.
    ask_at: usize,
    /// The answer Enter gives, and the request it was picked on. The first
    /// Enter picks it, so an answer is never given unseen.
    armed: Option<(String, usize)>,
    /// Enter went down on the pile and is not up yet.
    enter_down: Option<Instant>,
    /// When the last answer was given.
    answered: Option<Instant>,
    /// What the window shows and is not kept.
    tried: Option<Tweak>,
    /// A merge waiting for Enter.
    confirm: Option<(crate::github::pr::ItemRef, String, String)>,
    /// A line under the list after something ran: "Copied", "Read-only…".
    note: Option<(String, bool)>,
    scroll: ScrollHandle,
    /// Re-entrancy guard: the input changes while leads are taken off it.
    taking: bool,
    /// The next change of the input keeps the note: the palette cleared it
    /// itself after something went.
    keep_note: bool,
    /// The branch a cloud task makes, under its card.
    cloud_branch: Entity<TextInput>,
    /// The branch name suggested last: while the field still holds it, it
    /// follows the task's text.
    cloud_auto: String,
    /// The task goes to the picked pull request, not to a new branch.
    cloud_to_pull: bool,
    /// A task is on its way: Enter doesn't send it twice.
    cloud_sending: bool,
    /// The task's text, branch and destination as sent: only those are
    /// cleared once the Worker took it, so a next task typed or pointed
    /// elsewhere meanwhile stays.
    cloud_sent_draft: Option<(String, String, bool)>,
    _sub: Subscription,
    _cloud_sub: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(seed: Seed, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(t!("palette-placeholder"), cx).caret_color(crate::theme::active())
        });
        let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, ev, window, cx| {
            this.on_input(*ev, window, cx)
        });
        window.focus(&input.focus_handle(cx), cx);
        let cloud_branch = cx.new(|cx| TextInput::new("pilot/branch-name", cx).mono());
        let cloud_sub = cx.subscribe_in(
            &cloud_branch,
            window,
            |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit => this.send_cloud(cx),
                InputEvent::Cancel => window.focus(&this.input.focus_handle(cx), cx),
                // Tab: "PR or new branch", as from the main field.
                InputEvent::Complete => this.tab_key(cx),
                _ => {}
            },
        );
        let cloud_to_pull = seed.pilot.as_ref().is_some_and(|p| p.pull.is_some());
        let clip = seed.clipboard.as_deref().and_then(clip::classify);
        let mut this = Self {
            asked_pulls: HashSet::new(),
            input,
            seed,
            files: None,
            symbols: None,
            indexing: false,
            memory: Vec::new(),
            memory_docs: Vec::new(),
            line_counts: HashMap::new(),
            counting: HashSet::new(),
            snippets: HashMap::new(),
            reading: HashSet::new(),
            frecency: rank::Frecency::load(),
            pins: pins::Pins::load(),
            todos: {
                let mut t = todos::Todos::load();
                t.tidy(crate::memory::now());
                t
            },
            clip,
            scope: None,
            chips: Vec::new(),
            pages: Vec::new(),
            tab: Tab::All,
            tabs: Vec::new(),
            entries: Vec::new(),
            rows: Vec::new(),
            selected: 0,
            nav: false,
            marked: HashSet::new(),
            menu: None,
            answer: None,
            answer_task: None,
            model_rule: None,
            rule_task: None,
            reading_rule: None,
            ask_at: 0,
            armed: None,
            enter_down: None,
            answered: None,
            tried: None,
            confirm: None,
            note: None,
            scroll: ScrollHandle::new(),
            taking: false,
            keep_note: false,
            cloud_branch,
            cloud_auto: String::new(),
            cloud_to_pull,
            cloud_sending: false,
            cloud_sent_draft: None,
            _sub: sub,
            _cloud_sub: cloud_sub,
        };
        this.load_files(cx);
        this.load_memory(cx);
        this.refilter(cx);
        this.selected = this.default_selection();
        this
    }

    /// Fresh rows from the shell (a setting changed, GitHub answered).
    pub fn set_items(&mut self, items: Vec<Item>, cx: &mut Context<Self>) {
        let key = self.selected_key();
        self.seed.items = items;
        self.refilter(cx);
        if let Some(i) = key.and_then(|k| self.entry_index(&k)) {
            self.selected = i;
        }
        cx.notify();
    }

    pub fn now(&self) -> &now::Now {
        &self.seed.now
    }

    /// What changed in the window while it is open. The pile stays on its
    /// request, or goes to the one that took its place.
    pub fn set_now(&mut self, now: now::Now, items: Vec<Item>, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.seed.now, now);
        self.ask_at = now::follow(&was.asks, &self.seed.now.asks, self.ask_at);
        if self
            .armed
            .as_ref()
            .is_some_and(|(call, _)| self.ask().is_none_or(|a| a.call != *call))
        {
            self.armed = None;
        }
        // The pile is gone with its last request: go on with the next row.
        let was_on_pile = matches!(self.selected_card(), Some(Card::Need));
        self.set_items(items, cx);
        if was_on_pile && !matches!(self.selected_card(), Some(Card::Need)) {
            self.selected = self.default_selection();
            cx.notify();
        }
    }

    pub fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        self.seed.look = look;
        cx.notify();
    }

    /// The request the pile is on.
    fn ask(&self) -> Option<&now::Ask> {
        self.seed.now.asks.get(self.ask_at)
    }

    fn selected_card(&self) -> Option<&Card> {
        self.selected_entry().and_then(|e| e.card.as_ref())
    }

    /// The answer picked on the request the pile is on.
    fn armed(&self) -> Option<usize> {
        let (call, i) = self.armed.as_ref()?;
        (self.ask()?.call == *call).then_some(*i)
    }

    fn arm(&mut self, i: usize, cx: &mut Context<Self>) {
        self.armed = self.ask().map(|a| (a.call.clone(), i));
        cx.notify();
    }

    /// Gives request `call` its choice `i`. The next request comes in under
    /// the pointer: the second click of a double click is not for it.
    fn give_answer(&mut self, call: &str, i: usize, cx: &mut Context<Self>) {
        if self.answered.is_some_and(|t| t.elapsed() < SETTLE) {
            return;
        }
        self.answered = Some(Instant::now());
        self.armed = None;
        if let Some(a) = self.seed.now.asks.iter().find(|a| a.call == call) {
            cx.emit(PaletteEvent::Answer {
                env: a.env.clone(),
                session: a.session.clone(),
                call: a.call.clone(),
                choice: i,
            });
        }
    }

    /// Enter on the pile: picks the first answer, then gives it. One that is
    /// held repeats, and must not go through the pile on its own.
    fn enter_ask(&mut self, cx: &mut Context<Self>) {
        let before = self.enter_down.replace(Instant::now());
        // Where the release never arrives, a pause stands for it.
        if before.is_some_and(|t| t.elapsed() < HELD) {
            return;
        }
        let Some(ask) = self.ask() else { return };
        if ask.choices.is_empty() {
            let target = ask.open.clone();
            cx.emit(PaletteEvent::Run {
                target,
                keep: false,
            });
            return;
        }
        match self.armed.clone() {
            Some((call, i)) if ask.call == call => self.give_answer(&call, i, cx),
            _ => self.arm(0, cx),
        }
    }

    /// The pile on the request after or before.
    fn flip(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.seed.now.asks.len() as isize;
        if n > 0 {
            self.armed = None;
            self.ask_at = (self.ask_at as isize + by).rem_euclid(n) as usize;
            self.refilter_keep(cx);
            cx.notify();
        }
    }

    // ---- trying ------------------------------------------------------------------------

    fn try_out(&mut self, tweak: Tweak, cx: &mut Context<Self>) {
        self.tried = Some(tweak.clone());
        cx.emit(PaletteEvent::Try(tweak));
        cx.notify();
    }

    /// Undoes what the window shows but was not kept.
    fn put_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tried.take().is_none() {
            return false;
        }
        cx.emit(PaletteEvent::PutBack);
        cx.notify();
        true
    }

    /// Enter keeps it here: a color scheme or a width. A profile opens as its
    /// row does.
    fn keeps(&self) -> bool {
        matches!(self.tried, Some(Tweak::Scheme(_) | Tweak::RailWidth(_)))
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        let note = match self.tried.take() {
            Some(Tweak::Scheme(id)) => {
                let name = self
                    .seed
                    .look
                    .schemes
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                t!("palette-note-scheme", name = name)
            }
            Some(Tweak::RailWidth(w)) => t!("palette-note-width", width = w.round() as i64),
            _ => return,
        };
        cx.emit(PaletteEvent::Keep);
        self.show_note(note, true, cx);
    }

    /// The scheme and the width the window shows.
    fn shown_scheme(&self) -> &str {
        match &self.tried {
            Some(Tweak::Scheme(id)) => id,
            _ => &self.seed.look.scheme,
        }
    }

    fn shown_width(&self) -> f32 {
        match &self.tried {
            Some(Tweak::RailWidth(w)) => *w,
            _ => self.seed.look.width,
        }
    }

    /// Left and right on a row that changes in place. False for any other.
    fn turn(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        match self.selected_entry().map(|e| &e.item.preview) {
            Some(Preview::Schemes) => {
                let all = &self.seed.look.schemes;
                let at = all.iter().position(|p| p.id == self.shown_scheme());
                if let Some(p) = at
                    .and_then(|at| at.checked_add_signed(by))
                    .and_then(|at| all.get(at))
                {
                    let id = p.id.clone();
                    self.try_out(Tweak::Scheme(id), cx);
                }
                true
            }
            Some(Preview::RailWidth) => {
                let (min, max) = self.seed.look.widths;
                let next = (self.shown_width() + WIDTH_STEP * by as f32).clamp(min, max);
                self.try_out(Tweak::RailWidth(next), cx);
                true
            }
            _ => false,
        }
    }

    // ---- lines -------------------------------------------------------------------------

    /// The strip the selection is in.
    fn strip(&self) -> Option<(Strip, Range<usize>)> {
        self.rows.iter().find_map(|r| match r {
            Row::Strip(s, range) if range.contains(&self.selected) => Some((*s, range.clone())),
            _ => None,
        })
    }

    /// Left and right in a strip. Going over the profiles shows each in the
    /// sidebar.
    fn slide(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let Some((strip, range)) = self.strip() else {
            return false;
        };
        let n = range.len() as isize;
        let at = (self.selected - range.start) as isize;
        self.selected = range.start + (at + by).rem_euclid(n) as usize;
        self.nav = true;
        if strip == Strip::Profiles
            && let Some(Target::Profile(id)) = self.selected_entry().map(|e| e.item.target.clone())
        {
            self.try_out(Tweak::Profile(id), cx);
        }
        cx.notify();
        true
    }

    /// The projects' repositories, once the shell has read them.
    pub fn set_repos(
        &mut self,
        repo: Option<String>,
        repos: Vec<(String, String)>,
        items: Vec<Item>,
        cx: &mut Context<Self>,
    ) {
        self.seed.repo = repo;
        self.seed.repos = repos;
        self.set_items(items, cx);
    }

    /// Shown under the list: what happened after a write.
    pub fn show_note(&mut self, text: impl Into<SharedString>, ok: bool, cx: &mut Context<Self>) {
        self.note = Some((text.into().to_string(), ok));
        cx.notify();
    }

    fn load_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.seed.root.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_spawn(crate::guard::task(
                    async move { sources::list_files(&root) },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.files = Some(Arc::new(files));
                this.refilter(cx);
                if !this.nav {
                    this.selected = this.default_selection();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Memory stores can be large: read and index them off the UI thread.
    fn load_memory(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.seed.root.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (memory, docs) = cx
                .background_spawn(crate::guard::task(async move {
                    let memory = sources::memory_stores(&root);
                    let docs: Vec<_> = memory
                        .iter()
                        .map(|(_, s)| crate::memory::index(&s.items))
                        .collect();
                    (memory, docs)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.memory = memory;
                this.memory_docs = docs;
                this.refilter_keep(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn index_symbols(&mut self, cx: &mut Context<Self>) {
        if self.indexing || self.symbols.is_some() {
            return;
        }
        let (Some(root), Some(files)) = (self.seed.root.clone(), self.files.clone()) else {
            return;
        };
        self.indexing = true;
        cx.spawn(async move |this, cx| {
            let symbols = cx
                .background_spawn(crate::guard::task(async move {
                    sources::index_symbols(&root, &files)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.symbols = Some(Arc::new(symbols));
                this.indexing = false;
                this.refilter(cx);
                if !this.nav {
                    this.selected = this.default_selection();
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- input ---------------------------------------------------------------------------

    fn on_input(&mut self, ev: InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Changed => {
                if self.taking {
                    return;
                }
                self.put_back(cx);
                self.armed = None;
                self.nav = false;
                if !std::mem::take(&mut self.keep_note) {
                    self.note = None;
                }
                self.take_leads(cx);
                self.follow_cloud_text(cx);
                self.menu = None;
                self.confirm = None;
                self.refilter(cx);
                self.selected = self.default_selection();
                self.scroll.scroll_to_item(0);
                self.drop_stale_requests(cx);
                cx.notify();
            }
            InputEvent::Up => self.step(-1, cx),
            InputEvent::Down => self.step(1, cx),
            InputEvent::Submit => self.submit(window, cx),
            InputEvent::SubmitAlt => self.ask_agent(cx),
            InputEvent::Cancel => self.escape(cx),
            InputEvent::Complete => self.tab_key(cx),
        }
    }

    /// Moves a typed scope character or a finished chip word off the input.
    fn take_leads(&mut self, cx: &mut Context<Self>) {
        let mut text = self.input.read(cx).text().to_string();
        let mut changed = false;
        if self.scope == Some(Scope::People)
            && self.pages.is_empty()
            && let Some((chip, rest)) = query::model_in_people(&text)
        {
            // `@opus ` typed key by key: the `@` set People before the word.
            self.scope = None;
            if !self.chips.contains(&chip) {
                self.chips.push(chip);
            }
            text = rest;
            changed = true;
        }
        while let Some((lead, rest)) = query::take(
            &text,
            self.scope.is_some() || !self.pages.is_empty(),
            &self.seed.branches,
        ) {
            match lead {
                QueryLead::Scope(s) => {
                    self.scope = Some(s);
                    self.tab = Tab::All;
                }
                QueryLead::Chip(c) => {
                    if !self.chips.contains(&c) {
                        self.chips.push(c);
                    }
                }
            }
            text = rest;
            changed = true;
        }
        if changed {
            self.taking = true;
            self.input.update(cx, |i, cx| i.set_text(text, cx));
            self.taking = false;
        }
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_string()
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            let n = menu.actions.len() as isize;
            if n > 0 {
                menu.selected = ((menu.selected as isize + delta).rem_euclid(n)) as usize;
            }
            cx.notify();
            return;
        }
        if self.entries.is_empty() {
            return;
        }
        self.nav = true;
        self.armed = None;
        self.put_back(cx);
        let shown = self.shown_tile();
        self.selected = next_line(&self.rows, self.selected, delta, shown);
        if let Some(row) = self.rows.iter().position(|r| match r {
            Row::Entry(i) => *i == self.selected,
            Row::Strip(_, range) => range.contains(&self.selected),
            _ => false,
        }) {
            // The section label above the first entry scrolls in with it.
            self.scroll
                .scroll_to_item(if self.selected == 0 { 0 } else { row });
        }
        cx.notify();
    }

    /// The entry of the profile the sidebar shows, where the strip is entered.
    fn shown_tile(&self) -> Option<usize> {
        let shown = self.seed.now.groups.as_ref()?.shown.clone();
        self.entries
            .iter()
            .position(|e| e.item.target == Target::Profile(shown.clone()))
    }

    /// The row Enter takes with nothing moved: the first result, not a card,
    /// unless the card is the point (a rule or a merge to confirm, or an
    /// offer to ask the model, which sends nothing until that Enter).
    fn default_selection(&self) -> usize {
        if self.entries.first().is_some_and(|e| {
            matches!(
                e.card,
                Some(
                    Card::Rule(_)
                        | Card::Todo(_)
                        | Card::Confirm(..)
                        | Card::Cloud(_)
                        | Card::Need
                        | Card::Move(_)
                        | Card::Ask
                        | Card::OfferAnswer
                        | Card::OfferRule
                )
            )
        }) {
            return 0;
        }
        // A copied error is why the palette was opened.
        let error = |e: &Entry| matches!(e.card, Some(Card::Clip(clip::Clip::Error(_))));
        if let Some(i) = self.entries.iter().position(error) {
            return i;
        }
        // The strips are for going to: a row comes first.
        let row = self.rows.iter().find_map(|r| match r {
            Row::Entry(i) if self.entries[*i].card.is_none() => Some(*i),
            _ => None,
        });
        row.or_else(|| self.entries.iter().position(|e| e.card.is_none()))
            .unwrap_or(0)
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.entries.get(self.selected)
    }

    fn selected_key(&self) -> Option<String> {
        self.selected_entry().map(|e| e.item.key.clone())
    }

    fn entry_index(&self, key: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.item.key == key)
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if let Some(menu) = self.menu.take() {
            if let Some(a) = menu.actions.get(menu.selected) {
                self.run_action(&menu.key, a.what.clone(), cx);
            }
            cx.notify();
            return;
        }
        // A cloud task (typed "cloud: …") goes before rows marked earlier.
        let cloud = cloud::card_task(&self.query(cx), self.seed.pilot.as_ref()).is_some();
        if !self.marked.is_empty() && !cloud {
            self.bulk(Bulk::Open, cx);
            return;
        }
        if let Some(i) = Some(self.selected) {
            self.pick(i, cx);
        }
    }

    /// A click on the entry at `i`.
    fn click(&mut self, i: usize, cx: &mut Context<Self>) {
        if i != self.selected {
            self.put_back(cx);
            self.selected = i;
        }
        self.pick(i, cx);
    }

    /// Enter on the entry at `i`.
    pub fn pick(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(i).cloned() else {
            return;
        };
        if self.keeps() {
            self.keep(cx);
            return;
        }
        match &entry.card {
            Some(Card::Need) => {
                self.enter_ask(cx);
                return;
            }
            Some(Card::Move(m)) => {
                let note = t!(
                    "palette-note-moved",
                    project = m.project.name.to_string(),
                    profile = m.to.name.to_string()
                );
                cx.emit(PaletteEvent::Run {
                    target: Target::MoveProject {
                        path: m.project.path.clone(),
                        profile: m.to.id.clone(),
                    },
                    keep: true,
                });
                self.keep_note = true;
                self.input.update(cx, |i, cx| i.set_text("", cx));
                self.show_note(note, true, cx);
                return;
            }
            Some(Card::Answer) => {
                // Enter on the answer itself: copy it.
                self.copy_answer(cx);
                return;
            }
            Some(Card::OfferAnswer) => {
                self.start_answer(cx);
                return;
            }
            // The same as Alt+Enter: the row says "Ask … about".
            Some(Card::Ask) => {
                self.ask_agent(cx);
                return;
            }
            Some(Card::OfferRule) => {
                self.start_rule(cx);
                return;
            }
            Some(Card::Rule(d)) => {
                cx.emit(PaletteEvent::AddRule(d.clone()));
                return;
            }
            Some(Card::Todo(text)) => {
                self.todos.add(text, crate::memory::now());
                self.todos.save();
                self.input.update(cx, |i, cx| i.set_text("", cx));
                self.show_note(t!("palette-note-todo-added"), true, cx);
                return;
            }
            Some(Card::Confirm(item, _, head)) => {
                cx.emit(PaletteEvent::Merge {
                    item: item.clone(),
                    head: head.clone(),
                });
                self.confirm = None;
                self.refilter(cx);
                return;
            }
            Some(Card::Cloud(_)) => {
                self.send_cloud(cx);
                return;
            }
            _ => {}
        }
        match &entry.item.target {
            Target::CloudTask => {
                self.start_cloud(cx);
                return;
            }
            Target::Todo(id) => {
                let done = self.todos.toggle(*id, crate::memory::now());
                self.todos.save();
                self.refilter_keep(cx);
                let note = if done {
                    t!("palette-note-todo-done")
                } else {
                    t!("palette-note-todo-back")
                };
                self.show_note(note, true, cx);
                return;
            }
            Target::Setting(_) => {
                cx.emit(PaletteEvent::Run {
                    target: entry.item.target.clone(),
                    keep: true,
                });
                return;
            }
            Target::Merge(item) => {
                self.ask_merge(item.clone(), entry.item.title.to_string(), cx);
                return;
            }
            Target::Copy(text) => {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    ClipboardItem::new_string(text.clone()),
                );
                self.show_note(t!("palette-note-copied"), true, cx);
                return;
            }
            _ => {}
        }
        // A row with nowhere else to go (a person) opens its page.
        if entry.item.target == Target::Nothing
            && let Some(page) = self.page_of(&entry.item)
        {
            self.enter(page, cx);
            return;
        }
        if entry.item.target == Target::Nothing {
            return;
        }
        self.record(&entry.item.key, cx);
        cx.emit(PaletteEvent::Run {
            target: entry.item.target.clone(),
            keep: false,
        });
    }

    fn record(&mut self, key: &str, cx: &mut Context<Self>) {
        if key.is_empty() || key.starts_with("card:") || key.starts_with("here:") {
            return;
        }
        self.frecency
            .record(key, crate::memory::now(), self.seed.hour);
        let f = self.frecency.clone();
        cx.background_spawn(crate::guard::task(async move { f.save() }))
            .detach();
    }

    fn ask_merge(
        &mut self,
        item: crate::github::pr::ItemRef,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.seed.read_only {
            self.show_note(
                t!("palette-note-merge-read-only", number = item.number),
                false,
                cx,
            );
            return;
        }
        // The head is read now, so the confirmation can show what Enter
        // merges. Unread, nothing is offered to merge.
        let Some(head) = head_to_merge(&self.seed.heads, &item) else {
            self.show_note(
                t!("palette-note-merge-not-loaded", number = item.number),
                false,
                cx,
            );
            return;
        };
        self.confirm = Some((item, title, head));
        self.menu = None;
        self.refilter(cx);
        self.selected = 0;
        cx.notify();
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.armed.take().is_some() || self.put_back(cx) {
        } else if self.confirm.take().is_some() {
            self.refilter(cx);
        } else if !self.marked.is_empty() {
            self.marked.clear();
        } else if !self.pages.is_empty() && self.query(cx).is_empty() {
            self.back(cx);
        } else {
            cx.emit(PaletteEvent::Dismissed);
        }
        cx.notify();
    }

    /// Tab: keep chatting from an answer, switch where a cloud task goes,
    /// else the next filter tab.
    fn tab_key(&mut self, cx: &mut Context<Self>) {
        if self.cloud_card().is_some() {
            self.toggle_cloud_target(cx);
            return;
        }
        match self.selected_card() {
            Some(Card::Need) => {
                let n = self.ask().map_or(0, |a| a.choices.len());
                if n > 0 {
                    self.arm(self.armed().map_or(0, |i| (i + 1) % n), cx);
                    return;
                }
            }
            Some(Card::Ask) => {
                self.next_model(cx);
                return;
            }
            _ => {}
        }
        if let Some(a) = &self.answer
            && !a.text.is_empty()
        {
            cx.emit(PaletteEvent::KeepChatting {
                question: a.question.clone(),
                answer: a.text.clone(),
            });
            return;
        }
        if self.tabs.len() > 1 {
            let at = self
                .tabs
                .iter()
                .position(|(t, _)| *t == self.tab)
                .unwrap_or(0);
            self.tab = self.tabs[(at + 1) % self.tabs.len()].0;
            self.refilter(cx);
            self.selected = self.default_selection();
            cx.notify();
        }
    }

    /// The next model to ask: the project's own agent, then each model.
    fn next_model(&mut self, cx: &mut Context<Self>) {
        let at = self
            .model_chip()
            .and_then(|(id, _)| query::MODELS.iter().position(|m| m.1 == id));
        self.chips.retain(|c| !matches!(c, Chip::Model { .. }));
        let next = at.map_or(0, |at| at + 1);
        if let Some((name, _, _)) = query::MODELS.get(next) {
            self.chips.extend(query::model_of(name));
        }
        self.refilter_keep(cx);
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.put_back(cx);
        self.tab = tab;
        self.refilter(cx);
        self.selected = self.default_selection();
        cx.notify();
    }

    /// → : into a page, or the actions of the row.
    fn right(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.input.read(cx).caret_at_end() {
            return false;
        }
        if let Some(menu) = self.menu.take() {
            if let Some(a) = menu.actions.get(menu.selected) {
                self.run_action(&menu.key, a.what.clone(), cx);
            }
            cx.notify();
            return true;
        }
        if self.turn(1, cx) {
            return true;
        }
        if self.query(cx).is_empty() {
            if self.slide(1, cx) {
                return true;
            }
            if matches!(self.selected_card(), Some(Card::Need)) {
                self.flip(1, cx);
                return true;
            }
        }
        let Some(entry) = self.selected_entry().cloned() else {
            return false;
        };
        if let Some(Card::Rule(_)) = entry.card {
            // "edit the rule": back to the words.
            return false;
        }
        if actions::drills(&entry.item)
            && let Some(page) = self.page_of(&entry.item)
        {
            self.enter(page, cx);
            return true;
        }
        self.open_menu(&entry.item, cx);
        true
    }

    pub fn open_menu(&mut self, item: &Item, cx: &mut Context<Self>) {
        let pinned = self.pins.has(&item.key);
        self.menu = Some(Menu {
            key: item.key.clone(),
            title: match &item.target {
                Target::Run { .. } => item.title.to_string(),
                _ => item.title.to_string(),
            },
            actions: actions::for_item(item, pinned, self.seed.read_only),
            selected: 0,
        });
        cx.notify();
    }

    fn left(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.input.read(cx).caret_at_end() && self.turn(-1, cx) {
            return true;
        }
        if self.query(cx).is_empty() {
            if self.slide(-1, cx) {
                return true;
            }
            if matches!(self.selected_card(), Some(Card::Need)) {
                self.flip(-1, cx);
                return true;
            }
        }
        if !self.pages.is_empty() && self.query(cx).is_empty() {
            self.back(cx);
            return true;
        }
        false
    }

    /// ⌫ on an empty input: up a page, else the last chip, else the scope.
    fn backspace_empty(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.input.read(cx).text().is_empty() {
            return false;
        }
        if !self.pages.is_empty() {
            self.back(cx);
        } else if self.chips.pop().is_some() || self.scope.take().is_some() {
            self.refilter(cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn run_action(&mut self, key: &str, what: actions::Do, cx: &mut Context<Self>) {
        match what {
            actions::Do::Pin => {
                if let Some(e) = self.entries.iter().find(|e| e.item.key == key).cloned() {
                    self.toggle_pin(&e.item, cx);
                }
            }
            actions::Do::Go(target) => match target {
                Target::Copy(text) => {
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        ClipboardItem::new_string(text),
                    );
                    self.show_note(t!("palette-note-copied"), true, cx);
                }
                Target::Merge(item) => {
                    let title = self
                        .entries
                        .iter()
                        .find(|e| e.item.key == key)
                        .map(|e| e.item.title.to_string())
                        .unwrap_or_default();
                    self.ask_merge(item, title, cx);
                }
                target => {
                    self.record(key, cx);
                    cx.emit(PaletteEvent::Run {
                        keep: matches!(target, Target::Setting(_)),
                        target,
                    })
                }
            },
        }
    }

    // ---- pages ---------------------------------------------------------------------------

    fn page_of(&self, item: &Item) -> Option<Page> {
        match (&item.kind, &item.target) {
            (Kind::Project, Target::Project(i)) => Some(Page::Project {
                index: *i,
                name: item.title.to_string(),
            }),
            (Kind::Person, _) => Some(Page::Person {
                login: item.key.trim_start_matches("person:").to_string(),
            }),
            (_, Target::Branches) => Some(Page::Branches {
                project: self.seed.project.clone(),
            }),
            _ => None,
        }
    }

    fn enter(&mut self, page: Page, cx: &mut Context<Self>) {
        self.pages.push(page);
        self.after_page(cx);
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.pages.pop();
        self.after_page(cx);
    }

    fn after_page(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.marked.clear();
        self.tab = Tab::All;
        self.scope = None;
        self.taking = true;
        self.input.update(cx, |i, cx| i.set_text("", cx));
        self.taking = false;
        self.refilter(cx);
        self.selected = self.default_selection();
        cx.notify();
    }

    fn in_page(&self, page: &Page, item: &Item) -> bool {
        match page {
            Page::Project { index, .. } => matches!(
                            item.target,
                            Target::Env(p, _)
            | Target::Session(p, _, _) if p == *index
                        ),
            Page::Person { login } => matches!(
                &item.preview,
                Preview::Pull { author, .. } if author.eq_ignore_ascii_case(login)
            ),
            Page::Branches { .. } => item.kind == Kind::Branch,
        }
    }

    // ---- pins and marks ------------------------------------------------------------------

    fn toggle_pin(&mut self, item: &Item, cx: &mut Context<Self>) {
        if item.kind == Kind::Card || item.key.is_empty() {
            return;
        }
        let pinned = self.pins.toggle(pins::Pin {
            kind: item.key.split(':').next().unwrap_or("").to_string(),
            id: item
                .key
                .split_once(':')
                .map(|(_, id)| id.to_string())
                .unwrap_or_default(),
            label: item.title.to_string(),
        });
        self.pins.save();
        self.show_note(
            if pinned {
                // The pins' chords are Ctrl+Alt+1...9, not Ctrl+1...9, which pick tabs.
                let keys = format!("Ctrl+Alt+{}", self.pins.items.len());
                t!(
                    "palette-note-pinned",
                    title = item.title.to_string(),
                    keys = crate::platform::shortcut_label(&keys)
                )
            } else if self.pins.items.len() >= pins::MAX && !self.pins.has(&item.key) {
                t!("palette-note-pins-full")
            } else {
                t!("palette-note-unpinned", title = item.title.to_string())
            },
            true,
            cx,
        );
        cx.emit(PaletteEvent::PinsChanged);
        self.refilter(cx);
    }

    /// The row a pin opens, if it is still around.
    fn pinned_item(&self, n: usize) -> Option<Item> {
        let pin = self.pins.items.get(n)?;
        self.seed
            .items
            .iter()
            .find(|i| i.key == pin.key())
            .cloned()
            .or_else(|| {
                // Files, links and commands pin by what they open; they are
                // not in the seed.
                if pin.kind == "file" {
                    return Some(file_item(Path::new(&pin.id), pin.label.clone(), None));
                }
                let target = pin.target()?;
                Some(Item::new(
                    pin.key(),
                    Kind::Command,
                    pin.label.clone(),
                    target,
                ))
            })
    }

    pub fn open_pinned(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(item) = self.pinned_item(n) {
            self.record(&item.key, cx);
            cx.emit(PaletteEvent::Run {
                target: item.target,
                keep: false,
            });
        }
    }

    fn nudge_pin(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(key) = self.selected_key() else {
            return;
        };
        if self.pins.nudge(&key, delta) {
            self.pins.save();
            cx.emit(PaletteEvent::PinsChanged);
            cx.notify();
        }
    }

    fn mark(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.nav && self.marked.is_empty() {
            return false;
        }
        let Some(e) = self.selected_entry() else {
            return false;
        };
        if e.card.is_some() {
            return false;
        }
        let key = e.item.key.clone();
        if !self.marked.remove(&key) {
            self.marked.insert(key);
        }
        cx.notify();
        true
    }

    fn mark_all(&mut self, cx: &mut Context<Self>) -> bool {
        if self.marked.is_empty() {
            return false;
        }
        for e in &self.entries {
            if e.card.is_none() {
                self.marked.insert(e.item.key.clone());
            }
        }
        cx.notify();
        true
    }

    pub fn bulk(&mut self, op: Bulk, cx: &mut Context<Self>) {
        let picked: Vec<Item> = self
            .entries
            .iter()
            .filter(|e| self.marked.contains(&e.item.key))
            .map(|e| e.item.clone())
            .collect();
        match op {
            Bulk::Pin => {
                for item in &picked {
                    if !self.pins.has(&item.key) {
                        self.toggle_pin(item, cx);
                    }
                }
                self.marked.clear();
            }
            Bulk::Copy => {
                let text = picked
                    .iter()
                    .map(|i| match &i.target {
                        Target::Pull(r) => format!("{} {}", r.url(), i.title),
                        Target::File { path, .. } => path.display().to_string(),
                        _ => i.title.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    ClipboardItem::new_string(text),
                );
                self.show_note(
                    t!("palette-note-copied-count", count = picked.len()),
                    true,
                    cx,
                );
                self.marked.clear();
            }
            Bulk::Open | Bulk::Summarize => {
                for i in &picked {
                    self.record(&i.key, cx);
                }
                cx.emit(PaletteEvent::Bulk {
                    op,
                    targets: picked.into_iter().map(|i| i.target).collect(),
                });
            }
        }
        cx.notify();
    }

    fn marked_kinds(&self) -> HashSet<Kind> {
        self.entries
            .iter()
            .filter(|e| self.marked.contains(&e.item.key))
            .map(|e| e.item.kind)
            .collect()
    }

    // ---- asking --------------------------------------------------------------------------

    fn model_chip(&self) -> Option<(String, String)> {
        self.chips.iter().find_map(|c| match c {
            Chip::Model { id, label } => Some((id.clone(), label.clone())),
            _ => None,
        })
    }

    fn branch_chip(&self) -> Option<String> {
        self.chips.iter().find_map(|c| match c {
            Chip::Branch(b) => Some(b.clone()),
            _ => None,
        })
    }

    /// The failed run on the branch the question is about, as context.
    fn failure(&self) -> Option<&Failure> {
        let branch = self
            .branch_chip()
            .unwrap_or_else(|| self.seed.branch.clone());
        self.seed.failures.iter().find(|f| f.branch == branch)
    }

    fn ask_target(&self, cx: &App) -> Target {
        let q = self.query(cx);
        let mut prompt = q.clone();
        if let Some(f) = self.failure()
            && self.branch_chip().is_some()
        {
            prompt = format!(
                // l10n: a prompt to the agent
                "{q}\n\nContext: {}.\n```\n{}\n```",
                f.what,
                f.log.join("\n")
            );
        }
        Target::Ask {
            prompt,
            model: self.model_chip().map(|(id, _)| id),
            branch: self.branch_chip(),
        }
    }

    fn ask_agent(&mut self, cx: &mut Context<Self>) {
        if self.query(cx).is_empty() {
            return;
        }
        let target = self.ask_target(cx);
        cx.emit(PaletteEvent::Run {
            target,
            keep: false,
        });
    }

    /// Typing on stops a request made for the old text; nothing new starts
    /// until Enter on an offer, since a request sends the text, memory and
    /// CI logs to Anthropic.
    fn drop_stale_requests(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        // A task for the cloud agent is no question for the quick answer,
        // nor a rule for the small model: it goes nowhere until Enter.
        if cloud::card_task(&q, self.seed.pilot.as_ref()).is_some() {
            self.answer = None;
            self.answer_task = None;
            self.reading_rule = None;
            self.rule_task = None;
            return;
        }
        if self.answer.as_ref().is_some_and(|a| a.question != q) {
            // Dropping the task drops its job, which stops the process.
            self.answer = None;
            self.answer_task = None;
        }
        if self.reading_rule.as_ref().is_some_and(|s| *s != q) {
            self.reading_rule = None;
            self.rule_task = None;
        }
    }

    /// Whether an offer to ask the model fits here: not inside a scope or page.
    fn offers(&self) -> bool {
        self.scope.is_none() && self.pages.is_empty()
    }

    /// Enter on "read as an automation": the small model reads the sentence
    /// the parser did not get, and the answer is checked before it shows.
    fn start_rule(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        if q.is_empty() || self.reading_rule.as_deref() == Some(q.as_str()) {
            return;
        }
        let repo = self.repo_for(sentence::pr_number(&q));
        let sentence = q.clone();
        let sessions = self.seed.sessions.clone();
        let titles: Vec<String> = sessions.iter().map(|(_, t)| t.clone()).collect();
        self.reading_rule = Some(q);
        self.rule_task = Some(cx.spawn(async move |this, cx| {
            // Held here: when typing or closing drops this task, the process stops.
            let (rx, _job) = answer::start_rule(sentence.clone(), titles);
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    rx.recv().unwrap_or_else(|_| Err("stopped".into()))
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.reading_rule.as_deref() != Some(sentence.as_str()) {
                    return;
                }
                this.reading_rule = None;
                match result.and_then(|v| sentence::from_json(&v, repo.as_deref(), &sessions)) {
                    Ok(d) => {
                        this.model_rule = Some((sentence, d));
                        this.refilter(cx);
                        this.selected = this.default_selection();
                    }
                    Err(e) => {
                        this.refilter_keep(cx);
                        this.note = Some((
                            t!("palette-note-not-a-rule", error = e.to_string()).to_string(),
                            false,
                        ));
                    }
                }
                cx.notify();
            });
        }));
        self.refilter_keep(cx);
        cx.notify();
    }

    fn start_answer(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        if q.is_empty() {
            return;
        }
        let memories = sources::memory_hits_in(&self.memory, &self.memory_docs, &q, 3);
        let ctx = answer::Context {
            question: q.clone(),
            project: self.seed.project.clone(),
            branch: self
                .branch_chip()
                .unwrap_or_else(|| self.seed.branch.clone()),
            memories: memories
                .iter()
                .map(|m| (m.id(), m.memory.title.clone(), m.memory.body.clone()))
                .collect(),
            failures: self
                .seed
                .failures
                .iter()
                .filter(|f| q.contains(f.branch.as_str()) || f.branch == self.seed.branch)
                .take(2)
                .map(|f| (f.branch.clone(), f.what.clone(), f.log.clone()))
                .collect(),
            file: None,
        };
        let (a, rx, job) = answer::start(ctx);
        self.answer = Some(a);
        self.answer_task = Some(cx.spawn(async move |this, cx| {
            // Dropped with the task: a new question or a closed palette stops the process.
            let _job = job;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let mut done = false;
                let alive = this
                    .update(cx, |this, cx| {
                        let Some(a) = this.answer.as_mut() else {
                            done = true;
                            return;
                        };
                        let mut changed = false;
                        while let Ok(ev) = rx.try_recv() {
                            changed = true;
                            done |= a.take(ev);
                        }
                        if changed {
                            this.refilter_keep(cx);
                            if !this.nav {
                                this.selected = this.default_selection();
                            }
                            cx.notify();
                        }
                    })
                    .is_ok();
                if done || !alive {
                    break;
                }
            }
        }));
        self.refilter(cx);
        cx.notify();
    }

    fn copy_answer(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(a) = &self.answer else { return false };
        if a.text.is_empty() {
            return false;
        }
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(a.text.clone()),
        );
        self.show_note(t!("palette-note-answer-copied"), true, cx);
        true
    }

    // ---- filtering -----------------------------------------------------------------------

    fn refilter_keep(&mut self, cx: &mut Context<Self>) {
        let key = self.selected_key();
        let was = self.selected;
        self.refilter(cx);
        self.selected = key
            .and_then(|k| self.entry_index(&k))
            .unwrap_or(was.min(self.entries.len().saturating_sub(1)));
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let placeholder = match (self.pages.last(), self.scope) {
            (Some(p), _) => p.placeholder(),
            (None, Some(s)) => s.placeholder().to_string(),
            (None, None) if !self.chips.is_empty() => t!("palette-placeholder-ask").to_string(),
            (None, None) => t!("palette-placeholder").to_string(),
        };
        self.input
            .update(cx, |i, cx| i.set_placeholder(placeholder, cx));
        let q = self.query(cx);
        if (self.scope == Some(Scope::Files) || (!q.is_empty() && q.len() >= 3))
            && self.files.is_some()
        {
            self.index_symbols(cx);
        }
        let now = crate::memory::now();
        let hour = self.seed.hour;
        let mut cands: Vec<Item> = self.seed.items.clone();
        let wants_files =
            !q.is_empty() || self.scope == Some(Scope::Files) || self.tab == Tab::Files;
        if wants_files && let Some(root) = &self.seed.root {
            cands.extend(self.file_items(root, &q));
        }
        cands.extend(self.memory_items(&q));
        cands.extend(self.todo_items());
        // The memory a card already shows is not listed again under it.
        // Built once: each card may search memory, and that is the slow part of a keystroke.
        let cards = self.cards(&q, cx);
        if let Some(Card::Remember(m)) = cards.iter().find(|c| matches!(c, Card::Remember(_))) {
            let key = format!("memory:{}", m.id());
            cands.retain(|i| i.key != key);
        }
        // `#arakun 86` / `#app`: a first word that names a repository or a
        // project narrows the pull requests to it; the rest is the search.
        let mut q = q;
        let mut narrowed: Option<String> = None;
        if self.scope == Some(Scope::Pulls)
            && self.pages.is_empty()
            && let Some((word, rest)) = narrow_word(&q, &cands, &self.seed.repos)
        {
            cands.retain(|i| i.kind != Kind::Pull || i.tags.contains(&word));
            narrowed = Some(word);
            q = rest;
        }
        // `#86` names one pull request; look for it when it isn't listed, and
        // only in the repositories the narrowing names.
        if self.scope == Some(Scope::Pulls)
            && let Ok(n) = q.trim().trim_start_matches('#').parse::<u64>()
            && !cands
                .iter()
                .any(|i| i.kind == Kind::Pull && i.meta.as_ref() == format!("#{n}"))
        {
            let repos: Vec<String> = lookup_repos(&cands, &self.seed.repos, narrowed.as_deref())
                .into_iter()
                .filter(|r| self.asked_pulls.insert((r.clone(), n)))
                .collect();
            if !repos.is_empty() {
                cx.emit(PaletteEvent::FindPull { number: n, repos });
            }
        }
        // Filter by page, scope and the person's tab.
        cands.retain(|i| {
            if let Some(p) = self.pages.last() {
                return self.in_page(p, i);
            }
            match self.scope {
                Some(Scope::Commands) => i.kind == Kind::Command,
                Some(Scope::Files) => matches!(i.kind, Kind::File | Kind::Symbol),
                Some(Scope::Settings) => i.kind == Kind::Setting,
                Some(Scope::People) => {
                    i.kind == Kind::Person || (i.kind == Kind::Pull && !q.is_empty())
                }
                Some(Scope::Pulls) => i.kind == Kind::Pull,
                None => true,
            }
        });
        let mut scored: Vec<(i32, Item, Vec<Range<usize>>)> = Vec::new();
        let mut missed: Vec<Item> = Vec::new();
        for item in cands {
            let f = self.frecency.score(&item.key, now, hour);
            if q.is_empty() {
                scored.push((item.boost + (f * 3.) as i32, item, Vec::new()));
                continue;
            }
            let detail = format!("{} {}", item.sub, item.extra);
            let Some(hit) =
                file_name_hit(&item, &q).or_else(|| rank::score_row(&item.title, &detail, &q))
            else {
                missed.push(item);
                continue;
            };
            // The whole title typed out is what the person means.
            let exact = if item.title.eq_ignore_ascii_case(&q) {
                60
            } else {
                0
            };
            scored.push((
                hit.score + exact + item.boost + (f * 3.) as i32,
                item,
                hit.ranges,
            ));
        }
        // Nothing as typed: what it is with one slip in a word.
        if scored.is_empty() {
            scored.extend(missed.into_iter().filter_map(|item| {
                let detail = format!("{} {}", item.sub, item.extra);
                let hit = rank::score_slips(&item.title, &detail, &q)?;
                Some((hit.score + item.boost, item, hit.ranges))
            }));
        }
        // Tabs: counts per tab over the matches.
        let mut counts: HashMap<Tab, usize> = HashMap::new();
        for (_, item, _) in &scored {
            *counts.entry(item.tab()).or_default() += 1;
        }
        let base = [
            Tab::Sessions,
            Tab::GitHub,
            Tab::Files,
            Tab::Commands,
            Tab::Memory,
        ];
        let mut tabs: Vec<(Tab, usize)> = vec![(Tab::All, scored.len())];
        if q.is_empty() && self.scope.is_none() && self.pages.is_empty() {
            for t in base {
                tabs.push((t, counts.get(&t).copied().unwrap_or(0)));
            }
            if counts.get(&Tab::Files).copied().unwrap_or(0) == 0 {
                // Files count only once something is typed: say nothing.
                if let Some(t) = tabs.iter_mut().find(|(t, _)| *t == Tab::Files) {
                    t.1 = 0;
                }
            }
        } else {
            let order = [
                Tab::Sessions,
                Tab::GitHub,
                Tab::People,
                Tab::Files,
                Tab::Commands,
                Tab::Settings,
                Tab::Views,
                Tab::Memory,
            ];
            for t in order {
                if let Some(n) = counts.get(&t).copied().filter(|n| *n > 0) {
                    tabs.push((t, n));
                }
            }
        }
        if !tabs.iter().any(|(t, _)| *t == self.tab) {
            self.tab = Tab::All;
        }
        self.tabs = tabs;
        let tab = self.tab;
        scored.retain(|(_, i, _)| tab == Tab::All || i.tab() == tab);
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));

        let empty_home =
            q.is_empty() && self.scope.is_none() && self.pages.is_empty() && tab == Tab::All;
        // A sentence is for an agent, unless it is what a row is called. For
        // anything else asking comes after what was found.
        let asks_first = query::is_sentence(&q)
            && !scored
                .iter()
                .any(|(_, i, _)| rank::contains_words(&i.title, &q));
        let mut cards = cards;
        let moving = matches!(cards.first(), Some(Card::Move(_)));
        let ask_last = (!asks_first || moving)
            .then(|| cards.iter().position(|c| *c == Card::Ask))
            .flatten()
            .map(|i| cards.remove(i));

        let mut entries: Vec<Entry> = Vec::new();
        let mut rows: Vec<Row> = Vec::new();
        if empty_home {
            // What waits on the person: the pile, then the rest of it as rows.
            let (waiting, rest): (Vec<_>, Vec<_>) = scored
                .into_iter()
                // l10n: a tag the shell sets, not shown
                .partition(|(_, i, _)| i.section == "Needs you");
            scored = self.home_rest(rest);
            let pile = self.seed.now.asks.len();
            let waiting: Vec<Scored> = waiting
                .into_iter()
                .filter(|(_, i, _)| !self.seed.now.asks.iter().any(|a| i.target == a.open))
                .collect();
            if pile > 0 || !waiting.is_empty() {
                rows.push(Row::Section {
                    label: t!("palette-section-needs-you"),
                    count: match pile {
                        0 => Some(waiting.len().to_string()),
                        1 => None,
                        _ => Some(
                            t!("palette-need-of", at = self.ask_at + 1, count = pile).to_string(),
                        ),
                    },
                });
            }
            if pile > 0 {
                push(
                    &mut rows,
                    &mut entries,
                    card_item(&Card::Need),
                    Some(Card::Need),
                );
            }
            for (_, item, _) in waiting.into_iter().take(if pile > 0 { 2 } else { 5 }) {
                push(&mut rows, &mut entries, item, None);
            }
        }
        for card in cards {
            push(&mut rows, &mut entries, card_item(&card), Some(card));
        }
        // Under an answer: what to do with it. Under a rule: doing it now instead.
        let lead_card = entries.first().and_then(|e| e.card.clone());
        if matches!(lead_card, Some(Card::Answer | Card::Rule(_))) {
            let (label, next) = match &lead_card {
                Some(Card::Rule(d)) => (t!("palette-section-or-now"), self.rule_now(d, &q)),
                _ => (t!("palette-section-next"), self.answer_next(&q)),
            };
            if !next.is_empty() {
                rows.push(Row::Section { label, count: None });
                for item in next {
                    rows.push(Row::Entry(entries.len()));
                    entries.push(Entry {
                        item,
                        ranges: Vec::new(),
                        card: None,
                    });
                }
            }
            self.entries = entries;
            self.rows = rows;
            if self.selected >= self.entries.len() {
                self.selected = 0;
            }
            return;
        }

        // A copied error: the file it points at and what Arakun remembers of it.
        if empty_home && let Some(clip::Clip::Error(e)) = &self.clip {
            let mut related = Vec::new();
            if let Some((path, line)) = &e.location
                && let Some(abs) = self.known_file(path)
            {
                let mut item = file_item(&abs, path.clone(), Some(*line));
                item.sub = t!("palette-related-line", line = *line);
                item.key = format!("related:{}", abs.display());
                related.push(item);
            }
            for m in self.memory_items(&e.headline).into_iter().take(2) {
                let mut m = m;
                m.title = t!("palette-related-memory", title = m.title.to_string());
                related.push(m);
            }
            if !related.is_empty() {
                rows.push(Row::Section {
                    label: t!("palette-section-related"),
                    count: Some(related.len().to_string()),
                });
                for item in related {
                    push(&mut rows, &mut entries, item, None);
                }
            }
        }
        if empty_home {
            self.push_strips(&mut rows, &mut entries);
            if !self.pins.items.is_empty() {
                rows.push(Row::Pins);
            }
        }
        let groups = if empty_home {
            home_groups(scored, &self.frecency, now, hour)
        } else {
            let limit = if tab == Tab::All && self.scope.is_none() && self.pages.is_empty() {
                5
            } else {
                60
            };
            kind_groups(scored, limit, self.pages.last())
        };
        // When an answer or rule leads, the rest reads as "what to do next".
        for (label, total, group) in groups {
            if group.is_empty() {
                continue;
            }
            rows.push(Row::Section {
                label: label.into(),
                count: total.map(|n| n.to_string()),
            });
            for (_, item, ranges) in group {
                rows.push(Row::Entry(entries.len()));
                entries.push(Entry {
                    item,
                    ranges,
                    card: None,
                });
            }
        }
        if let Some(card) = ask_last {
            push(&mut rows, &mut entries, card_item(&card), Some(card));
        }
        if empty_home {
            rows.push(Row::Tips);
        }
        self.entries = entries;
        self.count_lines(cx);
        self.rows = rows;
        if self.selected >= self.entries.len() {
            self.selected = 0;
        }
        // Skip a leading clipboard card when there is a better first row? No: the
        // card is the point of copying a link. Keep the first entry selected.
    }

    /// The rows of the home that are not on it already: the session on screen
    /// and the profiles have a strip.
    fn home_rest(&self, rows: Vec<Scored>) -> Vec<Scored> {
        let here = self.seed.now.here.as_ref().map(|h| h.key.as_str());
        rows.into_iter()
            .filter(|(_, i, _)| i.kind != Kind::Profile && Some(i.key.as_str()) != here)
            .collect()
    }

    /// The strips of the home: what to do with the session on screen, and
    /// the profiles.
    fn push_strips(&self, rows: &mut Vec<Row>, entries: &mut Vec<Entry>) {
        let mut strip = |label: SharedString, strip: Strip, items: Vec<Item>| {
            let start = entries.len();
            entries.extend(items.into_iter().map(|item| Entry {
                item,
                ranges: Vec::new(),
                card: None,
            }));
            rows.push(Row::Section { label, count: None });
            rows.push(Row::Strip(strip, start..entries.len()));
        };
        if let Some(here) = &self.seed.now.here {
            let act = |key: &str, title: SharedString, icon: &'static str, target: Target| {
                Item::new(format!("here:{key}"), Kind::Command, title, target)
                    .icon(icon, Tint::Neutral)
            };
            let mut items = vec![
                act(
                    "changes",
                    t!("palette-here-changes"),
                    "git-compare",
                    Target::Changes,
                ),
                act(
                    "terminal",
                    t!("palette-here-terminal"),
                    "computer-terminal01",
                    Target::NewTerminal,
                ),
            ];
            if here.working {
                items.push(act("stop", t!("palette-here-stop"), "square", Target::Stop));
            }
            strip(t!("palette-section-here"), Strip::Here, items);
        }
        if let Some(groups) = &self.seed.now.groups {
            let mut items = vec![Item::new(
                "here:all-projects",
                Kind::Profile,
                t!("profiles-all"),
                Target::Profile(None),
            )];
            items.extend(groups.tiles.iter().map(|t| {
                Item::new(
                    format!("profile:{}", t.id),
                    Kind::Profile,
                    t.name.clone(),
                    Target::Profile(Some(t.id.clone())),
                )
            }));
            strip(t!("palette-section-profiles"), Strip::Profiles, items);
        }
    }

    /// Line counts for the files on screen: known ones go on the rows now,
    /// the rest are read in the background and added when they arrive.
    fn count_lines(&mut self, cx: &mut Context<Self>) {
        let mut missing = Vec::new();
        for e in self
            .entries
            .iter()
            .filter(|e| e.item.kind == Kind::File)
            .take(12)
        {
            if let Target::File { path, .. } = &e.item.target {
                let key = path.display().to_string();
                if !self.line_counts.contains_key(&key) && self.counting.insert(key.clone()) {
                    missing.push((key, path.clone()));
                }
            }
        }
        self.label_lines();
        if missing.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let counts: Vec<(String, usize)> = cx
                .background_spawn(crate::guard::task(async move {
                    missing
                        .into_iter()
                        .map(|(key, path)| {
                            let n = sources::snippet(&path, None, 0).map_or(0, |(_, n)| n);
                            (key, n)
                        })
                        .collect()
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                for (key, n) in counts {
                    this.counting.remove(&key);
                    this.line_counts.insert(key, n);
                }
                this.label_lines();
                cx.notify();
            });
        })
        .detach();
    }

    fn label_lines(&mut self) {
        for e in self
            .entries
            .iter_mut()
            .filter(|e| e.item.kind == Kind::File && e.item.meta.is_empty())
        {
            if let Target::File { path, .. } = &e.item.target
                && let Some(n) = self.line_counts.get(&path.display().to_string())
                && *n > 0
            {
                e.item.meta = lines_label(*n);
            }
        }
    }

    /// A path from an error or an answer, if the project's file list has it.
    /// The list is already in memory, so this asks the disk nothing.
    fn known_file(&self, path: &str) -> Option<PathBuf> {
        known_file(self.seed.root.as_deref()?, self.files.as_deref()?, path)
    }

    /// The cards for this query, in order.
    fn cards(&self, q: &str, cx: &App) -> Vec<Card> {
        let mut out = Vec::new();
        if let Some((item, title, head)) = &self.confirm {
            out.push(Card::Confirm(item.clone(), title.clone(), head.clone()));
            return out;
        }
        if !self.pages.is_empty() {
            return out;
        }
        if let Some(task) = cloud::card_task(q, self.seed.pilot.as_ref()) {
            out.push(Card::Cloud(task.to_string()));
            return out;
        }
        let home =
            q.is_empty() && self.scope.is_none() && self.chips.is_empty() && self.tab == Tab::All;
        if home && let Some(c) = &self.clip {
            out.push(Card::Clip(c.clone()));
        }
        if q.is_empty()
            || matches!(
                self.scope,
                Some(Scope::Commands | Scope::Settings | Scope::People | Scope::Pulls)
            )
        {
            return out;
        }
        if let Some(text) = todos::parse(q).or_else(|| sentence::timeless_reminder(q)) {
            out.push(Card::Todo(text));
            return out;
        }
        let repo = self.repo_for(sentence::pr_number(q));
        if let Some(d) = sentence::parse(q, repo.as_deref(), &self.seed.sessions).or_else(|| {
            self.model_rule
                .as_ref()
                .filter(|(s, _)| s == q)
                .map(|(_, d)| d.clone())
        }) {
            out.push(Card::Rule(d));
            return out;
        }
        if self.answer.as_ref().is_some_and(|a| a.question == q) {
            out.push(Card::Answer);
            return out;
        }
        if self.offers()
            && let Some(groups) = &self.seed.now.groups
            && let Some((what, to)) = query::move_words(q)
            && let Some(plan) = groups.plan(&what, &to)
        {
            out.push(Card::Move(Box::new(plan)));
            out.push(Card::Ask);
            return out;
        }
        // Offers only: the model hears nothing until Enter on one of these.
        if self.offers()
            && (self.reading_rule.as_deref() == Some(q) || sentence::sounds_like_rule(q))
        {
            out.push(Card::OfferRule);
        }
        if self.scope.is_none() && (self.tab == Tab::All || self.tab == Tab::Sessions) {
            out.push(Card::Ask);
        }
        if self.offers() && query::is_question(q) {
            out.push(Card::OfferAnswer);
        }
        if q.chars().count() >= 3
            && self.tab != Tab::Memory
            && let Some(m) = sources::memory_hits_in(&self.memory, &self.memory_docs, q, 1)
                .into_iter()
                .find(|m| m.score >= 2.5)
        {
            out.push(Card::Remember(m));
        }
        let _ = cx;
        out
    }

    /// The rows under an automation draft: the pull request it watches, and
    /// handing the sentence to an agent instead.
    fn rule_now(&self, d: &sentence::Draft, q: &str) -> Vec<Item> {
        let mut out = Vec::new();
        if let automation::Trigger::PrChecksPass { repo, number } | automation::Trigger::PrMerged { repo, number } = &d.trigger
            && let Some(mut pull) = self
                .seed
                .items
                .iter()
                .find(|i| matches!(&i.target, Target::Pull(r) if r.number == *number && r.repo.eq_ignore_ascii_case(repo)))
                .cloned()
        {
            pull.title = t!(
                "palette-next-open-pull",
                number = *number,
                title = pull.title.to_string()
            );
            pull.pill = None;
            out.push(pull);
        }
        out.push(
            Item::new(
                "next:ask",
                Kind::Command,
                t!("palette-next-ask-instead"),
                Target::Ask {
                    prompt: q.to_string(),
                    model: self.model_chip().map(|(id, _)| id),
                    branch: self.branch_chip(),
                },
            )
            .icon("sparkles", Tint::Amber),
        );
        out
    }

    /// The rows under a quick answer: fix it in a session, open the file it
    /// names, re-run the run it read.
    fn answer_next(&self, q: &str) -> Vec<Item> {
        let mut out = Vec::new();
        let Some(a) = &self.answer else { return out };
        let branch = self
            .branch_chip()
            .unwrap_or_else(|| self.seed.branch.clone());
        let failure = a
            .failure
            .as_ref()
            .and_then(|w| self.seed.failures.iter().find(|f| f.what == *w));
        let prompt = match failure {
            Some(f) => format!(
                // l10n: a prompt to the agent
                "{q}\n\nThe last failed run: {}.\n```\n{}\n```\n\nA quick answer said: {}",
                f.what,
                f.log.join("\n"),
                a.text
            ),
            // l10n: a prompt to the agent
            None => format!("{q}\n\nA quick answer said: {}", a.text),
        };
        out.push(
            Item::new(
                "next:fix",
                Kind::Command,
                if failure.is_some() {
                    t!("palette-next-fix")
                } else {
                    t!("palette-next-deeper")
                },
                Target::Ask {
                    prompt,
                    model: self.model_chip().map(|(id, _)| id),
                    branch: self.branch_chip(),
                },
            )
            .icon("sparkles", Tint::Amber)
            .sub(format!("{} · {branch}", self.seed.agent)),
        );
        if let Some((path, line)) = clip::location(&a.text.replace('`', " "))
            && let Some(abs) = self.known_file(&path)
        {
            let title = t!("palette-next-open-file", path = path.clone(), line = line);
            let mut item = file_item(&abs, title.to_string(), Some(line));
            item.key = format!("next:file:{}", abs.display());
            out.push(item);
        }
        if let Some(f) = failure
            && !self.seed.read_only
        {
            out.push(
                Item::new(
                    "next:rerun",
                    Kind::Command,
                    t!(
                        "palette-next-rerun",
                        // `what` is English: "CI failed".
                        run = f
                            .what
                            .split(" failed")
                            .next()
                            .unwrap_or_default()
                            .to_string()
                    ),
                    Target::Rerun {
                        root: f.root.clone(),
                        id: f.id,
                    },
                )
                .icon("play", Tint::Green),
            );
        }
        out
    }

    /// The repository `#n` means: the project's, or the upstream of a fork
    /// when the queue knows #n there.
    fn repo_for(&self, number: Option<u64>) -> Option<String> {
        let own = self.seed.repo.clone();
        let Some(n) = number else { return own };
        let name = own
            .as_deref()
            .and_then(|r| r.split('/').nth(1))
            .unwrap_or("");
        let pulls: Vec<&crate::github::pr::ItemRef> = self
            .seed
            .items
            .iter()
            .filter_map(|i| match &i.target {
                Target::Pull(r) if r.number == n => Some(r),
                _ => None,
            })
            .collect();
        if own
            .as_deref()
            .is_some_and(|o| pulls.iter().any(|r| r.repo.eq_ignore_ascii_case(o)))
        {
            return own;
        }
        pulls
            .iter()
            .find(|r| {
                r.repo
                    .split('/')
                    .nth(1)
                    .is_some_and(|x| x.eq_ignore_ascii_case(name))
            })
            .map(|r| r.repo.clone())
            .or(own)
    }

    fn file_items(&self, root: &Path, q: &str) -> Vec<Item> {
        let mut out = Vec::new();
        let Some(files) = &self.files else { return out };
        // Path words: "island card" matches src/island_host/cards.rs.
        if q.is_empty() {
            for f in files
                .iter()
                .filter(|f| {
                    self.frecency.score(
                        &format!("file:{}", root.join(f).display()),
                        crate::memory::now(),
                        self.seed.hour,
                    ) > 0.
                })
                .take(20)
            {
                out.push(file_item(&root.join(f), f.clone(), None));
            }
            return out;
        }
        let mut hits: Vec<(i32, &String)> = files
            .iter()
            .filter_map(|f| {
                let name = f.rsplit('/').next().unwrap_or(f);
                let on_name = rank::fuzzy(name, q).map(|h| h.score + 20);
                // A path matches only as typed: scattered letters across folders mean nothing.
                on_name
                    .or_else(|| {
                        rank::contains_words(f, q)
                            .then(|| rank::score_row(f, "", q).map_or(0, |h| h.score))
                    })
                    .map(|s| (s, f))
            })
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
        for (_, f) in hits.into_iter().take(40) {
            out.push(file_item(&root.join(f), f.clone(), None));
        }
        if let Some(symbols) = &self.symbols
            && q.chars().count() >= 2
            && (self.scope == Some(Scope::Files) || self.tab == Tab::Files)
        {
            let mut syms: Vec<(i32, &sources::Symbol)> = symbols
                .iter()
                .filter_map(|s| {
                    rank::fuzzy(&s.label(), q)
                        .filter(|h| h.ranges.len() <= 2)
                        .map(|h| (h.score, s))
                })
                .collect();
            syms.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (_, s) in syms.into_iter().take(20) {
                let path = root.join(&s.file);
                let file = s.file.rsplit('/').next().unwrap_or(&s.file).to_string();
                let mut item = Item::new(
                    format!("symbol:{}:{}", path.display(), s.line),
                    Kind::Symbol,
                    s.label(),
                    Target::File {
                        path: path.clone(),
                        line: Some(s.line),
                    },
                )
                .sub(file)
                .meta(format!("L{}", s.line))
                .icon("file-code", Tint::Violet)
                .extra(s.file.clone())
                .preview(Preview::File {
                    path,
                    rel: s.file.clone(),
                    line: Some(s.line),
                });
                item.section = "Symbols";
                item.boost = -10;
                out.push(item);
            }
        }
        out
    }

    /// The open to-dos, and the ones ticked off today, dimmed.
    fn todo_items(&self) -> Vec<Item> {
        let now = crate::memory::now();
        self.todos
            .shown(now)
            .into_iter()
            .map(|t| {
                let done = t.done.is_some();
                let mut item = Item::new(
                    format!("todo:{}", t.id),
                    Kind::Todo,
                    t.text.clone(),
                    Target::Todo(t.id),
                )
                .icon(
                    if done { "checkmark-circle01" } else { "circle" },
                    if done { Tint::Green } else { Tint::Neutral },
                )
                .section("To-do")
                .meta(crate::memory::ago(t.done.unwrap_or(t.created), now))
                .extra(format!(
                    // l10n: English words a search matches, with the translated ones
                    "todo to-do todos to-dos {}",
                    t!("palette-search-todo-words")
                ))
                .boost(if done { -20 } else { 30 });
                item.dim = done;
                item
            })
            .collect()
    }

    fn memory_items(&self, q: &str) -> Vec<Item> {
        let wants = self.tab == Tab::Memory || (!q.is_empty() && q.chars().count() >= 2);
        if !wants || self.memory.iter().all(|(_, s)| s.items.is_empty()) {
            return Vec::new();
        }
        let now = crate::memory::now();
        sources::memory_hits_in(
            &self.memory,
            &self.memory_docs,
            q,
            if q.is_empty() { 60 } else { 15 },
        )
        .into_iter()
        .map(|m| {
            let scope = match m.scope {
                MemScope::Project => t!("palette-memory-scope-project"),
                MemScope::Global => t!("palette-memory-scope-global"),
            };
            Item::new(
                format!("memory:{}", m.id()),
                Kind::Memory,
                m.memory.title.clone(),
                Target::Memory,
            )
            .icon("bot", Tint::Neutral)
            .pill(m.memory.kind.clone(), Tint::Neutral)
            .extra(format!("{} {}", m.memory.body, m.memory.files.join(" ")))
            // BM25 found it: the title alone may not hold the words.
            .boost(((m.score * 8.) as i32).min(40) - 20)
            .preview(Preview::Memory {
                scope: scope.to_string(),
                id: m.id(),
                kind: m.memory.kind.clone(),
                body: m.memory.body.clone(),
                files: m.memory.files.clone(),
                age: crate::memory::ago(m.memory.updated, now),
                hits: m.memory.hits,
            })
        })
        .collect()
    }

    /// A file's numbered lines for the preview, read once and off the UI
    /// thread. None while the read runs; the preview draws again when it lands.
    pub fn snippet(
        &mut self,
        path: &Path,
        line: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Option<Option<Snippet>> {
        let key = (path.to_path_buf(), line);
        if let Some(s) = self.snippets.get(&key) {
            return Some(s.clone());
        }
        if self.reading.insert(key.clone()) {
            cx.spawn(async move |this, cx| {
                let k = key.clone();
                let snip = cx
                    .background_spawn(crate::guard::task(async move {
                        let start = k.1.map(|l| l.saturating_sub(2).max(1));
                        sources::snippet(&k.0, start, 9)
                    }))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.reading.remove(&key);
                    this.snippets.insert(key, snip);
                    cx.notify();
                });
            })
            .detach();
        }
        None
    }
}

// ---- cloud tasks ------------------------------------------------------------------------

impl Palette {
    /// The cloud card's task, while it leads.
    fn cloud_card(&self) -> Option<&str> {
        match self.entries.first().and_then(|e| e.card.as_ref()) {
            Some(Card::Cloud(t)) => Some(t),
            _ => None,
        }
    }

    /// The pull request a task can go to: (number, title).
    fn cloud_pull(&self) -> Option<&(u64, String)> {
        self.seed.pilot.as_ref()?.pull.as_ref()
    }

    /// A tip under the empty palette, clicked: types the start of what it shows.
    fn type_tip(&mut self, fill: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = None;
        self.chips.clear();
        self.tab = Tab::All;
        self.pages.clear();
        self.menu = None;
        self.confirm = None;
        self.marked.clear();
        self.input
            .update(cx, |i, cx| i.set_text(fill.to_string(), cx));
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    /// "Send to the cloud agent…": the input becomes the task's line.
    pub fn start_cloud(&mut self, cx: &mut Context<Self>) {
        self.scope = None;
        self.tab = Tab::All;
        self.pages.clear();
        self.menu = None;
        self.confirm = None;
        // Marked rows would turn Enter into their bulk action.
        self.marked.clear();
        self.input.update(cx, |i, cx| i.set_text("cloud: ", cx));
        cx.notify();
    }

    /// While the user hasn't typed a branch of their own, the suggested one
    /// follows the task's text.
    fn follow_cloud_text(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        let Some(task) = cloud::card_task(&q, self.seed.pilot.as_ref()) else {
            return;
        };
        let current = self.cloud_branch.read(cx).text().to_string();
        if !current.is_empty() && current != self.cloud_auto {
            return;
        }
        let next = cloud::suggest_branch(task);
        if next != current {
            self.cloud_branch
                .update(cx, |i, cx| i.set_text(next.clone(), cx));
        }
        self.cloud_auto = next;
    }

    fn set_cloud_target(&mut self, to_pull: bool, cx: &mut Context<Self>) {
        self.cloud_to_pull = to_pull && self.cloud_pull().is_some();
        cx.notify();
    }

    fn toggle_cloud_target(&mut self, cx: &mut Context<Self>) {
        self.set_cloud_target(!self.cloud_to_pull, cx);
    }

    /// Enter on the cloud card: the request goes to the shell, or the
    /// footer says what is missing.
    fn send_cloud(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sending {
            return;
        }
        let (Some(task), Some(seed)) = (
            self.cloud_card().map(str::to_string),
            self.seed.pilot.clone(),
        ) else {
            return;
        };
        let branch = self.cloud_branch.read(cx).text().to_string();
        match cloud::request(&task, &seed, self.cloud_to_pull, &branch) {
            Ok(req) => {
                self.cloud_sending = true;
                self.cloud_sent_draft = Some((self.query(cx), branch, self.cloud_to_pull));
                self.show_note(t!("palette-note-cloud-sending"), true, cx);
                cx.emit(PaletteEvent::CloudTask(req));
            }
            Err(e) => self.show_note(e, false, cx),
        }
    }

    /// What the Worker answered the task: its id, or why it didn't take it.
    pub fn cloud_sent(
        &mut self,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sending = false;
        let sent = self.cloud_sent_draft.take();
        match result {
            Ok(id) => {
                let now = (
                    self.query(cx),
                    self.cloud_branch.read(cx).text().to_string(),
                    self.cloud_to_pull,
                );
                if sent.as_ref() == Some(&now) {
                    // Sent from the branch field, which goes with the card.
                    window.focus(&self.input.focus_handle(cx), cx);
                    self.keep_note = true;
                    self.input.update(cx, |i, cx| i.set_text("", cx));
                    self.cloud_auto.clear();
                    self.cloud_branch.update(cx, |i, cx| i.set_text("", cx));
                }
                self.show_note(cloud::sent_note(&id), true, cx);
            }
            Err(e) => self.show_note(t!("palette-note-not-sent", error = e), false, cx),
        }
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// A file matched on its name first: `sidebar` finds `src/sidebar.rs` ahead
/// of a path that only passes through a `sidebar/` folder.
fn file_name_hit(item: &Item, q: &str) -> Option<rank::Hit> {
    if item.kind != Kind::File {
        return None;
    }
    let at = item.title.rfind('/').map_or(0, |i| i + 1);
    let hit = rank::fuzzy(&item.title[at..], q)?;
    Some(rank::Hit {
        score: hit.score + 10,
        ranges: hit
            .ranges
            .into_iter()
            .map(|r| r.start + at..r.end + at)
            .collect(),
    })
}

/// `path` (relative, `./`-led or under `root`) if `files` lists it.
fn known_file(root: &Path, files: &[String], path: &str) -> Option<PathBuf> {
    let p = Path::new(path);
    let rel = p.strip_prefix(root).unwrap_or(p);
    let rel = rel.strip_prefix(".").unwrap_or(rel);
    let rel = rel.to_string_lossy().replace('\\', "/");
    files.contains(&rel).then(|| root.join(&rel))
}

/// `1,204 lines`, `1 line`.
pub fn lines_label(n: usize) -> SharedString {
    t!("palette-lines", count = n, shown = thousands(n))
}

/// `1,204`.
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn file_item(path: &Path, rel: String, line: Option<u32>) -> Item {
    Item::new(
        format!("file:{}", path.display()),
        Kind::File,
        rel.clone(),
        Target::File {
            path: path.to_path_buf(),
            line,
        },
    )
    .icon("folder01", Tint::Blue)
    .section("Files")
    .preview(Preview::File {
        path: path.to_path_buf(),
        rel,
        line,
    })
}

/// What a copied GitHub link opens. A pull request or issue opens in the
/// GitHub view only when the link is on the host `gh` talks to: `gh` reads
/// `owner/name#n` there, and with `GH_HOST` set to another host that is a
/// different item. Any other link opens in the browser.
fn clip_target(url: &str, link: &clip::GitHubLink, host: &str) -> Target {
    match link {
        clip::GitHubLink::Pull { .. } | clip::GitHubLink::Issue { .. } => {
            crate::github::pr::ItemRef::from_url_on(url, host)
                .map_or_else(|| Target::Url(url.to_string()), Target::Pull)
        }
        _ => Target::Url(url.to_string()),
    }
}

fn push(rows: &mut Vec<Row>, entries: &mut Vec<Entry>, item: Item, card: Option<Card>) {
    rows.push(Row::Entry(entries.len()));
    entries.push(Entry {
        item,
        ranges: Vec::new(),
        card,
    });
}

/// The entry `delta` lines from the one `selected` is on, wrapping. A strip
/// is one line, entered at `shown` when that is in it.
fn next_line(rows: &[Row], selected: usize, delta: isize, shown: Option<usize>) -> usize {
    let lines: Vec<Range<usize>> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Entry(i) => Some(*i..*i + 1),
            Row::Strip(_, range) if !range.is_empty() => Some(range.clone()),
            _ => None,
        })
        .collect();
    if lines.is_empty() {
        return 0;
    }
    let at = lines
        .iter()
        .position(|l| l.contains(&selected))
        .unwrap_or(0);
    let next = &lines[(at as isize + delta).rem_euclid(lines.len() as isize) as usize];
    shown.filter(|i| next.contains(i)).unwrap_or(next.start)
}

fn card_item(card: &Card) -> Item {
    let key = match card {
        Card::Need => "card:need",
        Card::Move(_) => "card:move",
        Card::Clip(_) => "card:clip",
        Card::Ask => "card:ask",
        Card::Remember(_) => "card:remember",
        Card::Answer => "card:answer",
        Card::OfferAnswer => "card:offer-answer",
        Card::OfferRule => "card:offer-rule",
        Card::Rule(_) => "card:rule",
        Card::Todo(_) => "card:todo",
        Card::Confirm(..) => "card:confirm",
        Card::Cloud(_) => "card:cloud",
    };
    let target = match card {
        Card::Clip(clip::Clip::GitHub { url, link }) => {
            clip_target(url, link, &crate::github::pr::gh_host())
        }
        Card::Clip(clip::Clip::Error(e)) => Target::FixError(e.clone()),
        Card::Remember(_) => Target::Memory,
        _ => Target::Nothing,
    };
    let mut item = Item::new(key, Kind::Card, "", target);
    if let Card::Clip(clip::Clip::Error(e)) = card {
        item.preview = Preview::Error(e.clone());
    }
    item
}

type Scored = (i32, Item, Vec<Range<usize>>);

/// The groups under the home's strips: what runs, and what the person
/// reaches for at this hour.
fn home_groups(
    scored: Vec<Scored>,
    f: &rank::Frecency,
    now: u64,
    hour: usize,
) -> Vec<(Text, Option<usize>, Vec<Scored>)> {
    // The shell's section tag, in English; the headers below are shown.
    let (mut running, rest): (Vec<_>, Vec<_>) =
        scored.into_iter().partition(|s| s.1.section == "Running");
    let running_n = running.len();
    running.truncate(4);
    // Jump back in: opened before, best frecency first; else the newest sessions.
    let mut back: Vec<Scored> = rest
        .iter()
        .filter(|s| f.score(&s.1.key, now, hour) > 0.)
        .cloned()
        .collect();
    back.sort_by(|a, b| {
        f.score(&b.1.key, now, hour)
            .total_cmp(&f.score(&a.1.key, now, hour))
    });
    let suggested = back.first().is_some_and(|s| f.usual_at(&s.1.key, hour));
    let mut label = if suggested {
        Text::Key("palette-section-suggested")
    } else {
        Text::Key("palette-section-jump-back")
    };
    if back.is_empty() {
        back = rest
            .iter()
            .filter(|s| s.1.kind == Kind::Session)
            .take(4)
            .cloned()
            .collect();
    }
    if back.is_empty() {
        // Nothing opened yet: the things everyone starts with.
        label = Text::Key("palette-section-quick-actions");
        for key in [
            "command:new-session",
            "command:new-terminal",
            "view:github",
            "view:runs",
        ] {
            if let Some(s) = rest.iter().find(|s| s.1.key == key) {
                back.push(s.clone());
            }
        }
    }
    back.truncate(5);
    vec![
        (
            Text::Key("palette-section-running"),
            Some(running_n),
            running,
        ),
        (label, None, back),
    ]
}

fn kind_label(kind: Kind) -> Text {
    match kind {
        Kind::Session => Text::Key("palette-kind-sessions"),
        Kind::Pull => Text::Key("palette-kind-pulls"),
        Kind::Person => Text::Key("palette-kind-people"),
        Kind::Run => Text::Key("palette-kind-runs"),
        Kind::File => Text::Key("palette-kind-files"),
        Kind::Symbol => Text::Key("palette-kind-symbols"),
        Kind::Command => Text::Key("palette-kind-commands"),
        Kind::View => Text::Key("palette-kind-views"),
        Kind::Setting => Text::Key("palette-kind-settings"),
        Kind::Project => Text::Key("palette-kind-projects"),
        Kind::Profile => Text::Key("palette-section-profiles"),
        Kind::Branch => Text::Key("palette-kind-branches"),
        Kind::Memory => Text::Key("palette-kind-memory"),
        Kind::Rule => Text::Key("palette-kind-automations"),
        Kind::Todo => Text::Key("palette-kind-todo"),
        Kind::Card => Text::Plain(""),
    }
}

/// Results grouped by kind, the group with the best match first; each
/// group capped at `limit` but counted whole.
fn kind_groups(
    scored: Vec<Scored>,
    limit: usize,
    page: Option<&Page>,
) -> Vec<(Text, Option<usize>, Vec<Scored>)> {
    let mut groups: Vec<(Kind, i32, Vec<Scored>)> = Vec::new();
    for s in scored {
        // A person's page splits their pull requests by who it waits on.
        let kind = s.1.kind;
        match groups.iter_mut().find(|g| g.0 == kind) {
            Some(g) => g.2.push(s),
            None => groups.push((kind, s.0, vec![s])),
        }
    }
    groups.sort_by_key(|a| std::cmp::Reverse(a.1));
    groups
        .into_iter()
        .map(|(kind, _, mut items)| {
            let n = items.len();
            items.truncate(limit);
            let label = match (page, kind) {
                (Some(Page::Person { .. }), Kind::Pull) => Text::Key("palette-section-their-pulls"),
                (Some(Page::Branches { .. }), Kind::Branch) => Text::Key("palette-kind-branches"),
                _ => kind_label(kind),
            };
            (label, Some(n), items)
        })
        .collect()
}

/// Whether `word` (lower case) names this repository, its owner or its
/// project: the same words `Item::repo_tags` puts on its pull requests.
fn names_repo(word: &str, project: &str, repo: &str) -> bool {
    let repo = repo.to_ascii_lowercase();
    let (owner, name) = repo.split_once('/').unwrap_or(("", repo.as_str()));
    word == repo || word == owner || word == name || project.eq_ignore_ascii_case(word)
}

/// `#arakun 86`: the first word (lower case) when it names a listed pull
/// request's repository or a project's, and the rest of the query. A project
/// counts before its pull requests arrive, so `#arakun 86` still narrows.
fn narrow_word(q: &str, items: &[Item], repos: &[(String, String)]) -> Option<(String, String)> {
    let mut words = q.split_whitespace();
    let first = words.next()?.trim_start_matches('#').to_ascii_lowercase();
    if first.is_empty() {
        return None;
    }
    let known = items
        .iter()
        .any(|i| i.kind == Kind::Pull && i.tags.contains(&first))
        || repos.iter().any(|(p, r)| names_repo(&first, p, r));
    known.then(|| (first, words.collect::<Vec<_>>().join(" ")))
}

/// The repositories (`owner/name`, lower case) to look `#86` up in: those of
/// the listed pull requests and the projects, or only the ones `narrowed` names.
fn lookup_repos(items: &[Item], repos: &[(String, String)], narrowed: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = items
        .iter()
        .filter(|i| i.kind == Kind::Pull)
        .filter(|i| narrowed.is_none_or(|w| i.tags.iter().any(|t| t == w)))
        .filter_map(|i| i.tags.iter().find(|t| t.contains('/')).cloned())
        .collect();
    out.extend(
        repos
            .iter()
            .filter(|(p, r)| narrowed.is_none_or(|w| names_repo(w, p, r)))
            .map(|(_, r)| r.to_ascii_lowercase()),
    );
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_github_link_opens_in_the_view_only_on_the_gh_host() {
        let url = "https://github.com/o/r/pull/7";
        let link = clip::github_link(url).unwrap();
        assert!(matches!(
            clip_target(url, &link, "github.com"),
            Target::Pull(r) if r.repo == "o/r" && r.number == 7
        ));
        // `gh` talks to an Enterprise host: o/r#7 there is another item.
        assert!(matches!(
            clip_target(url, &link, "ghe.corp"),
            Target::Url(u) if u == url
        ));
        let issue = "https://github.com/o/r/issues/3";
        assert!(matches!(
            clip_target(issue, &clip::github_link(issue).unwrap(), "github.com"),
            Target::Pull(r) if r.kind == crate::github::pr::ItemKind::Issue
        ));
    }

    fn pull(repo: &str, project: Option<&str>, n: u64) -> Item {
        Item::new(
            format!("pull:{repo}#{n}"),
            Kind::Pull,
            "title",
            Target::Nothing,
        )
        .repo_tags(repo, project)
        .meta(format!("#{n}"))
    }

    #[test]
    fn a_first_word_naming_a_repository_or_project_narrows() {
        let repos = vec![
            ("app".to_string(), "ArakunAI/arakun".to_string()),
            ("site".to_string(), "ArakunAI/web".to_string()),
        ];
        let items = vec![pull("ArakunAI/web", Some("site"), 3)];
        // By name, before any of its pull requests is listed.
        assert_eq!(
            narrow_word("#arakun 86", &items, &repos),
            Some(("arakun".into(), "86".into()))
        );
        // By project name, and by `owner/name`.
        assert_eq!(
            narrow_word("app", &items, &repos),
            Some(("app".into(), String::new()))
        );
        assert_eq!(
            narrow_word("arakunai/web fix", &items, &repos),
            Some(("arakunai/web".into(), "fix".into()))
        );
        // Any other first word is the search.
        assert_eq!(narrow_word("fix palette", &items, &repos), None);
        assert_eq!(narrow_word("86", &items, &repos), None);
    }

    #[test]
    fn a_narrowed_lookup_asks_only_the_named_repository() {
        let repos = vec![
            ("app".to_string(), "ArakunAI/arakun".to_string()),
            ("site".to_string(), "ArakunAI/web".to_string()),
        ];
        let items = vec![
            pull("ArakunAI/web", Some("site"), 3),
            pull("other/lib", None, 9),
        ];
        assert_eq!(
            lookup_repos(&items, &repos, Some("app")),
            vec!["arakunai/arakun".to_string()]
        );
        assert_eq!(
            lookup_repos(&items, &repos, Some("site")),
            vec!["arakunai/web".to_string()]
        );
        assert_eq!(
            lookup_repos(&items, &repos, None),
            vec![
                "arakunai/arakun".to_string(),
                "arakunai/web".to_string(),
                "other/lib".to_string()
            ]
        );
    }

    fn item(key: &str, kind: Kind, section: &'static str) -> Item {
        Item::new(key, kind, key, Target::Nothing).section(section)
    }

    #[test]
    fn known_files_come_from_the_list_not_the_disk() {
        let root = Path::new("/nowhere/app");
        let files = vec!["src/main.rs".to_string()];
        let want = Some(root.join("src/main.rs"));
        assert_eq!(known_file(root, &files, "src/main.rs"), want);
        assert_eq!(known_file(root, &files, "./src/main.rs"), want);
        assert_eq!(known_file(root, &files, "/nowhere/app/src/main.rs"), want);
        assert_eq!(known_file(root, &files, "src/gone.rs"), None);
    }

    #[test]
    fn thousands_are_separated() {
        assert_eq!(thousands(1204), "1,204");
        assert_eq!(thousands(12), "12");
        assert_eq!(thousands(1_000_000), "1,000,000");
    }

    #[test]
    fn home_puts_what_runs_before_what_was_open() {
        let scored = vec![
            (0, item("c", Kind::Session, "Sessions"), vec![]),
            (0, item("a", Kind::Session, "Running"), vec![]),
        ];
        let g = home_groups(scored, &rank::Frecency::default(), 0, 0);
        assert_eq!(g[0].2[0].1.key, "a");
        assert_eq!(g[1].0.english(), "Jump back in");
        assert_eq!(g[1].2[0].1.key, "c");
    }

    #[test]
    fn up_and_down_take_a_strip_as_one_line() {
        let section = || Row::Section {
            label: "x".into(),
            count: None,
        };
        // A request, a strip of 3, a strip of 4 and two rows.
        let rows = [
            section(),
            Row::Entry(0),
            Row::Strip(Strip::Here, 1..4),
            Row::Strip(Strip::Profiles, 4..8),
            Row::Tips,
            Row::Entry(8),
            Row::Entry(9),
        ];
        let go = |from, by| next_line(&rows, from, by, Some(6));
        assert_eq!(go(0, 1), 1);
        assert_eq!(go(3, 1), 6, "the profile the sidebar shows");
        assert_eq!(go(5, 1), 8);
        assert_eq!(go(8, -1), 6);
        assert_eq!(go(6, -1), 1);
        // Round both ends.
        assert_eq!(go(0, -1), 9);
        assert_eq!(go(9, 1), 0);
        assert_eq!(next_line(&[Row::Tips], 0, 1, None), 0);
    }

    #[test]
    fn frecency_fills_jump_back_in_and_learns_the_hour() {
        let mut f = rank::Frecency::default();
        f.record("v", 100, 9);
        f.record("v", 100, 9);
        let scored = vec![
            (0, item("v", Kind::View, "Views"), vec![]),
            (0, item("s", Kind::Session, "Sessions"), vec![]),
        ];
        let g = home_groups(scored, &f, 100, 9);
        assert_eq!(g[1].0.english(), "Suggested now");
        assert_eq!(g[1].2.len(), 1);
        assert_eq!(g[1].2[0].1.key, "v");
    }

    #[test]
    fn groups_follow_their_best_match_and_count_all() {
        let scored = vec![
            (300, item("f1", Kind::File, ""), vec![]),
            (200, item("s1", Kind::Session, ""), vec![]),
            (100, item("f2", Kind::File, ""), vec![]),
            (90, item("f3", Kind::File, ""), vec![]),
        ];
        let g = kind_groups(scored, 2, None);
        assert_eq!(g[0].0.english(), "Files");
        assert_eq!(g[0].1, Some(3));
        assert_eq!(g[0].2.len(), 2);
        assert_eq!(g[1].0.english(), "Sessions");
    }

    #[test]
    fn a_merge_is_pinned_to_the_head_read_when_the_palette_opened() {
        use crate::github::pr::{ItemKind, ItemRef};
        let pull = |number| ItemRef {
            repo: "o/r".into(),
            number,
            kind: ItemKind::Pull,
        };
        let mut heads = HashMap::new();
        heads.insert(pull(1), "0123456789abcdef".to_string());
        heads.insert(pull(2), String::new());
        assert_eq!(
            head_to_merge(&heads, &pull(1)).as_deref(),
            Some("0123456789abcdef")
        );
        // Unread or empty: nothing to merge.
        assert_eq!(head_to_merge(&heads, &pull(2)), None);
        assert_eq!(head_to_merge(&heads, &pull(3)), None);
        assert_eq!(short_head("0123456789abcdef"), "0123456");
        assert_eq!(short_head("abc"), "abc");
    }
}
