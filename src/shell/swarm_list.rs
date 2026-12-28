//! The Swarm section of the Session tab: the workers of the swarm the
//! session on screen leads, and its starts that are no session yet. A row
//! opens its worker, and a worker's permission request is answered under its
//! row. `agent::swarm::facts` decides what each row says.

use std::cell::RefCell;
use std::collections::HashMap;

use super::agent_cli::cli_status;
use super::subagents::{SessionSection, row_heard, row_layout, row_words};
use super::*;
use crate::agent::subagent_list::{self, Kind, Line, Standing};
use crate::agent::{Entry, SwarmSeen, Thread, WorkerSeen, open_step, permission_asks, swarm};
use crate::model::{Session, Status};
use crate::t;
use crate::ui::motion;
use crate::ui::{ButtonKind, Type};

/// How far back a worker's open step is looked for: a call still open is
/// among its last entries, and the list is drawn every second.
const RECENT_ENTRIES: usize = 40;

/// What a worker waits on the person for, as its row answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// A permission request, by its id, and what it asks for.
    Permission { request: String, what: String },
    /// A plan, a secret file or a question: only its session shows what the
    /// answer needs.
    Open { what: String },
}

impl Ask {
    fn what(&self) -> &str {
        match self {
            Ask::Permission { what, .. } | Ask::Open { what } => what,
        }
    }
}

/// A worker that is a session: where it is, and what it asks.
struct Listed {
    pi: usize,
    ei: usize,
    ask: Option<Ask>,
}

/// What the Swarm section shows for one session.
struct Listing {
    lines: Vec<Line>,
    /// The rows that are sessions, by their id. A start that is no session
    /// yet has none.
    sessions: HashMap<String, Listed>,
}

/// The Swarm section's state between draws.
#[derive(Default)]
pub(super) struct SwarmList {
    /// The finished workers show, each in a row, not as one line.
    pub done_open: bool,
    /// The open rows as last drawn: one that comes, goes or starts to need
    /// the person moves to where it is now.
    rows: RefCell<motion::Rows<Line>>,
    /// Each row's keyboard focus, which Deny and Allow hand back to it.
    focus: RefCell<HashMap<String, gpui::FocusHandle>>,
    /// Stop all on its way out, once nothing is left to stop.
    stop_all: RefCell<motion::Leaving<()>>,
}

impl SwarmList {
    /// Ends a draw of the panel. A list it did not show is forgotten: what
    /// changes while another tab is in front is not played later.
    pub(super) fn drawn(&self, window: &Window) {
        self.rows.borrow_mut().drawn(window);
    }
}

/// What `t`'s agent waits on the person for.
fn ask_of(t: &Thread) -> Option<Ask> {
    if let Some(p) = t.pending_permission() {
        let tool = t.entries().iter().rev().find_map(|e| match &**e {
            Entry::Tool(call) if call.id == p.tool_call_id => Some(call),
            _ => None,
        });
        let what = permission_asks(tool, &p.title).unwrap_or_else(|| p.title.replace('`', ""));
        let open = p.plan.is_some() || p.secret.is_some() || p.automation.is_some();
        return Some(if open {
            Ask::Open { what }
        } else {
            Ask::Permission {
                request: p.tool_call_id.clone(),
                what,
            }
        });
    }
    let question = t.pending_question()?.questions.first();
    Some(Ask::Open {
        what: question.map(|q| q.question.clone()).unwrap_or_default(),
    })
}

/// What session `s` does as a swarm lists it, and the Unix second its turn
/// started, or ended once it rests.
fn standing_of(s: &Session, now: u64, cx: &App) -> (Status, u64) {
    let live = s.live.as_ref().map(|l| l.thread.read(cx));
    let status = live.map_or(s.status, |t| cli_status(t).listed(t.in_background()));
    let turn = live.and_then(|t| t.turn_elapsed());
    let since = match (status, turn) {
        (Status::Working | Status::NeedsInput, Some(turn)) => now.saturating_sub(turn.as_secs()),
        _ => s.updated,
    };
    (status, since)
}

/// Session `s` as a worker of the swarm on screen, and what it asks.
fn worker_of(s: &Session, held: bool, now: u64, cx: &App) -> (swarm::Worker, Option<Ask>) {
    let live = s.live.as_ref().map(|l| l.thread.read(cx));
    let (status, since) = standing_of(s, now, cx);
    let ask = live
        .filter(|_| status == Status::NeedsInput)
        .and_then(ask_of);
    // A worker nobody looks at lets its agent go once it failed.
    let error = (status == Status::Error)
        .then(|| s.failed.as_ref().map(|e| e.to_string()))
        .flatten();
    let step = live.and_then(|t| {
        let entries = t.entries();
        open_step(&entries[entries.len().saturating_sub(RECENT_ENTRIES)..])
    });
    let headline = || s.headline.as_ref().map(|h| h.to_string());
    let worker = swarm::Worker {
        id: s.id.to_string(),
        title: s.title.to_string(),
        opened_by: s.opened_by.as_deref().unwrap_or_default().to_string(),
        status,
        since,
        asks: ask.as_ref().map(|a| a.what().to_string()),
        held,
        doing: step.or_else(headline),
        last_at: None,
        said: error.or_else(headline),
        stopped: s.stopped.clone(),
    };
    (worker, ask)
}

impl Shell {
    /// Every session, with where it is.
    pub(super) fn all_sessions(&self) -> Vec<(usize, usize, &Session)> {
        let mut out = Vec::new();
        for (pi, p) in self.projects.iter().enumerate() {
            for (ei, e) in p.environments.iter().enumerate() {
                out.extend(e.sessions.iter().map(|s| (pi, ei, s)));
            }
        }
        out
    }

    /// The workers of the swarm session `captain` leads: the sessions it
    /// started and the ones those started, the oldest first. An archived
    /// worker is off the list; an archived captain keeps its swarm.
    fn workers_of(&self, captain: &str) -> Vec<(usize, usize, &Session)> {
        let mut workers = self.started_below(captain);
        workers.retain(|(_, _, s)| !s.settled);
        workers
    }

    /// Every session `captain` started and the ones those started, archived
    /// ones too, the oldest first.
    fn started_below(&self, captain: &str) -> Vec<(usize, usize, &Session)> {
        let all = self.all_sessions();
        let links: Vec<swarm::Link> = all
            .iter()
            .map(|(_, _, s)| swarm::Link {
                id: &s.id,
                opened_by: s.opened_by.as_deref(),
            })
            .collect();
        let Some(at) = links.iter().position(|l| l.id == captain) else {
            return Vec::new();
        };
        let mut workers: Vec<(usize, usize, &Session)> = (0..all.len())
            .filter(|&i| swarm::line_of(&links, i).contains(&at))
            .map(|i| all[i])
            .collect();
        // An id starts with the time its session was made.
        workers.sort_by_key(|(_, _, s)| (s.id.len(), s.id.clone()));
        workers
    }

    /// The starts session `captain` and its workers asked for that are no
    /// session yet.
    fn starts_of(&self, captain: &str, workers: &[(usize, usize, &Session)]) -> Vec<swarm::Start> {
        let in_swarm =
            |id: &str| id == captain || workers.iter().any(|(_, _, s)| s.id.as_ref() == id);
        let title = |id: &str| {
            let found = (self.all_sessions().into_iter()).find(|s| s.2.id.as_ref() == id);
            found.map(|(_, _, s)| s.title.to_string())
        };
        self.start_queue.starts(in_swarm, title)
    }

    /// The swarm below session `id` as its transcript draws it: in its start
    /// cards, where an archived worker keeps its line, and in the line above
    /// its input.
    pub(super) fn swarm_seen(&self, id: &str, now: u64, cx: &App) -> SwarmSeen {
        let (tickets, tickets_since) = self.start_queue.tickets();
        let all = self.all_sessions();
        // Most sessions started none: they are not looked up further.
        let started = |(_, _, s): &(usize, usize, &Session)| s.opened_by.as_deref() == Some(id);
        let home = all.iter().find(|(_, _, s)| s.id.as_ref() == id);
        let workers = match home.filter(|_| all.iter().any(started)) {
            Some(&(pi, ei, _)) => (self.started_below(id).into_iter())
                .map(|(wpi, wei, s)| {
                    let (status, since) = standing_of(s, now, cx);
                    let env = &self.projects[wpi].environments[wei];
                    WorkerSeen {
                        id: s.id.to_string(),
                        title: s.title.to_string(),
                        branch: ((wpi, wei) != (pi, ei)).then(|| env.branch.to_string()),
                        status,
                        stopped: s.stopped.is_some(),
                        since,
                    }
                })
                .collect(),
            None => Vec::new(),
        };
        SwarmSeen {
            workers,
            tickets,
            tickets_since,
        }
    }

    /// The Swarm section of session `captain`; `None` when it has none: it
    /// leads no swarm and started nothing.
    fn swarm_listing(&self, captain: &str, now: u64, cx: &App) -> Option<Listing> {
        let workers = self.workers_of(captain);
        let starts = self.starts_of(captain, &workers);
        let leads =
            (self.all_sessions().iter()).any(|(_, _, s)| s.id.as_ref() == captain && s.captain);
        if !leads && workers.is_empty() && starts.is_empty() {
            return None;
        }
        let mut sessions = HashMap::new();
        let mut facts = Vec::with_capacity(workers.len());
        for (pi, ei, s) in workers {
            let held = s.status == Status::NeedsInput && self.question_held(&s.id, s.waited());
            let (worker, ask) = worker_of(s, held, now, cx);
            sessions.insert(worker.id.clone(), Listed { pi, ei, ask });
            facts.push(worker);
        }
        let facts = swarm::facts(captain, &facts, &starts, now);
        Some(Listing {
            lines: subagent_list::lines_of(&facts, Kind::Workers, now),
            sessions,
        })
    }

    /// What the queue of session `captain` holds back: whether the person
    /// stopped it, so that nothing goes to its agent until they write to it,
    /// and how many reports of its workers wait there for that.
    fn swarm_held(&self, captain: &str, cx: &App) -> (bool, usize) {
        let all = self.all_sessions();
        let Some((_, _, s)) = all.iter().find(|(_, _, s)| s.id.as_ref() == captain) else {
            return (false, 0);
        };
        match s.live.as_ref().map(|l| l.thread.read(cx)) {
            Some(t) if t.on_hold() || t.queue_paused() => (true, swarm::reports_in(t.queued())),
            Some(_) => (false, 0),
            None => (s.held, 0),
        }
    }

    /// How many rows the Swarm section of session `captain` has, for the
    /// tab's count.
    pub(super) fn swarm_count(&self, captain: &str) -> usize {
        let workers = self.workers_of(captain);
        workers.len() + self.starts_of(captain, &workers).len()
    }

    /// A row of session `captain`'s Swarm section counts time: a worker
    /// works or asks, or an environment is being made.
    pub(super) fn swarm_live(&self, captain: &str) -> bool {
        let workers = self.workers_of(captain);
        let busy = |s: &Session| matches!(s.status, Status::Working | Status::NeedsInput);
        workers.iter().any(|(_, _, s)| busy(s))
            || (self.starts_of(captain, &workers).iter())
                .any(|s| matches!(s.waits, swarm::Waits::Environment(_)))
    }

    /// Session `opener` has a new worker, or a start that waits: the Session
    /// tab of the session on screen opens for it as for a first subagent,
    /// when that session is `opener` or one above it.
    pub(super) fn swarm_grew(&mut self, opener: &str, cx: &mut Context<Self>) {
        let above: Vec<SharedString> = {
            let all = self.all_sessions();
            let links: Vec<swarm::Link> = all
                .iter()
                .map(|(_, _, s)| swarm::Link {
                    id: &s.id,
                    opened_by: s.opened_by.as_deref(),
                })
                .collect();
            let at = links.iter().position(|l| l.id == opener);
            let line = at.map(|at| swarm::line_of(&links, at)).unwrap_or_default();
            at.into_iter()
                .chain(line)
                .map(|i| all[i].2.id.clone())
                .collect()
        };
        for id in above {
            self.subagent_spawned(&id, cx);
        }
        cx.notify();
    }

    /// The Swarm section of session `captain`: its title, then its rows, or
    /// nothing when the session has no swarm.
    pub(super) fn render_swarm_section(
        &self,
        captain: &SharedString,
        now: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(listing) = self.swarm_listing(captain, now, cx) else {
            return Vec::new();
        };
        let (stopped, reports) = self.swarm_held(captain, cx);
        let count =
            (!listing.lines.is_empty()).then(|| swarm::heading(&listing.lines, stopped).into());
        let title = self.fold_title(SessionSection::Swarm, t!("swarm-title"), count, cx);
        // Stop all, while a worker works, asks or waits to start.
        let can_stop =
            (listing.lines.iter()).any(|l| l.standing.is_live() || l.standing == Standing::Queued);
        let leaving = {
            let mut stop_all = self.subagents.swarm.stop_all.borrow_mut();
            stop_all.track(can_stop.then_some(&()), window)
        };
        let stop_all = match (can_stop, leaving) {
            (true, _) => {
                let button = self.swarm_stop_all(cx);
                Some(motion::fade_in(button, "swarm-stop-all-in", motion::FAST).into_any_element())
            }
            (false, Some(((), t))) => {
                let (opacity, _) = motion::leave_at(t, motion::From::Above, 0.);
                Some(motion::inert(self.swarm_stop_all(cx).opacity(opacity)))
            }
            (false, None) => None,
        };
        let mut out = vec![match stop_all {
            Some(stop_all) => div()
                .flex()
                .items_end()
                .child(div().flex_1().min_w_0().child(title))
                .child(stop_all)
                .into_any_element(),
            None => title,
        }];
        if !self.section_open(SessionSection::Swarm) {
            return out;
        }
        let limits = swarm::limits();
        if listing.lines.is_empty() {
            out.push(
                ui::empty_state(
                    "steering",
                    &t!("swarm-empty-title"),
                    &t!("swarm-empty-body", count = limits.at_once),
                    None,
                )
                .into_any_element(),
            );
            out.push(self.swarm_limits_line(limits, cx));
            return out;
        }
        let (done, open): (Vec<&Line>, Vec<&Line>) = listing
            .lines
            .iter()
            .partition(|l| l.group == Standing::Done);
        let done_open = self.subagents.swarm.done_open;

        let tracked = {
            let shown = (open.iter())
                .map(|l| (SharedString::from(l.id.clone()), (*l).clone()))
                .collect();
            // A list of its own for each captain: another session's swarm
            // does not move into this one's place.
            let list = SharedString::from(format!("swarm-{captain}"));
            self.subagents.swarm.rows.borrow_mut().track(list, shown)
        };
        (self.subagents.swarm.focus.borrow_mut()).retain(|id, _| listing.sessions.contains_key(id));
        let mut rows: Vec<AnyElement> = Vec::with_capacity(tracked.len());
        for at in tracked {
            let shown_done = done_open && done.iter().any(|l| l.id == at.row.id);
            let parts = match at.leaving {
                // A start that left the line is the worker that came in, or was
                // taken out of the queue, and a worker the open "done" line
                // shows is there already: only the gap closes.
                true if at.row.standing == Standing::Queued || shown_done => Vec::new(),
                // A worker that finished goes as it was.
                true => {
                    let id = SharedString::from(format!("swarm-out-{}", at.row.id));
                    let row = row_layout(div().id(id), &at.row, row_words(&at.row, now));
                    vec![motion::inert(row)]
                }
                false => vec![self.swarm_row(&at.row, &listing, captain, now, cx)],
            };
            rows.push(at.draw(2., parts));
        }
        out.push(
            div()
                .id("swarm-rows")
                .role(gpui::Role::List)
                .flex()
                .flex_col()
                .gap(crate::ui::sp(2.))
                .children(rows)
                .into_any_element(),
        );
        if !done.is_empty() {
            out.push(self.done_fold(SessionSection::Swarm, done.len(), done_open, cx));
        }
        if done_open {
            out.extend(done.iter().map(|line| {
                // Comes in under the line that opened it.
                motion::enter(
                    div().child(self.swarm_row(line, &listing, captain, now, cx)),
                    SharedString::from(format!("swarm-done-in-{}", line.id)),
                    motion::From::Above,
                    4.,
                    motion::FAST,
                )
                .into_any_element()
            }));
        }
        if reports > 0 {
            out.push(
                div()
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(4.))
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("swarm-reports-wait", count = reports),
                    ))
                    .into_any_element(),
            );
        }
        out.push(self.swarm_limits_line(limits, cx));
        out
    }

    /// Stop all, at the end of the Swarm heading.
    fn swarm_stop_all(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let label = t!("swarm-stop-all");
        ui::focusable(ui::labelled(
            div().id("swarm-stop-all"),
            gpui::Role::Button,
            label.clone(),
        ))
        .flex_none()
        .px(crate::ui::sp(6.))
        .py(crate::ui::sp(2.))
        .rounded(crate::ui::rad(6.))
        .cursor_pointer()
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .hover(|d| d.bg(theme::fill_hover()).text_color(theme::text()))
        .tooltip(ui::tip_text(t!("swarm-stop-all-tip")))
        .child(label)
        .on_click(cx.listener(|this, _, window, cx| {
            // The heading under it folds the section on a click.
            cx.stop_propagation();
            let _ = this.run_action(Act::StopSwarm, Caller::Person, None, window, cx);
        }))
    }

    /// One row of the Swarm section: a worker, which opens its session and
    /// shows what it asks under it, or a start that is no session yet.
    fn swarm_row(
        &self,
        line: &Line,
        listing: &Listing,
        captain: &SharedString,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(line.id.clone());
        let words = row_words(line, now);
        let heard = row_heard(line, &words.0, &words.1, &words.2);
        let name = words.0.clone();
        let element = SharedString::from(format!("swarm-row-{captain}-{id}"));
        let Some(listed) = listing.sessions.get(&line.id) else {
            // No session to open yet: an item of the list, not a button.
            let row = ui::labelled(div().id(element), gpui::Role::ListItem, heard);
            return row_layout(row, line, words).into_any_element();
        };
        let focus = {
            let mut focus = self.subagents.swarm.focus.borrow_mut();
            let focus = focus.entry(line.id.clone());
            focus.or_insert_with(|| cx.focus_handle()).clone()
        };
        let (pi, ei) = (listed.pi, listed.ei);
        let open = id.clone();
        let row = ui::focusable(ui::labelled(div().id(element), gpui::Role::Button, heard))
            .track_focus(&focus)
            .cursor_pointer()
            .hover(|d| d.bg(theme::fill_hover()))
            // action: none, opens a session listed in this tab.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_session_at(pi, ei, open.clone(), window, cx);
            }));
        let row = row_layout(row, line, words);
        let Some(ask) = &listed.ask else {
            return row.into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .child(row)
            .child(self.swarm_request(&id, &name, ask, (pi, ei), line.depth, focus, cx))
            .into_any_element()
    }

    /// What a worker asks, under its row: the command in mono, with Deny and
    /// Allow, or the way to its session when only that can answer.
    #[allow(clippy::too_many_arguments)] // One row's request: each is a part of it.
    fn swarm_request(
        &self,
        id: &SharedString,
        name: &str,
        ask: &Ask,
        (pi, ei): (usize, usize),
        depth: usize,
        row: gpui::FocusHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let what = crate::redact::chat_text(ask.what()).0.into_owned();
        let answer = |approve: bool| {
            let (id, row) = (id.clone(), row.clone());
            let request = match ask {
                Ask::Permission { request, .. } => request.clone(),
                Ask::Open { .. } => String::new(),
            };
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let env = (this.projects.get(pi))
                    .and_then(|p| p.environments.get(ei))
                    .map(|e| e.path.clone());
                if let Some(env) = env {
                    // A request answered elsewhere meanwhile has nothing left
                    // to answer, and its row says so on the next draw.
                    let _ = this.resolve_window_permission(&env, &id, &request, approve, "", cx);
                }
                // The buttons go with the request: the keyboard stays on the row.
                window.focus(&row, cx);
            })
        };
        let buttons = match ask {
            Ask::Permission { .. } => div()
                .flex()
                .gap(crate::ui::sp(6.))
                .child(
                    ui::button(
                        SharedString::from(format!("swarm-deny-{id}")),
                        t!("swarm-deny-label"),
                        ButtonKind::Outline,
                        true,
                    )
                    .aria_label(t!("swarm-deny", name = name))
                    // action: none, answers a request shown in this tab.
                    .on_click(answer(false)),
                )
                .child(
                    ui::button(
                        SharedString::from(format!("swarm-allow-{id}")),
                        t!("swarm-allow-label"),
                        ButtonKind::Primary,
                        true,
                    )
                    .aria_label(t!("swarm-allow", name = name))
                    // action: none, answers a request shown in this tab.
                    .on_click(answer(true)),
                ),
            Ask::Open { .. } => {
                let open = id.clone();
                div().flex().child(
                    ui::button(
                        SharedString::from(format!("swarm-open-{id}")),
                        t!("swarm-open-to-answer"),
                        ButtonKind::Outline,
                        true,
                    )
                    // action: none, opens a session listed in this tab.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_session_at(pi, ei, open.clone(), window, cx);
                    })),
                )
            }
        };
        div()
            .flex()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(8.))
            .pb(crate::ui::sp(8.))
            // Under the row's words: past its steps in and its mark.
            .children((0..depth.min(4)).map(|_| div().flex_none().w(crate::ui::sp(8.))))
            .child(div().flex_none().w(px(10.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(6.))
                    .when(!what.is_empty(), |d| {
                        d.child(
                            div()
                                .px(crate::ui::sp(8.))
                                .py(crate::ui::sp(6.))
                                .rounded(crate::ui::rad(8.))
                                .bg(theme::fill_hover())
                                .font_family(theme::FONT_MONO)
                                .ty(Type::Mono)
                                .text_color(theme::text_muted())
                                .line_clamp(3)
                                .child(what),
                        )
                    })
                    .child(buttons),
            )
            .into_any_element()
    }

    /// "At most 4 at once, 24 in all": the swarm's limits, which opens their
    /// rows in Settings.
    fn swarm_limits_line(&self, limits: swarm::Limits, cx: &mut Context<Self>) -> AnyElement {
        let label = t!(
            "swarm-limits",
            at_once = limits.at_once,
            in_all = limits.in_all
        );
        div()
            .flex()
            .child(
                ui::focusable(ui::labelled(
                    div().id("swarm-limits"),
                    gpui::Role::Button,
                    label.clone(),
                ))
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(4.))
                .rounded(crate::ui::rad(6.))
                .cursor_pointer()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .hover(|d| d.bg(theme::fill_hover()).text_color(theme::text()))
                .tooltip(ui::tip_text(t!("swarm-limits-tip")))
                .child(label)
                // action: none, opens Settings on the rows this line reads.
                .on_click(cx.listener(|this, _, window, cx| {
                    crate::settings_view::start_on_setting(
                        crate::settings_registry::Id::SwarmAtOnce,
                    );
                    this.open_settings(window, cx);
                })),
            )
            .into_any_element()
    }
}
