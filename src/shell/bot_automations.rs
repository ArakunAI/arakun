//! A bot's automations in its panel: their tab, and one of them with its
//! runs. The form that makes and edits them is
//! `bot_automation_form.rs`; what starts them is `bot_runs.rs`.

use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use super::bot_panel::{
    Opened, ask_box, divided, panel_row, part, part_head, section, small_note, text,
};
use super::bots::Listed;
use super::{Modal, Shell};
use crate::bots::automation::{Automation, Reason, Run, RunsIn, State, Why, day_start};
use crate::bots::event::{Kind, Trigger};
use crate::bots::watch::Source;
use crate::bots::{Automations, store};
use crate::git_dialogs::{ConfirmDialog, GitDialogEvent};
use crate::model::{self, unix_now};
use crate::schedule;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _};

/// Runs listed on an automation's page, and under the automations with more
/// asked for.
const RUNS_SHOWN: usize = 20;
/// Runs listed under the automations: the latest of all of them.
const LATEST_RUNS: usize = 3;

/// How an automation is doing, as its row says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Running,
    /// Run now was asked for and has not started.
    Next,
    Off,
    Failed,
    /// It runs once and has not yet.
    Waiting,
    Idle,
}

fn mark(a: &Automation, all: &Automations) -> Mark {
    if all.running(a.id).is_some() {
        Mark::Running
    } else if a.run_now {
        Mark::Next
    } else if !a.enabled {
        Mark::Off
    } else if all
        .runs_of(a.id)
        .next()
        .is_some_and(|r| r.state == State::Failed)
    {
        Mark::Failed
    } else if a.once {
        Mark::Waiting
    } else {
        Mark::Idle
    }
}

impl Mark {
    fn label(self) -> Option<SharedString> {
        Some(match self {
            Mark::Running => t!("bots-auto-running"),
            Mark::Next => t!("bots-auto-next"),
            Mark::Failed => t!("bots-auto-failed"),
            Mark::Waiting => t!("bots-auto-waiting"),
            // The Off group already says it.
            Mark::Off | Mark::Idle => return None,
        })
    }
}

/// What happened, in words short enough for a chip.
pub(super) fn event_label(k: Kind) -> SharedString {
    match k {
        Kind::PrOpened => t!("bots-event-pr-opened"),
        Kind::PrPushed => t!("bots-event-pr-pushed"),
        Kind::PrReady => t!("bots-event-pr-ready"),
        Kind::PrConflicted => t!("bots-event-pr-conflicted"),
        Kind::PrMerged => t!("bots-event-pr-merged"),
        Kind::PrClosed => t!("bots-event-pr-closed"),
        Kind::CiFailed => t!("bots-event-ci-failed"),
        Kind::CiPassed => t!("bots-event-ci-passed"),
        Kind::CiFinished => t!("bots-event-ci-finished"),
        Kind::Comment => t!("bots-event-comment"),
        Kind::ReviewComment => t!("bots-event-review-comment"),
        Kind::Review => t!("bots-event-review"),
        Kind::ReviewRequested => t!("bots-event-review-requested"),
        Kind::Assigned => t!("bots-event-assigned"),
        Kind::Mentioned => t!("bots-event-mentioned"),
        Kind::Labeled => t!("bots-event-labeled"),
        Kind::IssueOpened => t!("bots-event-issue-opened"),
        Kind::IssueClosed => t!("bots-event-issue-closed"),
        Kind::LinearOpened => t!("bots-event-linear-opened"),
        Kind::LinearAssigned => t!("bots-event-linear-assigned"),
        Kind::LinearComment => t!("bots-event-linear-comment"),
        Kind::LinearMentioned => t!("bots-event-linear-mentioned"),
        Kind::LinearMoved => t!("bots-event-linear-moved"),
        Kind::LinearLabeled => t!("bots-event-linear-labeled"),
    }
}

/// Where `t` listens; None is everything the person takes part in.
pub(super) fn place(t: &Trigger) -> Option<String> {
    t.subject
        .clone()
        .or_else(|| (!t.repos.is_empty()).then(|| t.repos.join(", ")))
}

/// The events that start `a`, on one line, with their place when they share
/// it.
fn events_line(a: &Automation) -> Option<String> {
    let first = a.on.first()?;
    let what = match a.on.len() {
        1 => event_label(first.event),
        _ if a.once => t!("bots-auto-first-news"),
        n => t!(
            "bots-auto-events-more",
            event = event_label(first.event).to_string(),
            count = n - 1
        ),
    };
    let at = place(first).filter(|p| a.on.iter().all(|t| place(t).as_ref() == Some(p)));
    Some(match at {
        Some(at) => format!("{what} · {at}"),
        None => what.to_string(),
    })
}

/// When `a` runs, on one line.
pub(super) fn when_line(a: &Automation, now: u64) -> String {
    let events = events_line(a);
    if a.once {
        let by = a.by.map(|by| schedule::when(by, now));
        return match (events, by) {
            (Some(what), Some(when)) => {
                t!("bots-auto-once-or-by", what = what, when = when).to_string()
            }
            (Some(what), None) => t!("bots-auto-once", when = what).to_string(),
            (None, by) => t!("bots-auto-once", when = by.unwrap_or_default()).to_string(),
        };
    }
    let schedule = a.schedule.as_ref().map(|s| s.describe());
    schedule
        .into_iter()
        .chain(events)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What narrows `t` besides its place.
fn filters_line(t: &Trigger) -> String {
    let mut parts = vec![match place(t) {
        Some(at) => t!("bots-auto-in", place = at),
        None => t!("bots-auto-in-yours"),
    }];
    if t.only_mine() {
        parts.push(t!("bots-auto-opened-by-you"));
    } else if !t.author.is_empty() {
        parts.push(t!("bots-auto-opened-by", who = t.author.join(", ")));
    }
    if let Some(label) = &t.label {
        parts.push(t!("bots-auto-with-label", label = label.as_str()));
    }
    if let Some(words) = &t.text {
        parts.push(t!("bots-auto-with-text", text = words.as_str()));
    }
    if t.from_owner {
        parts.push(t!("bots-auto-from-you"));
    }
    if !t.from.is_empty() {
        parts.push(t!("bots-auto-from", who = t.from.join(", ")));
    }
    parts.join(" · ")
}

/// The events of `on` with what narrows them, those narrowed alike together.
fn events_by_filters(on: &[Trigger]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for t in on {
        let (event, filters) = (event_label(t.event), filters_line(t));
        match out.iter_mut().find(|(_, f)| *f == filters) {
            Some((events, _)) => {
                events.push_str(", ");
                events.push_str(&event);
            }
            None => out.push((event.to_string(), filters)),
        }
    }
    out
}

/// What started `r`.
fn run_title(r: &Run) -> SharedString {
    match r.why {
        Why::Schedule => t!("bots-run-schedule"),
        Why::Deadline => t!("bots-run-deadline"),
        Why::Hand => t!("bots-run-hand"),
        Why::Event => r
            .about
            .as_deref()
            .and_then(|about| {
                let (subject, word) = about.rsplit_once(' ')?;
                Some(format!("{} · {subject}", event_label(Kind::parse(word)?)).into())
            })
            .unwrap_or_else(|| t!("bots-run-event")),
    }
}

fn reason_text(r: &Reason) -> SharedString {
    match r {
        Reason::PrecheckSaidNo(Some(code)) => t!("bots-run-precheck-no", code = *code),
        Reason::PrecheckSaidNo(None) => t!("bots-run-precheck-stopped"),
        Reason::PrecheckDidNotRun(why) => t!("bots-run-precheck-error", why = why.as_str()),
        Reason::ChatDeleted => t!("bots-run-chat-deleted"),
        Reason::ChatStopped => t!("bots-run-chat-stopped"),
        Reason::ChatNotStarted => t!("bots-run-chat-not-started"),
        Reason::ArakunClosed => t!("bots-run-arakun-closed"),
        Reason::PlanNearlyUsed => t!("bots-run-plan-nearly-used"),
        Reason::StrangersFork => t!("bots-run-strangers-fork"),
        Reason::Agent(why) => why.clone().into(),
    }
}

/// How `r` went, when there is more to say than that it ended.
fn run_line(r: &Run) -> Option<String> {
    let mut parts: Vec<SharedString> = Vec::new();
    match r.state {
        State::Running => parts.push(t!(
            "bots-run-running",
            age = model::age(r.started).to_string()
        )),
        State::Failed => parts.push(t!("bots-run-failed")),
        State::Skipped => parts.push(t!("bots-run-skipped")),
        State::Canceled => parts.push(t!("bots-run-canceled")),
        State::Done if r.nothing_new => parts.push(t!("bots-run-nothing-new")),
        State::Done => parts.extend(r.ended.map(|end| {
            let took = crate::ci::duration_label(end.saturating_sub(r.started));
            t!("bots-run-done", took = took)
        })),
    }
    if let Some(why) = &r.reason {
        parts.push(reason_text(why));
    }
    if r.late {
        parts.push(t!("bots-run-late"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// A line of small text in line with the rows.
fn note(words: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
    small_note(words, color).px(ui::sp(6.))
}

/// The name over a box's words.
fn strong(words: impl Into<SharedString>) -> gpui::Div {
    div()
        .ty(Type::Body)
        .font_weight(FontWeight::SEMIBOLD)
        .child(words.into())
}

impl Shell {
    /// The Automations tab: what didn't work, what is on, what is off, and
    /// what ran.
    pub(super) fn render_bot_automations(&self, l: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let (bot, all) = (&l.bot, &l.automations);
        let now = unix_now();
        let mut parts: Vec<AnyElement> = Vec::new();
        let mut warnings = div().flex().flex_col().gap(ui::sp(6.));
        let mut warns = false;
        if !bot.active {
            warns = true;
            warnings = warnings.child(note(
                t!("bots-auto-bot-off", bot = bot.name.as_str()),
                theme::attention().into(),
            ));
        }
        // The reason starts with the place it is about, which may be another
        // bot's.
        let listens_there = |why: &String| {
            Source::wanted(&all.list, &bot.repo_names())
                .iter()
                .any(|s| why.starts_with(&format!("{}: ", s.key())))
        };
        let unread = self.bot_watch.github_problem.clone();
        if let Some(why) = unread.filter(|why| bot.active && listens_there(why)) {
            warns = true;
            warnings = warnings.child(ask_box(
                theme::error().into(),
                div()
                    .child(strong(t!("bots-auto-github-unread")))
                    .child(small_note(why, theme::text_subtle()))
                    .child(
                        div().flex().pt(ui::sp(4.)).child(
                            ui::button(
                                "bot-auto-github",
                                t!("bots-auto-open-github"),
                                ButtonKind::Outline,
                                true,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    let _ = this.run_action(
                                        crate::actions::Act::OpenGitHub,
                                        crate::actions::Caller::Person,
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                    ),
            ));
        }
        let linear = self.bot_watch.linear_problem.clone();
        if let Some(why) = linear.filter(|_| crate::bots::linear::wanted(bot, &all.list)) {
            warns = true;
            warnings = warnings.child(ask_box(
                theme::error().into(),
                div()
                    .child(strong(t!("bots-auto-linear-unread")))
                    .child(small_note(why, theme::text_subtle())),
            ));
        }
        if warns {
            parts.push(warnings.into_any_element());
        }

        let failures: Vec<_> = all.failures().collect();
        if !failures.is_empty() {
            let mut failed = part().child(part_head(t!("bots-auto-didnt-work"), failures.len()));
            for (a, r) in failures {
                failed = failed.child(self.render_automation_failure(l, a, r, now, cx));
            }
            parts.push(failed.into_any_element());
        }

        let (on, off): (Vec<&Automation>, Vec<&Automation>) =
            all.list.iter().partition(|a| a.enabled);
        let id = bot.id.clone();
        let new = ui::button_with(
            "bot-auto-new",
            Some("add01"),
            t!("bots-chats-new"),
            ButtonKind::Outline,
            true,
        )
        .aria_label(t!("bots-auto-new"))
        // action: none, the same as `arakun bot automation create`.
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_automation_form(&id, None, window, cx);
        }));
        let mut list = part().child(part_head(t!("bots-auto-on"), on.len()).child(new));
        if on.is_empty() {
            list = list.child(note(
                t!("bots-auto-empty", bot = bot.name.as_str()),
                theme::text_subtle(),
            ));
        }
        for a in on {
            list = list.child(self.render_automation_row(l, a, now, cx));
        }
        parts.push(
            list.when(!bot.active, |d| d.opacity(0.55))
                .into_any_element(),
        );
        if !off.is_empty() {
            let mut list = part().child(part_head(t!("bots-auto-off-group"), off.len()));
            for a in off {
                list = list.child(self.render_automation_row(l, a, now, cx));
            }
            parts.push(list.opacity(0.7).into_any_element());
        }
        parts.extend(self.render_bot_history(l, now, cx));
        divided(parts)
    }

    /// One that failed the last time it ran: why, and the way to run it again
    /// or see what happened.
    fn render_automation_failure(
        &self,
        l: &Listed,
        a: &Automation,
        r: &Run,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = a.id;
        let (open_in, run_in) = (l.bot.id.clone(), l.bot.id.clone());
        let dir = store::dir(&store::root(), &l.bot.id);
        let mut why = vec![schedule::when(r.started, now)];
        why.extend(r.reason.as_ref().map(|r| reason_text(r).to_string()));
        let ran_in = r.session.clone().filter(|id| {
            self.find_env(&dir)
                .is_some_and(|e| e.session_index(id).is_some())
        });
        let mut buttons = div().flex().gap(ui::sp(6.)).pt(ui::sp(4.)).child(
            ui::button(
                ("bot-auto-again", n as usize),
                t!("bots-first-again"),
                ButtonKind::Primary,
                l.bot.active,
            )
            // action: none, the same as `arakun bot automation run`.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_bot_automation_now(&run_in, n, window, cx);
            })),
        );
        if let Some(chat) = ran_in {
            let act = crate::actions::Act::OpenSession {
                env: dir,
                id: chat.into(),
            };
            buttons = buttons.child(
                ui::button(
                    ("bot-auto-see", n as usize),
                    t!("bots-auto-see"),
                    ButtonKind::Outline,
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let _ = this.run_action(
                        act.clone(),
                        crate::actions::Caller::Person,
                        None,
                        window,
                        cx,
                    );
                })),
            );
        }
        ask_box(
            theme::error().into(),
            div()
                .child(
                    strong(a.name.clone())
                        .id(("bot-auto-failed", n as usize))
                        .map(|d| ui::labelled(d, gpui::Role::Button, a.name.clone()))
                        .map(ui::focusable)
                        .cursor_pointer()
                        .hover(|d| d.text_color(theme::text_muted()))
                        // action: none, opens the automation in this panel.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.bot_panel.open = Some((open_in.clone(), Opened::Automation(n)));
                            cx.notify();
                        })),
                )
                .child(small_note(why.join(" · "), theme::text_subtle()).line_clamp(4))
                .child(buttons),
        )
    }

    /// The latest runs of every automation, with how many ran today: what the
    /// bot did on its own shows without opening one.
    fn render_bot_history(
        &self,
        l: &Listed,
        now: u64,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (bot, all) = (&l.bot, &l.automations);
        if all.runs.is_empty() {
            return None;
        }
        let dir = store::dir(&store::root(), &bot.id);
        let today = all.runs_since(day_start(now));
        let full = bot.max_runs_a_day.is_some_and(|m| today >= usize::from(m));
        let count = match bot.max_runs_a_day {
            Some(max) => t!("bots-auto-runs-today-of", count = today, max = max),
            None => t!("bots-auto-runs-today", count = today),
        };
        let color = if full {
            theme::attention().into()
        } else {
            theme::text_faint()
        };
        let mut col = part()
            .child(part_head(t!("bots-auto-runs"), 0).child(small_note(count, color).flex_none()));
        if full {
            col = col.child(note(t!("bots-auto-limit-reached"), color));
        } else if bot.active
            && all.list.iter().any(|a| a.enabled)
            && super::bot_runs::plan_nearly_used(bot)
        {
            col = col.child(note(
                t!("bots-auto-plan-nearly-used"),
                theme::attention().into(),
            ));
        }
        let every = self.bot_panel.all_runs;
        let shown = if every { RUNS_SHOWN } else { LATEST_RUNS };
        let mut runs = div().flex().flex_col().px(ui::sp(6.));
        for r in all.runs.iter().rev().take(shown) {
            runs = runs.child(self.render_automation_run(&bot.id, &dir, r, true, now, cx));
        }
        col = col.child(runs);
        if all.runs.len() > LATEST_RUNS {
            let label = if every {
                t!("bots-auto-show-fewer")
            } else {
                t!("bots-auto-show-more")
            };
            col = col.child(
                div().flex().child(
                    ui::button("bot-runs-all", label, ButtonKind::Ghost, true)
                        // action: none, shows more of this panel's list.
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.bot_panel.all_runs = !this.bot_panel.all_runs;
                            cx.notify();
                        })),
                ),
            );
        }
        Some(col.into_any_element())
    }

    fn render_automation_row(
        &self,
        l: &Listed,
        a: &Automation,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mark = mark(a, &l.automations);
        let mut when = when_line(a, now);
        let late = l
            .automations
            .runs_of(a.id)
            .next()
            .is_some_and(|r| r.late && r.started >= day_start(now));
        if late {
            when = format!("{when} · {}", t!("bots-run-late"));
        }
        let lead = match mark {
            Mark::Running | Mark::Next => {
                super::rail::status_dot(crate::model::Status::Working).into_any_element()
            }
            _ => ui::icon(if a.on.is_empty() { "clock01" } else { "flash" }, 12.)
                .text_color(theme::text_faint())
                .into_any_element(),
        };
        let (n, open_in, run_in) = (a.id, l.bot.id.clone(), l.bot.id.clone());
        div()
            .flex()
            .items_center()
            .gap(ui::sp(4.))
            .rounded(ui::rad(8.))
            .hover(|d| d.bg(theme::fill_hover()))
            .child(
                panel_row(
                    ("bot-auto", n as usize),
                    lead,
                    a.name.clone().into(),
                    mark.label(),
                    Some(when.into()),
                )
                .flex_1()
                .min_w_0()
                // action: none, opens the automation in this panel.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bot_panel.open = Some((open_in.clone(), Opened::Automation(n)));
                    cx.notify();
                })),
            )
            .when(
                l.bot.active && !matches!(mark, Mark::Running | Mark::Next),
                |d| {
                    d.child(
                        ui::icon_button(
                            ("bot-auto-run", n as usize),
                            "play",
                            12.,
                            t!("automations-run-name-now", name = a.name.as_str()),
                        )
                        // action: none, the same as `arakun bot automation run`.
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.run_bot_automation_now(&run_in, n, window, cx);
                            },
                        )),
                    )
                },
            )
            .into_any_element()
    }

    /// One automation, in place of the list: what it does, when, and how its
    /// runs went.
    pub(super) fn render_bot_automation(
        &self,
        l: &Listed,
        a: &Automation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (bot, n, now) = (&l.bot, a.id, unix_now());
        let ids = || bot.id.clone();
        let (on_switch, on_run, on_edit, on_delete) = (ids(), ids(), ids(), ids());
        let state = mark(a, &l.automations);
        let can_run = bot.active && !matches!(state, Mark::Running | Mark::Next);
        let mut col = div()
            .flex()
            .flex_col()
            .px(ui::sp(4.))
            .child(self.render_bot_back(None, cx))
            .child(
                div()
                    .mt(ui::sp(4.))
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Body)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(a.name.clone()),
                    )
                    .child(
                        div()
                            .id(("bot-auto-switch", n as usize))
                            .map(|d| {
                                let name = t!("bots-auto-switch", name = a.name.as_str());
                                ui::as_switch(d, name, a.enabled)
                            })
                            .map(ui::focusable)
                            .rounded_full()
                            .cursor_pointer()
                            .child(ui::switch(a.enabled))
                            // action: none, the same as `arakun bot automation on` and `off`.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_bot_automation(&on_switch, n, cx, |a| {
                                    a.enabled = !a.enabled;
                                });
                            })),
                    ),
            )
            .child(
                div()
                    .mt(ui::sp(12.))
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .child(
                        ui::button(
                            "bot-auto-run-now",
                            if state == Mark::Next {
                                t!("bots-auto-starting")
                            } else {
                                t!("automations-run-now")
                            },
                            ButtonKind::Primary,
                            can_run,
                        )
                        // action: none, the same as `arakun bot automation run`.
                        .when(can_run, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                this.run_bot_automation_now(&on_run, n, window, cx);
                            }))
                        }),
                    )
                    .child(
                        ui::button(
                            "bot-auto-edit",
                            t!("bots-auto-edit"),
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, the same as `arakun bot automation update`.
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_automation_form(&on_edit, Some(n), window, cx);
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        // An icon: with the two words before it, a third does not
                        // fit the panel in every language.
                        ui::icon_button(
                            "bot-auto-delete",
                            "delete02",
                            14.,
                            t!("bots-auto-delete-name", name = a.name.as_str()),
                        )
                        // action: none, the same as `arakun bot automation delete`.
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.confirm_delete_automation(&on_delete, n, window, cx);
                            },
                        )),
                    ),
            );
        if !bot.active {
            col = col.child(small_note(
                t!("bots-auto-bot-off", bot = bot.name.as_str()),
                theme::text_subtle(),
            ));
        }
        col = col.child(section(t!("bots-auto-when")));
        if let Some(s) = &a.schedule {
            col = col.child(text(s.describe()));
        }
        for (events, filters) in events_by_filters(&a.on) {
            col = col
                .child(text(events))
                .child(small_note(filters, theme::text_subtle()));
        }
        if let Some(by) = a.by {
            let when = schedule::when(by, now);
            col = col.child(text(if a.on.is_empty() {
                t!("bots-auto-once", when = when)
            } else {
                t!("bots-auto-or-by", when = when)
            }));
        }
        if let Some(next) = a.next_run(now).filter(|_| !a.once && bot.active) {
            let when = schedule::when(next, now);
            col = col.child(small_note(
                t!("bots-auto-next-run", when = when),
                theme::text_subtle(),
            ));
        }
        col = col
            .child(section(t!("bots-auto-what")))
            .child(text(a.prompt.clone()))
            .child(section(t!("bots-auto-runs-in")))
            .child(text(runs_in_label(a.runs_in)));
        if let Some(command) = &a.precheck {
            col = col.child(section(t!("bots-auto-precheck"))).child(
                div()
                    .ty(Type::Mono)
                    .text_color(theme::text_muted())
                    .child(command.clone()),
            );
        }
        col = col.child(section(t!("bots-auto-runs")));
        let dir = store::dir(&store::root(), &bot.id);
        let mut runs = l.automations.runs_of(n).take(RUNS_SHOWN).peekable();
        if runs.peek().is_none() {
            return col
                .child(small_note(t!("bots-auto-no-runs"), theme::text_subtle()))
                .into_any_element();
        }
        for r in runs {
            col = col.child(self.render_automation_run(&bot.id, &dir, r, false, now, cx));
        }
        col.into_any_element()
    }

    /// One run, with its automation's name when `named`; a click opens the
    /// chat it ran in, while that is there.
    fn render_automation_run(
        &self,
        bot: &str,
        dir: &Path,
        r: &Run,
        named: bool,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (mut title, mut line) = (run_title(r), run_line(r));
        if named {
            let started = std::mem::replace(&mut title, r.name.clone().into());
            line = Some(match line {
                Some(line) => format!("{started} · {line}"),
                None => started.to_string(),
            });
        }
        let running = r.state == State::Running;
        let when = schedule::when(r.started, now);
        let name: Vec<&str> = [title.as_ref()]
            .into_iter()
            .chain(line.as_deref())
            .chain([when.as_str()])
            .collect();
        let name = name.join(", ");
        let chat = r.session.clone().filter(|id| {
            self.find_env(dir)
                .is_some_and(|e| e.session_index(id).is_some())
        });
        let color = match r.state {
            State::Running => theme::working(),
            State::Failed => theme::error().into(),
            _ => theme::text_faint(),
        };
        let (bot, run) = (bot.to_string(), r.id);
        let words = div()
            .id(("bot-run", r.id as usize))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            // Its hover reaches past the text, which lines up with the rest.
            .mx(px(-4.))
            .px(ui::sp(4.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(div().flex_none().size(px(8.)).rounded_full().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Body)
                            .child(title),
                    )
                    .when(!running, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(when.clone()),
                        )
                    }),
            )
            .when_some(line, |d, line| {
                d.child(
                    div()
                        .pl(ui::sp(16.))
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(line),
                )
            });
        let words = match chat {
            Some(chat) => {
                let act = crate::actions::Act::OpenSession {
                    env: dir.to_path_buf(),
                    id: chat.into(),
                };
                words
                    .map(|d| ui::labelled(d, gpui::Role::Button, name))
                    .map(ui::focusable)
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::fill_hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = this.run_action(
                            act.clone(),
                            crate::actions::Caller::Person,
                            None,
                            window,
                            cx,
                        );
                    }))
            }
            None => words.map(|d| ui::labelled(d, gpui::Role::ListItem, name)),
        };
        div()
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .child(words)
            .when(running, |d| {
                d.child(
                    ui::button(
                        ("bot-run-cancel", run as usize),
                        t!("dialog-cancel"),
                        ButtonKind::Outline,
                        !r.cancel,
                    )
                    // action: none, the same as `arakun bot automation cancel`.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        super::bot_runs::edit(&bot, |all| {
                            let going = all
                                .runs
                                .iter_mut()
                                .find(|r| r.id == run && r.state == State::Running);
                            let found = going.map(|r| r.cancel = true).is_some();
                            (found, ())
                        });
                        this.bots_changed(cx);
                        this.run_bot_automations(window, cx);
                    })),
                )
            })
            .into_any_element()
    }

    /// Changes one automation on disk and shows it at once.
    fn edit_bot_automation(
        &mut self,
        bot: &str,
        n: u32,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Automation),
    ) {
        let done = super::bot_runs::edit(bot, |all| {
            let done = all.update(n, unix_now(), f);
            (done.is_ok(), done)
        });
        if let Some(Err(e)) = done {
            eprintln!("arakun: bot {bot}: {e}");
        }
        self.bots_changed(cx);
    }

    fn run_bot_automation_now(
        &mut self,
        bot: &str,
        n: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_bot_automation(bot, n, cx, |a| a.run_now = true);
        // Not at the next look, seconds from now.
        self.run_bot_automations(window, cx);
    }

    fn confirm_delete_automation(
        &mut self,
        bot: &str,
        n: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .bots
            .iter()
            .find(|l| l.bot.id == bot)
            .and_then(|l| l.automations.get(n))
            .map(|a| a.name.clone())
        else {
            return;
        };
        let bot = bot.to_string();
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(
                t!("bots-auto-delete-title", name = name),
                t!("bots-auto-delete-body"),
                t!("automations-delete"),
                true,
                move || {
                    store::automations(&store::root(), &bot)
                        .edit(|all| (all.remove(n).is_some(), ()))?;
                    Ok(())
                },
                window,
                cx,
            )
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, _: &GitDialogEvent, window, cx| {
                this.bots_changed(cx);
                this.close_modal(window, cx);
            },
        );
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }
}

pub(super) fn runs_in_label(r: RunsIn) -> SharedString {
    match r {
        RunsIn::Home => t!("bots-home-chat"),
        RunsIn::New => t!("bots-auto-new-chat-each"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::cron::Cron;

    /// 2026-12-23 10:07, local time.
    fn now() -> u64 {
        crate::platform::from_local(2026, 11, 23, 10, 7).unwrap()
    }

    fn on(name: &str, rules: &[&str]) -> Automation {
        let mut a = Automation::new(name, "do it", now());
        a.on = rules.iter().map(|r| Trigger::parse(r).unwrap()).collect();
        a
    }

    fn with(list: Vec<Automation>) -> Automations {
        let mut all = Automations::default();
        for a in list {
            all.add(a, now()).unwrap();
        }
        all
    }

    fn ran(all: &mut Automations, automation: u32, state: State) {
        all.last_run += 1;
        all.runs.push(Run {
            id: all.last_run,
            automation,
            name: String::new(),
            why: Why::Schedule,
            about: None,
            started: now(),
            ended: None,
            state,
            reason: None,
            session: None,
            cancel: false,
            late: false,
            nothing_new: false,
        });
    }

    #[test]
    fn a_row_says_when_it_runs() {
        let mut a = on("CI", &["ci_failed in=a/b"]);
        assert_eq!(when_line(&a, now()), "Checks failed · a/b");
        a.schedule = Some(Cron::parse("0 9 * * 1-5").unwrap());
        assert_eq!(
            when_line(&a, now()),
            "Weekdays at 09:00 · Checks failed · a/b"
        );
        let two = on("Two", &["ci_failed in=a/b", "comment in=c/d"]);
        assert_eq!(when_line(&two, now()), "Checks failed and 1 more");
        let mut wait = on(
            "Watch",
            &["ci_failed subject=a/b#7", "comment subject=a/b#7"],
        );
        wait.once = true;
        wait.by = Some(now() + 3600);
        assert_eq!(
            when_line(&wait, now()),
            "Once: the first news · a/b#7, or by today 11:07"
        );
        wait.on.clear();
        assert_eq!(when_line(&wait, now()), "Once: today 11:07");
    }

    #[test]
    fn events_narrowed_alike_are_told_together() {
        let a = on(
            "a",
            &[
                "ci_failed in=a/b",
                "comment",
                "review in=a/b label=bug",
                "ci_passed in=a/b",
            ],
        );
        assert_eq!(
            events_by_filters(&a.on),
            [
                ("Checks failed, Checks passed", "in a/b"),
                ("Comment", "in everything you take part in"),
                ("Review", "in a/b · with the label bug"),
            ]
            .map(|(e, f)| (e.to_string(), f.to_string()))
        );
    }

    #[test]
    fn a_failure_shows_until_the_next_run() {
        let mut all = with(vec![on("a", &["comment"])]);
        assert_eq!(mark(&all.list[0], &all), Mark::Idle);
        ran(&mut all, 1, State::Failed);
        assert_eq!(mark(&all.list[0], &all), Mark::Failed);
        ran(&mut all, 1, State::Running);
        assert_eq!(mark(&all.list[0], &all), Mark::Running);
        all.finish(2, State::Done, None, now());
        assert_eq!(mark(&all.list[0], &all), Mark::Idle);
    }

    #[test]
    fn a_run_says_what_started_it_and_how_it_went() {
        let mut all = with(vec![on("a", &["comment"])]);
        ran(&mut all, 1, State::Failed);
        let r = &mut all.runs[0];
        r.why = Why::Event;
        r.about = Some("a/b#41 ci_failed".into());
        r.reason = Some(Reason::ArakunClosed);
        assert_eq!(run_title(r), "Checks failed · a/b#41");
        assert_eq!(
            run_line(r).unwrap(),
            "Failed · Arakun closed before it finished"
        );
        r.about = Some("something else".into());
        assert_eq!(run_title(r), t!("bots-run-event"));
        r.state = State::Done;
        r.reason = None;
        assert_eq!(run_line(r), None);
        r.nothing_new = true;
        assert_eq!(run_line(r).unwrap(), "Nothing new");
    }
}
