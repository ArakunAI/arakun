//! The Automations tab: every automation in a list, and beside it how the
//! picked one went, or the editor. The shell hands it what to show
//! ([`AutomationsTab::set_rows`], [`AutomationsTab::set_around`]) and does what
//! it asks ([`AutomationsEvent`]).

mod detail;
mod editor;
mod form;
mod list;
mod menus;
mod rows;
mod scroll;
mod servers;
mod start;
mod templates;

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    canvas, div, px,
};

use crate::agent::AgentKind;
use crate::automation::{Automation, Entry, Run};
use crate::input::{InputEvent, TextInput};
use crate::model::unix_now;
use crate::t;
use crate::theme;
use crate::ui::motion::{self, Folds, Leaving, Rows};
use crate::ui::{self, ButtonKind, Type, icon, icon_button};

use editor::Editor;
use menus::Menu;
use rows::Filter;
pub use rows::Row;
use scroll::Scroller;
pub use servers::{ServerInfo, ServerState};
use start::Reading;

const LIST_W: f32 = 300.;
/// Narrower than this, the detail takes the list's place.
const NARROW: f32 = 620.;

pub enum AutomationsEvent {
    /// A new one when its id is 0. The shell answers with
    /// [`AutomationsTab::saved`] or [`AutomationsTab::refused`].
    Save(Box<Automation>),
    Delete(u64),
    SetOn(u64, bool),
    Run {
        id: u64,
        /// The pull request to run it on, when its trigger names none.
        pull: Option<u64>,
    },
    /// Stop this run.
    Stop(u64),
    OpenSession(String),
    /// Go to the terminal a command step of a run opened.
    OpenTerminal {
        run: u64,
        number: usize,
    },
    AtOnce(usize),
    SignIn,
    /// Dial this server again now.
    TryAgain(String),
}

/// What the tab shows besides the automations.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    pub projects: Vec<ProjectInfo>,
    /// The project on screen, for a new automation.
    pub here: Option<PathBuf>,
    /// Id and title of the open sessions.
    pub sessions: Vec<(String, String)>,
    /// GitHub is signed in and answers.
    pub github: bool,
    /// The automations that wait because it does not.
    pub need_github: Vec<u64>,
    /// Why the automations could not be saved, until a save works.
    pub unsaved: Option<String>,
    pub at_once: usize,
    /// For each pair of [`AutomationsTab::levels_wanted`].
    pub levels: Vec<((PathBuf, AgentKind), Level)>,
    /// Runs, and the numbers of the terminals open where their commands ran.
    pub terminals: Vec<(u64, usize)>,
    pub servers: Vec<ServerInfo>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectInfo {
    pub path: PathBuf,
    pub name: SharedString,
    /// `owner/name` on GitHub.
    pub repo: Option<String>,
    /// Its check command.
    pub check: Option<String>,
    /// The main checkout first.
    pub envs: Vec<EnvInfo>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnvInfo {
    pub path: PathBuf,
    pub name: SharedString,
    pub main: bool,
    pub agent: AgentKind,
    /// The paired server it is on, and whether it is the main checkout there.
    pub server: Option<(String, bool)>,
}

/// What a new session of an agent starts with in an environment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Level {
    pub model: Option<String>,
    pub permission: Option<String>,
    pub never_asks: bool,
}

/// What the detail pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    Detail,
    /// How to start a new one.
    Start,
    Editor,
}

/// Asked in the detail pane before something happens.
enum Question {
    Delete,
    /// The pull request to run on.
    Pull {
        number: Entity<TextInput>,
        error: Option<String>,
        busy: bool,
        _sub: Subscription,
    },
    /// Run now merges this pull request.
    Merge(u64),
    /// Leave the editor without saving, and then.
    Drop(Then),
    /// Not a question: why Run now did nothing.
    NotRun(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    Close,
    Pick(u64),
    New,
}

/// Whether Run now has to ask the person something first.
pub fn asks_first(a: &Automation) -> bool {
    a.trigger.wants_pull() || a.merges_now().is_some()
}

pub struct AutomationsTab {
    rows: Vec<Row>,
    /// The picked automation's runs, newest first.
    history: Vec<Run>,
    /// What `rows` and `history` were read for.
    seen: Option<(u64, Option<u64>)>,
    around: Around,
    filter: Filter,
    folded: HashSet<Option<PathBuf>>,
    picked: Option<u64>,
    pane: Pane,
    /// In a narrow tab, whether the detail shows and not the list.
    detail_shown: bool,
    question: Option<Question>,
    /// The automation whose Run now was pressed here, until it runs or not.
    pressed: Option<u64>,
    editor: Option<Editor>,
    /// "Describe it", in the start pane and the editor.
    describe: Entity<TextInput>,
    reading: Reading,
    menu: Option<Menu>,
    menu_leaves: Leaving<Menu>,
    /// The menu on its way out in this draw, and how far it is.
    leaving: Option<(Menu, f32)>,
    /// The form as it is drawn, for the open menu: the editor itself is taken
    /// out while it draws.
    menu_form: Option<form::Form>,
    menu_focus: FocusHandle,
    /// What had the focus before the menu took it.
    before_menu: Option<FocusHandle>,
    focus: FocusHandle,
    list_scroll: Scroller,
    pane_scroll: Scroller,
    /// Goes up with each thing the pane shows, so each fades in once.
    shown: usize,
    /// The window has the focus: only then does the running mark move.
    active: bool,
    /// How wide the tab was last drawn.
    width: Rc<Cell<f32>>,
    folds: Folds,
    history_rows: Rows<Run>,
    glides: Glides,
    _subs: Vec<Subscription>,
}

/// The fills of the segmented controls.
#[derive(Default)]
struct Glides {
    filter: ui::SegmentGlide<Filter>,
    when: ui::SegmentGlide<form::When>,
    every: ui::SegmentGlide<form::Every>,
    repeat: ui::SegmentGlide<bool>,
    method: std::collections::HashMap<u64, ui::SegmentGlide<usize>>,
}

impl EventEmitter<AutomationsEvent> for AutomationsTab {}

impl Focusable for AutomationsTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AutomationsTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let describe = cx.new(|cx| TextInput::new("", cx));
        let subs = vec![cx.subscribe_in(&describe, window, Self::on_describe)];
        Self {
            rows: Vec::new(),
            history: Vec::new(),
            seen: None,
            around: Around::default(),
            filter: Filter::All,
            folded: HashSet::new(),
            picked: None,
            pane: Pane::Detail,
            detail_shown: false,
            question: None,
            pressed: None,
            editor: None,
            describe,
            reading: Reading::Nothing,
            menu: None,
            menu_leaves: Leaving::default(),
            leaving: None,
            menu_form: None,
            menu_focus: cx.focus_handle(),
            before_menu: None,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            list_scroll: Scroller::default(),
            pane_scroll: Scroller::default(),
            shown: 0,
            active: true,
            width: Rc::new(Cell::new(1200.)),
            folds: Folds::default(),
            history_rows: Rows::default(),
            glides: Glides::default(),
            _subs: subs,
        }
    }

    // ---- what the shell tells it ----

    /// Whether the rows and the history are those of the engine's `changes`.
    pub fn is_current(&self, changes: u64) -> bool {
        self.seen == Some((changes, self.picked))
    }

    pub fn picked(&self) -> Option<u64> {
        self.picked
    }

    /// The list as it is at the engine's `changes`, and the runs of
    /// [`AutomationsTab::picked`].
    pub fn set_rows(&mut self, changes: u64, rows: Vec<Row>, mut history: Vec<Run>) {
        // A missed run is noted late, at the time it was due.
        history.sort_by_key(|r| std::cmp::Reverse((r.started, r.id)));
        let first = self.seen.is_none();
        self.seen = Some((changes, self.picked));
        self.rows = rows;
        self.history = history;
        if self.picked.is_some_and(|id| self.row(id).is_none()) {
            // Gone from under the editor too: saving it would bring back
            // something else.
            // One that moves to another computer goes from here as it is saved.
            let editing = self.editor.as_ref().filter(|e| !e.saving);
            if editing.map(|e| e.form.id()) == self.picked {
                self.editor = None;
                self.pane = Pane::Detail;
            }
            self.picked = None;
            self.question = None;
        }
        if self.picked.is_none() && (first || self.pane == Pane::Detail) {
            self.picked = self.order().first().copied();
        }
    }

    pub fn set_around(&mut self, around: Around, cx: &mut Context<Self>) {
        if self.around != around {
            self.around = around;
            cx.notify();
        }
    }

    /// The environments and agents the editor shows, to know what a session
    /// there starts with.
    pub fn levels_wanted(&self) -> Vec<(PathBuf, AgentKind)> {
        self.editor
            .as_ref()
            .map(|e| self.step_places(e))
            .unwrap_or_default()
    }

    /// Shows automation `id`, as a notice or the palette asks.
    pub fn open(&mut self, id: u64, cx: &mut Context<Self>) {
        // The filter or a folded project must not hide it.
        self.filter = Filter::All;
        if let Some(row) = self.row(id) {
            let project = row.entry.automation.project.clone();
            self.folded.remove(&project);
        }
        self.leave_editor(Then::Pick(id), cx);
        self.detail_shown = true;
        self.scroll_to_picked();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let at = match (self.pane, &self.editor) {
            (Pane::Editor, Some(e)) => e.first_focus(cx),
            (Pane::Start, _) => self.describe.focus_handle(cx),
            _ => self.focus.clone(),
        };
        window.focus(&at, cx);
    }

    /// The editor's automation is saved as `id`.
    pub fn saved(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        // A server took its time, and the person went on to something else.
        if !self.editor.as_ref().is_some_and(|e| e.saving) {
            return;
        }
        self.editor = None;
        self.picked = Some(id);
        self.show(Pane::Detail, cx);
        self.scroll_to_picked();
        window.focus(&self.focus, cx);
    }

    /// What it asked could not be done, and why. Whether a place here says so.
    pub fn refused(&mut self, why: String, cx: &mut Context<Self>) -> bool {
        if let Some(Question::Pull { error, busy, .. }) = &mut self.question {
            *error = Some(why);
            *busy = false;
        } else if let Some(editor) = &mut self.editor {
            editor.refused = Some(why);
            editor.saving = false;
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Automation `id` runs, as was asked for.
    pub fn runs(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.pressed.take_if(|p| *p == id);
        let told = self.picked == Some(id) && matches!(self.question, Some(Question::NotRun(_)));
        if told || self.asks_pull(id) {
            self.close_question(window, cx);
        }
    }

    /// Automation `id` did not run, and why. False when it was not asked for
    /// here or something else shows by now, so nothing here says it.
    pub fn not_run(&mut self, id: u64, why: &str, cx: &mut Context<Self>) -> bool {
        let pressed = self.pressed.take_if(|p| *p == id).is_some();
        if self.asks_pull(id) {
            return self.refused(why.to_string(), cx);
        }
        let free = matches!(self.question, None | Some(Question::NotRun(_)));
        let shows = pressed && free && self.picked == Some(id) && self.editor.is_none();
        if shows {
            self.question = Some(Question::NotRun(why.to_string()));
            self.pane_scroll.glide_to(0.);
            cx.notify();
        }
        shows
    }

    fn press_run(&mut self, id: u64, pull: Option<u64>, cx: &mut Context<Self>) {
        self.pressed = Some(id);
        cx.emit(AutomationsEvent::Run { id, pull });
    }

    fn asks_pull(&self, id: u64) -> bool {
        self.picked == Some(id) && matches!(self.question, Some(Question::Pull { busy: true, .. }))
    }

    // ---- what it shows ----

    fn row(&self, id: u64) -> Option<&Row> {
        self.rows.iter().find(|r| r.id() == id)
    }

    fn picked_entry(&self) -> Option<&Entry> {
        self.row(self.picked?).map(|r| &r.entry)
    }

    fn project(&self, path: Option<&Path>) -> Option<&ProjectInfo> {
        self.around
            .projects
            .iter()
            .find(|p| Some(p.path.as_path()) == path)
    }

    /// The project a new automation starts in.
    fn new_project(&self) -> Option<&ProjectInfo> {
        self.project(self.around.here.as_deref())
            .or(self.around.projects.first())
    }

    fn narrow(&self) -> bool {
        self.width.get() < NARROW
    }

    /// Puts `pane` on screen, from its top.
    fn show(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = pane;
        self.question = None;
        self.menu = None;
        self.shown += 1;
        self.pane_scroll.reset();
        cx.notify();
    }

    fn pick(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.picked == Some(id) && self.pane == Pane::Detail {
            return;
        }
        self.picked = Some(id);
        self.show(Pane::Detail, cx);
    }

    /// Leaves the editor for `then`, after asking when it would lose changes.
    fn leave_editor(&mut self, then: Then, cx: &mut Context<Self>) {
        if self.pane == Pane::Editor && self.editor.as_ref().is_some_and(Editor::changed) {
            self.question = Some(Question::Drop(then));
            self.pane_scroll.glide_to(0.);
            cx.notify();
            return;
        }
        self.leave_now(then, cx);
    }

    fn leave_now(&mut self, then: Then, cx: &mut Context<Self>) {
        self.editor = None;
        self.reading = Reading::Nothing;
        match then {
            Then::Close => {
                self.show(Pane::Detail, cx);
                self.detail_shown &= self.picked.is_some();
            }
            Then::Pick(id) => self.pick(id, cx),
            Then::New => {
                self.describe.update(cx, |i, cx| i.clear(cx));
                self.show(Pane::Start, cx);
                self.detail_shown = true;
            }
        }
    }

    /// Asks how to start a new one.
    pub fn new_automation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_editor(Then::New, cx);
        self.focus(window, cx);
    }

    fn close_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.question = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn drop_changes(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_now(then, cx);
        self.focus(window, cx);
    }

    // ---- what it does ----

    fn set_on(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(row) = self.row(id).filter(|_| self.is_open(id)) {
            let on = !row.on();
            cx.emit(AutomationsEvent::SetOn(id, on));
        }
    }

    /// Run now. Asks first which pull request when the trigger names none, and
    /// before it merges one.
    pub fn run(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(id).filter(|_| self.is_open(id)) else {
            return;
        };
        let a = &row.entry.automation;
        if a.trigger.wants_pull() {
            let number = cx.new(|cx| TextInput::new("412", cx).mono());
            let sub = cx.subscribe_in(
                &number,
                window,
                move |this: &mut Self, _, ev, window, cx| match ev {
                    InputEvent::Submit | InputEvent::SubmitAlt => this.run_on_pull(id, cx),
                    InputEvent::Cancel => this.close_question(window, cx),
                    InputEvent::Changed => {
                        if let Some(Question::Pull { error, .. }) = &mut this.question {
                            *error = None;
                        }
                        cx.notify();
                    }
                    InputEvent::Complete => window.focus_next(cx),
                    _ => {}
                },
            );
            window.focus(&number.focus_handle(cx), cx);
            self.question = Some(Question::Pull {
                number,
                error: None,
                busy: false,
                _sub: sub,
            });
        } else if let Some(number) = a.merges_now() {
            self.question = Some(Question::Merge(number));
        } else {
            self.press_run(id, None, cx);
            return;
        }
        self.detail_shown = true;
        self.pane_scroll.glide_to(0.);
        cx.notify();
    }

    fn run_on_pull(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(Question::Pull {
            number,
            error,
            busy,
            ..
        }) = &mut self.question
        else {
            return;
        };
        let typed = number
            .read(cx)
            .text()
            .trim()
            .trim_start_matches('#')
            .parse();
        match typed {
            Ok(n) if n > 0 && !*busy => {
                *busy = true;
                self.press_run(id, Some(n), cx);
            }
            Ok(n) if n > 0 => {}
            _ => *error = Some(t!("automations-number-needed").to_string()),
        }
        cx.notify();
    }

    // ---- the keyboard ----

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.key == "escape" && !k.modifiers.modified() {
            return self.on_escape(window, cx);
        }
        // Keys typed in a field are text.
        if k.modifiers.modified() || !self.focus.is_focused(window) || self.menu.is_some() {
            return;
        }
        match (k.key.as_str(), self.picked) {
            ("down", _) => self.step(1, cx),
            ("up", _) => self.step(-1, cx),
            ("home", _) => self.step(isize::MIN, cx),
            ("end", _) => self.step(isize::MAX, cx),
            ("n", _) => self.new_automation(window, cx),
            ("enter", Some(id)) => {
                self.leave_editor(Then::Pick(id), cx);
                self.detail_shown = true;
                cx.notify();
            }
            ("e", Some(id)) => self.edit(id, false, window, cx),
            ("space", Some(id)) => self.set_on(id, cx),
            ("r", Some(id)) => self.run(id, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.close_menu(window, cx);
        } else if self.question.is_some() {
            self.close_question(window, cx);
        } else if self.pane != Pane::Detail {
            self.leave_editor(Then::Close, cx);
            if self.pane == Pane::Detail {
                window.focus(&self.focus, cx);
            }
        } else if self.narrow() && self.detail_shown {
            self.detail_shown = false;
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            return;
        }
        cx.stop_propagation();
    }

    /// Picks the row `by` further down the list.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let order = self.order();
        let Some(last) = order.len().checked_sub(1) else {
            return;
        };
        let at = order.iter().position(|id| Some(*id) == self.picked);
        let to = at.map_or(0, |at| at.saturating_add_signed(by).min(last));
        self.leave_editor(Then::Pick(order[to]), cx);
        self.scroll_to_picked();
    }

    // ---- drawing ----

    /// Nothing to list, and nothing on its way.
    fn is_empty(&self) -> bool {
        self.rows.is_empty() && !self.around.servers.iter().any(|s| s.slow)
    }

    fn header(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let empty = self.is_empty();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::TOOLBAR_H + 8.))
            .px(ui::sp(12.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .when(self.narrow() && self.detail_shown && !empty, |d| {
                d.child(
                    icon_button(
                        "automations-back",
                        "arrow-left01",
                        14.,
                        t!("automations-back"),
                    )
                    // action: none, it moves inside this tab.
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.leave_editor(Then::Close, cx);
                        if this.pane == Pane::Detail {
                            this.detail_shown = false;
                            window.focus(&this.focus, cx);
                        }
                    })),
                )
            })
            .child(icon("flash", 14.).text_color(theme::text_subtle()))
            .child(ui::text(
                Type::Label,
                theme::content(),
                t!("automations-title"),
            ))
            .when(!empty, |d| {
                d.child(ui::text(
                    Type::Label,
                    theme::text_faint(),
                    self.rows.len().to_string(),
                ))
            })
            .child(div().flex_1())
            .when(!empty, |d| {
                d.child(
                    ui::button_with(
                        "automations-new",
                        Some("add01"),
                        t!("automations-new"),
                        ButtonKind::Outline,
                        true,
                    )
                    // action: none, it opens the form in this tab.
                    .on_click(cx.listener(|this, _, window, cx| this.new_automation(window, cx))),
                )
            })
            .child(self.menu_button("automations-more", Menu::Tab, t!("automations-more"), cx))
    }

    fn unsaved_line(&self) -> Option<gpui::Div> {
        let why = self.around.unsaved.clone()?;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(ui::sp(8.))
                .px(ui::sp(12.))
                .py(ui::sp(6.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(icon("alert-circle", 14.).text_color(theme::attention()))
                .child(
                    ui::text(
                        Type::Label,
                        theme::attention().into(),
                        t!("automations-unsaved", why = why),
                    )
                    .min_w_0(),
                ),
        )
    }

    /// The pane beside the list, fading in when it shows something else.
    fn pane(&mut self, keys: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.pane == Pane::Editor && self.editor.is_some();
        let body = match self.pane {
            Pane::Editor if editing => self.render_editor(window, cx),
            Pane::Start => self.render_start(cx),
            _ => self.render_detail(cx),
        };
        let footer = editing.then(|| self.render_footer(cx));
        self.pane_scroll.step(window, cx);
        let pane = div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("automations-pane")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.pane_scroll.handle)
                    .when(keys, |d| d.track_focus(&self.focus))
                    .on_scroll(cx.listener(|this, _, _, _| this.pane_scroll.stop()))
                    .child(div().p(ui::sp(ui::PAGE_PAD)).child(body)),
            )
            .children(footer);
        motion::fade_in(pane, ("automations-pane-in", self.shown), motion::FAST).into_any_element()
    }

    /// Notes the width for the next draw, which decides its layout.
    fn measure(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (width, id) = (self.width.clone(), cx.entity_id());
        canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, _: &mut Window, cx: &mut App| {
                let now = f32::from(bounds.size.width);
                if (now - width.get()).abs() > 0.5 {
                    width.set(now);
                    // A notify while the window paints marks no new frame.
                    cx.defer(move |cx| cx.notify(id));
                }
            },
        )
        .absolute()
        .size_full()
    }
}

impl Render for AutomationsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.active = window.is_window_active();
        // Lives only while the tab is drawn. Back after another tab, the
        // history must not slide from places nobody saw.
        let drawn = window.use_keyed_state("automations-drawn", cx, |_, _| false);
        if !drawn.read(cx) {
            self.history_rows.forget();
            drawn.update(cx, |drawn, _| *drawn = true);
        }
        self.leaving = self.menu_leaves.track(self.menu.as_ref(), window);
        let menu = self.menu.is_some() || self.leaving.is_some();
        self.menu_form = (menu.then_some(self.editor.as_ref()).flatten()).map(|e| e.form.clone());
        self.set_placeholders(cx);
        let header = self.header(cx);
        let unsaved = self.unsaved_line();
        let body = if self.is_empty() && self.pane == Pane::Detail {
            self.render_empty(cx)
        } else {
            let one = self.narrow() || self.is_empty();
            let list = (!one || (!self.detail_shown && self.pane == Pane::Detail))
                .then(|| self.render_list(one, window, cx));
            // The list has the keys. With no list drawn, the detail in its
            // place takes them: up and down still go from one to the next.
            let keys = list.is_none() && self.pane == Pane::Detail;
            let pane = (!one || list.is_none()).then(|| self.pane(keys, window, cx));
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .children(list)
                .children(pane.map(|p| div().flex_1().min_w_0().min_h_0().child(p)))
                .into_any_element()
        };
        self.folds.drawn(window);
        self.history_rows.drawn(window);
        div()
            .key_context("Automations")
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(self.measure(cx))
            .child(header)
            .children(unsaved)
            .child(body)
            .when(self.menu.is_some(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
                        ),
                )
            })
    }
}

/// A card in the detail pane that says one thing and offers what to do.
fn note(
    icon_name: &str,
    color: gpui::Hsla,
    title: impl Into<SharedString>,
    body: Option<SharedString>,
    actions: Vec<AnyElement>,
) -> gpui::Div {
    div()
        .flex()
        .gap(ui::sp(8.))
        .p(ui::sp(12.))
        .rounded(ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border())
        .child(icon(icon_name, 14.).mt(px(2.)).text_color(color))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(2.))
                .child(
                    ui::text(Type::Label, theme::content(), title)
                        .font_weight(gpui::FontWeight::MEDIUM),
                )
                .children(body.map(|b| ui::text(Type::Label, theme::text_subtle(), b)))
                .when(!actions.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(ui::sp(8.))
                            .mt(ui::sp(6.))
                            .children(actions),
                    )
                }),
        )
}

fn now() -> u64 {
    unix_now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{Step, Trigger};

    pub fn project(path: &str) -> ProjectInfo {
        let name = rows::folder_name(Path::new(path));
        ProjectInfo {
            path: path.into(),
            repo: Some(format!("acme/{name}")),
            check: None,
            envs: vec![EnvInfo {
                path: path.into(),
                name: "main".into(),
                main: true,
                agent: AgentKind::Claude,
                server: None,
            }],
            name: name.into(),
        }
    }

    #[test]
    fn run_now_asks_only_for_what_it_can_not_know() {
        let on = |trigger, steps| Automation {
            trigger,
            steps,
            ..Default::default()
        };
        let merge = || {
            vec![Step::Merge {
                method: "squash".into(),
            }]
        };
        let repo = || "acme/web".to_string();
        let mine = on(Trigger::ChecksFailOnMine { repo: repo() }, vec![]);
        assert!(asks_first(&mine));
        let passes = || Trigger::PrChecksPass {
            repo: repo(),
            number: 64,
        };
        assert_eq!(on(passes(), merge()).merges_now(), Some(64));
        // It names its pull request, and only tells about it.
        assert!(!asks_first(&on(passes(), vec![])));
        let moves = Trigger::BranchMoves {
            repo: repo(),
            branch: None,
        };
        assert!(!asks_first(&on(moves, vec![])));
    }
}
