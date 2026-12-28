//! The Automations dialog: a project's automations, and those of no project.
//! It edits the simple ones, a command or a prompt by hand or on a schedule,
//! and shows the rest as they are.

use crate::ui::{Type, Typography as _};
use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::agent::AgentKind;
use crate::automation::{Automation, Entry, Place, Run, RunState, RunsIn, Step, Trigger};
use crate::input::{InputEvent, TextInput};
use crate::l10n::Text;
use crate::model::unix_now;
use crate::schedule::{self, Schedule};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, icon, icon_button};

pub enum AutomationsEvent {
    /// A new one when its id is 0.
    Save(Box<Automation>),
    Delete(u64),
    Run(u64),
    SetOn(u64, bool),
    /// Show the session its last run started.
    OpenSession(SharedString),
    Dismissed,
}

/// An automation in the list, with its last run.
#[derive(Clone)]
pub struct Row {
    pub entry: Entry,
    pub last: Option<Run>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Every {
    Manual,
    Hourly,
    Daily,
    Weekdays,
    Weekly,
}

struct Template {
    name: Text,
    agent: Option<AgentKind>,
    /// The prompt or command it runs.
    body: &'static str,
    schedule: Schedule,
}

const TEMPLATES: &[Template] = &[
    Template {
        name: Text::Key("automations-template-bugs"),
        agent: Some(AgentKind::Droid),
        // l10n: a prompt to an agent.
        body: "Review the git history of the last day in this repo for high-severity correctness bugs \
               (crashes, data loss, security holes, broken error handling). Report each finding with the \
               file, the commit and a suggested fix. Do not change any code.",
        schedule: Schedule::Weekdays { hour: 9, minute: 0 },
    },
    Template {
        name: Text::Key("automations-template-changelog"),
        agent: Some(AgentKind::Droid),
        // l10n: a prompt to an agent.
        body: "Write a concise changelog of this repo covering the commits of the last 7 days, grouped into \
               features, fixes and internal changes. Show it here; do not commit anything.",
        schedule: Schedule::Weekly {
            day: 5,
            hour: 16,
            minute: 0,
        },
    },
    Template {
        name: Text::Key("automations-template-audit"),
        agent: Some(AgentKind::Claude),
        // l10n: a prompt to an agent.
        body: "Audit this repo's dependencies: list outdated or vulnerable packages, what upgrading each one \
               would involve, and which upgrades are safe to do now. Do not change any files.",
        schedule: Schedule::Weekly {
            day: 1,
            hour: 10,
            minute: 0,
        },
    },
    Template {
        name: Text::Key("automations-template-tests"),
        agent: None,
        body: "cargo test", // l10n: a shell command.
        schedule: Schedule::Manual,
    },
];

pub struct AutomationsDialog {
    project: SharedString,
    path: PathBuf,
    rows: Vec<Row>,
    /// The environments it can run in besides the main checkout.
    envs: Vec<(PathBuf, SharedString)>,
    /// The automation in the editor as it was; one without an id is new.
    /// `None` shows the list.
    editing: Option<Box<Automation>>,
    name: Entity<TextInput>,
    body: Entity<TextInput>,
    time: Entity<TextInput>,
    agent: Option<AgentKind>,
    every: Every,
    day: u8,
    env: Option<PathBuf>,
    error: Option<SharedString>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<AutomationsEvent> for AutomationsDialog {}

impl AutomationsDialog {
    pub fn new(
        project: SharedString,
        path: PathBuf,
        rows: Vec<Row>,
        envs: Vec<(PathBuf, SharedString)>,
        create: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new(t!("automations-name-placeholder"), cx));
        let body = cx.new(|cx| TextInput::new(t!("automations-prompt-placeholder"), cx));
        let time = cx.new(|cx| TextInput::new("09:00", cx).mono());
        let mut subs = Vec::new();
        for input in [&name, &body, &time] {
            subs.push(cx.subscribe_in(
                input,
                window,
                |this: &mut Self, _, ev, window, cx| match ev {
                    InputEvent::Submit => this.submit(window, cx),
                    InputEvent::Cancel => this.back(window, cx),
                    InputEvent::Changed => {
                        this.error = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ));
        }
        let focus = cx.focus_handle();
        let mut this = Self {
            project,
            path,
            rows,
            envs,
            editing: None,
            name,
            body,
            time,
            agent: Some(AgentKind::Droid),
            every: Every::Manual,
            day: 1,
            env: None,
            error: None,
            focus,
            _subs: subs,
        };
        if create {
            this.edit(None, window, cx);
        } else {
            window.focus(&this.focus, cx);
        }
        this
    }

    pub fn project_path(&self) -> &Path {
        &self.path
    }

    pub fn set_rows(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.rows = rows;
        cx.notify();
    }

    /// Opens the editor on automation `id`, or on a new one.
    fn edit(&mut self, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let old = id.and_then(|id| {
            let row = self.rows.iter().find(|r| r.entry.automation.id == id)?;
            Some(row.entry.automation.clone())
        });
        let old = old.unwrap_or_else(|| Automation {
            project: Some(self.path.clone()),
            ..Default::default()
        });
        let (agent, body) = match old.steps.first() {
            Some(Step::Agent { prompt, agent, .. }) => (
                Some(
                    agent
                        .as_deref()
                        .map_or(AgentKind::Claude, AgentKind::from_id),
                ),
                prompt.clone(),
            ),
            Some(Step::Run { command }) => (None, command.clone()),
            _ => (Some(AgentKind::Droid), String::new()),
        };
        let schedule = match old.trigger {
            Trigger::Schedule(schedule) => schedule,
            _ => Schedule::Manual,
        };
        self.env = match &old.runs_in {
            RunsIn::Environment(path) => Some(path.clone()),
            _ => None,
        };
        self.error = None;
        self.load(&old.name, agent, &body, schedule, cx);
        self.editing = Some(Box::new(old));
        window.focus(&self.name.focus_handle(cx), cx);
        cx.notify();
    }

    fn load(
        &mut self,
        name: &str,
        agent: Option<AgentKind>,
        body: &str,
        schedule: Schedule,
        cx: &mut Context<Self>,
    ) {
        self.name
            .update(cx, |i, cx| i.set_text(name.to_string(), cx));
        self.body
            .update(cx, |i, cx| i.set_text(body.to_string(), cx));
        self.agent = agent;
        let (every, time) = match schedule {
            Schedule::Manual => (Every::Manual, "09:00".to_string()),
            Schedule::Hourly { minute } => (Every::Hourly, format!("{minute:02}")),
            Schedule::Daily { hour, minute } => (Every::Daily, format!("{hour:02}:{minute:02}")),
            Schedule::Weekdays { hour, minute } => {
                (Every::Weekdays, format!("{hour:02}:{minute:02}"))
            }
            Schedule::Weekly { day, hour, minute } => {
                self.day = day;
                (Every::Weekly, format!("{hour:02}:{minute:02}"))
            }
            // This dialog makes none of these, so none reach it.
            Schedule::Minutes { .. }
            | Schedule::Hours { .. }
            | Schedule::Days { .. }
            | Schedule::Monthly { .. } => (Every::Manual, "09:00".to_string()),
        };
        self.every = every;
        self.time.update(cx, |i, cx| i.set_text(time, cx));
    }

    fn set_every(&mut self, every: Every, cx: &mut Context<Self>) {
        // Hourly takes a minute, the rest a time of day: keep the field sensible.
        let text = self.time.read(cx).text().to_string();
        let fixed = match (self.every == Every::Hourly, every == Every::Hourly) {
            (false, true) => {
                Some(schedule::parse_time(&text).map_or("00".into(), |(_, m)| format!("{m:02}")))
            }
            (true, false) => Some("09:00".to_string()),
            _ => None,
        };
        if let Some(t) = fixed {
            self.time.update(cx, |i, cx| i.set_text(t, cx));
        }
        self.every = every;
        self.error = None;
        cx.notify();
    }

    /// The schedule as typed, or why it is not valid.
    fn schedule(&self, cx: &App) -> Result<Schedule, SharedString> {
        let text = self
            .time
            .read(cx)
            .text()
            .trim()
            .trim_start_matches(':')
            .to_string();
        let time = || schedule::parse_time(&text).ok_or_else(|| t!("automations-time-invalid"));
        Ok(match self.every {
            Every::Manual => Schedule::Manual,
            Every::Hourly => match text.parse::<u8>() {
                Ok(minute) if minute < 60 => Schedule::Hourly { minute },
                _ => return Err(t!("automations-minute-invalid")),
            },
            Every::Daily => {
                let (hour, minute) = time()?;
                Schedule::Daily { hour, minute }
            }
            Every::Weekdays => {
                let (hour, minute) = time()?;
                Schedule::Weekdays { hour, minute }
            }
            Every::Weekly => {
                let (hour, minute) = time()?;
                Schedule::Weekly {
                    day: self.day,
                    hour,
                    minute,
                }
            }
        })
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = &self.editing else {
            return;
        };
        let name = self.name.read(cx).text().trim().to_string();
        let body = self.body.read(cx).text().trim().to_string();
        if name.is_empty() || body.is_empty() {
            self.error = Some(t!("automations-name-body-needed"));
            cx.notify();
            return;
        }
        let schedule = match self.schedule(cx) {
            Ok(s) => s,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        let edited = edited(old, name, body, self.agent, schedule, self.env.clone());
        if let Err(why) = edited.validate() {
            self.error = Some(why.describe().into());
            cx.notify();
            return;
        }
        cx.emit(AutomationsEvent::Save(Box::new(edited)));
        self.editing = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        } else {
            cx.emit(AutomationsEvent::Dismissed);
        }
    }

    /// What the caption under a name says: when it runs, where, and how its
    /// last run went.
    fn facts(&self, row: &Row, now: u64) -> Vec<String> {
        let (e, a) = (&row.entry, &row.entry.automation);
        let mut facts = vec![a.trigger.describe()];
        if !can_edit(a) {
            facts.extend(a.steps.iter().map(Step::describe).reduce(|first, next| {
                t!("automations-rule-then", first = first, next = next).to_string()
            }));
        }
        if let RunsIn::Environment(path) = &a.runs_in
            && let Some((_, name)) = self.envs.iter().find(|(p, _)| p == path)
        {
            facts.push(t!("automations-in-env", env = name.as_ref()).to_string());
        }
        let waits = !matches!(a.trigger, Trigger::ByHand);
        if !a.on && waits {
            facts.push(t!("automations-paused").to_string());
        } else if matches!(a.trigger, Trigger::At { .. }) {
            // The trigger above already says the moment.
        } else if let Some(next) = e.next() {
            facts.push(t!("automations-next", when = schedule::when(next, now)).to_string());
        } else if !e.memory.note.is_empty() {
            facts.push(e.memory.note.clone());
        }
        if let Some(ends) = a.ends.filter(|_| a.on) {
            facts
                .push(t!("automations-rule-expires", when = schedule::when(ends, now)).to_string());
        }
        if let Some(run) = &row.last {
            let when = schedule::when(run.started, now);
            facts.push(t!("automations-last", when = when).to_string());
            facts.push(how_it_went(&run.state));
        }
        facts
    }

    fn render_row(&self, i: usize, row: &Row, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let a = &row.entry.automation;
        let id = a.id;
        let agent = a.steps.iter().find_map(|s| match s {
            Step::Agent { agent, .. } => Some(agent.as_deref().and_then(AgentKind::parse)),
            _ => None,
        });
        let lead: AnyElement = match agent {
            Some(Some(agent)) if can_edit(a) => agent.icon(16.),
            _ if can_edit(a) => icon("flash", 16.)
                .text_color(theme::text_subtle())
                .into_any_element(),
            _ => icon(a.trigger.icon(), 16.)
                .text_color(theme::text_subtle())
                .into_any_element(),
        };
        let session = row
            .last
            .iter()
            .flat_map(|run| &run.steps)
            .rev()
            .find_map(|s| s.session.clone());
        let on = a.on;
        let waits = !matches!(a.trigger, Trigger::ByHand);
        // By hand there is no pull request to merge.
        let merges = a.steps.iter().any(|s| matches!(s, Step::Merge { .. }));
        div()
            .id(("auto-row", i))
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS))
            .hover(|s| s.bg(theme::fill_hover()))
            .child(
                div()
                    .flex_none()
                    .w(px(18.))
                    .flex()
                    .justify_center()
                    .child(lead),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(2.))
                    .child(div().ty(Type::Body).truncate().child(a.name.clone()))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .truncate()
                            .child(self.facts(row, now).join(" · ")),
                    ),
            )
            .when_some(session, |d, session| {
                let session: SharedString = session.into();
                d.child(
                    ui::button(
                        ("auto-last", i),
                        t!("automations-last-run"),
                        ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AutomationsEvent::OpenSession(session.clone()))
                    })),
                )
            })
            .when(!merges, |d| {
                d.child(
                    icon_button(("auto-run", i), "play", 14., t!("automations-run-now"))
                        .aria_label(t!("automations-run-name-now", name = a.name.as_str()))
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(AutomationsEvent::Run(id))),
                        ),
                )
            })
            .when(can_edit(a), |d| {
                d.child(
                    icon_button(
                        ("auto-edit", i),
                        "pencil-edit02",
                        14.,
                        t!("automations-edit"),
                    )
                    .aria_label(t!("automations-edit-name", name = a.name.as_str()))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.edit(Some(id), window, cx)),
                    ),
                )
            })
            .child(
                icon_button(
                    ("auto-delete", i),
                    "delete02",
                    14.,
                    t!("automations-delete"),
                )
                .aria_label(t!("automations-delete-name", name = a.name.as_str()))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(AutomationsEvent::Delete(id)))),
            )
            .when(waits, |d| {
                d.child(
                    div()
                        .id(("auto-enabled", i))
                        .map(|d| {
                            ui::as_switch(
                                d,
                                t!("automations-scheduled-switch", name = a.name.as_str()),
                                on,
                            )
                        })
                        .cursor_pointer()
                        .child(crate::settings_view::switch(on))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(AutomationsEvent::SetOn(id, !on))
                        })),
                )
            })
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let now = unix_now();
        let mut list = div()
            .id("auto-list")
            .flex()
            .flex_col()
            .gap(crate::ui::sp(2.))
            .p(crate::ui::sp(8.))
            .min_h_0()
            .overflow_y_scroll();
        if self.rows.is_empty() {
            list = list.child(ui::empty_state(
                "flash",
                &t!("automations-empty-title"),
                &t!("automations-empty-body"),
                None,
            ));
        }
        for (i, row) in self.rows.iter().enumerate() {
            list = list.child(self.render_row(i, row, now, cx));
        }
        list
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let creating = self.editing.as_ref().is_some_and(|a| a.id == 0);
        let mut body = div()
            .id("auto-editor")
            .flex()
            .flex_col()
            .gap(crate::ui::sp(16.))
            .p(crate::ui::sp(16.))
            .min_h_0()
            .overflow_y_scroll();
        if creating {
            let mut chips = div().flex().flex_wrap().gap(crate::ui::sp(6.));
            for (ti, t) in TEMPLATES.iter().enumerate() {
                chips = chips.child(
                    div()
                        .id(("auto-template", ti))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(ui::CONTROL_H))
                        .px(crate::ui::sp(8.))
                        .rounded(crate::ui::rad(ui::RADIUS))
                        .border_1()
                        .border_color(theme::border())
                        .ty(Type::Label)
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::fill_hover()))
                        .child(match t.agent {
                            Some(agent) => agent.icon(12.),
                            None => icon("flash", 12.)
                                .text_color(theme::text_subtle())
                                .into_any_element(),
                        })
                        .child(t.name.get())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let t = &TEMPLATES[ti];
                            this.load(&t.name.get(), t.agent, t.body, t.schedule, cx);
                            this.error = None;
                            cx.notify();
                        })),
                );
            }
            body = body.child(field(&t!("automations-field-template"), chips));
        }
        body = body
            .child(field(
                &t!("automations-field-name"),
                field_box().child(self.name.clone()),
            ))
            .child(field(
                &t!("automations-field-runs"),
                segmented(
                    "auto-kind",
                    &[
                        (true, t!("automations-kind-prompt")),
                        (false, t!("automations-kind-command")),
                    ],
                    self.agent.is_some(),
                    cx,
                    |this, agent, cx| {
                        this.agent = agent.then_some(this.agent.unwrap_or(AgentKind::Droid));
                        cx.notify();
                    },
                ),
            ));
        if let Some(agent) = self.agent {
            body = body.child(field(
                &t!("automations-field-agent"),
                segmented(
                    "auto-agent",
                    &[
                        (AgentKind::Droid, AgentKind::Droid.label().into()),
                        (AgentKind::Claude, AgentKind::Claude.label().into()),
                        (AgentKind::OpenCode, AgentKind::OpenCode.label().into()),
                        (AgentKind::Codex, AgentKind::Codex.label().into()),
                        (AgentKind::Devin, AgentKind::Devin.label().into()),
                        (AgentKind::GrokBuild, AgentKind::GrokBuild.label().into()),
                        (
                            AgentKind::Antigravity,
                            AgentKind::Antigravity.label().into(),
                        ),
                    ],
                    agent,
                    cx,
                    |this, agent, cx| {
                        this.agent = Some(agent);
                        cx.notify();
                    },
                ),
            ));
        }
        body = body.child(field(
            &if self.agent.is_some() {
                t!("automations-field-prompt")
            } else {
                t!("automations-field-command")
            },
            field_box().child(self.body.clone()),
        ));
        if !self.envs.is_empty() {
            let main = (None, t!("automations-main-checkout"));
            let others = self.envs.iter().map(|(p, n)| (Some(p.clone()), n.clone()));
            let options: Vec<(Option<PathBuf>, SharedString)> =
                std::iter::once(main).chain(others).collect();
            let mut row = div().flex().flex_wrap().gap(crate::ui::sp(4.));
            for (oi, (value, label)) in options.into_iter().enumerate() {
                let selected = value == self.env;
                row = row.child(
                    ui::chip(("auto-env", oi), label, selected).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.env = value.clone();
                            cx.notify();
                        },
                    )),
                );
            }
            body = body.child(field(&t!("automations-field-env"), row));
        }
        body = body.child(field(
            &t!("automations-field-schedule"),
            segmented(
                "auto-every",
                &[
                    (Every::Manual, t!("automations-every-manual")),
                    (Every::Hourly, t!("automations-every-hourly")),
                    (Every::Daily, t!("automations-every-daily")),
                    (Every::Weekdays, t!("automations-every-weekdays")),
                    (Every::Weekly, t!("automations-every-weekly")),
                ],
                self.every,
                cx,
                |this, every, cx| this.set_every(every, cx),
            ),
        ));
        if self.every == Every::Weekly {
            let mut days = div().flex().flex_wrap().gap(crate::ui::sp(4.));
            for d in [1u8, 2, 3, 4, 5, 6, 0] {
                days = days.child(
                    ui::chip(
                        ("auto-day", d as usize),
                        &schedule::WEEKDAYS[d as usize][..3],
                        self.day == d,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.day = d;
                        cx.notify();
                    })),
                );
            }
            body = body.child(field(&t!("automations-field-day"), days));
        }
        if self.every != Every::Manual {
            let preview = match self.schedule(cx) {
                Ok(s) => s
                    .next_after(unix_now())
                    .map(|n| {
                        t!("automations-next-run", when = schedule::when(n, unix_now())).to_string()
                    })
                    .unwrap_or_default(),
                Err(e) => e.to_string(),
            };
            body = body.child(field(
                &if self.every == Every::Hourly {
                    t!("automations-field-minute")
                } else {
                    t!("automations-field-time")
                },
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(12.))
                    .child(field_box().w(px(96.)).child(self.time.clone()))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(preview),
                    ),
            ));
            body = body.child(
                div()
                    .ty(Type::Caption)
                    .line_height(px(16.))
                    .text_color(theme::text_faint())
                    .child(t!("automations-schedule-note")),
            );
        }
        body.when_some(self.error.clone(), |d, e| {
            d.child(div().ty(Type::Label).text_color(theme::error()).child(e))
        })
    }
}

fn field(label: &str, content: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(6.))
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_muted())
                .child(label.to_string()),
        )
        .child(content)
}

fn field_box() -> gpui::Div {
    ui::field()
}

fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, SharedString)],
    selected: T,
    cx: &mut Context<AutomationsDialog>,
    on: impl Fn(&mut AutomationsDialog, T, &mut Context<AutomationsDialog>) + Clone + 'static,
) -> gpui::Div {
    let mut row = ui::segmented().self_start();
    for (i, (value, label)) in options.iter().cloned().enumerate() {
        let on = on.clone();
        row = row.child(
            ui::segment((id, i), None, label, value == selected)
                .on_click(cx.listener(move |this, _, _, cx| on(this, value, cx))),
        );
    }
    row
}

impl Focusable for AutomationsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AutomationsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Set when it draws, so a new Language setting reaches an open field.
        self.name.update(cx, |i, cx| {
            i.set_placeholder(t!("automations-name-placeholder"), cx)
        });
        self.body.update(cx, |i, cx| {
            i.set_placeholder(t!("automations-prompt-placeholder"), cx)
        });
        let editing = self.editing.is_some();
        let (title, description): (SharedString, SharedString) = match &self.editing {
            None => (
                t!("automations-title"),
                t!("automations-subtitle", project = self.project.as_ref()),
            ),
            Some(a) if a.id == 0 => (t!("automations-new-title"), self.project.clone()),
            Some(_) => (t!("automations-edit-title"), self.project.clone()),
        };
        let body = if editing {
            self.render_editor(cx)
        } else {
            self.render_list(cx)
        };
        let footer = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(16.))
            .py(crate::ui::sp(12.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .when(editing, |d| {
                d.child(
                    ui::button(
                        "auto-cancel",
                        t!("automations-back"),
                        ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                )
                .child(
                    ui::button(
                        "auto-save",
                        t!("automations-save"),
                        ButtonKind::Primary,
                        true,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                )
            })
            .when(!editing, |d| {
                d.child(
                    ui::button("auto-new", t!("automations-new"), ButtonKind::Primary, true)
                        .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx))),
                )
            });
        ui::modal_panel("automations", 560., title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                // The text fields handle their own Escape (`InputEvent::Cancel`).
                if ev.keystroke.key == "escape" && this.focus.is_focused(window) {
                    this.back(window, cx);
                }
            }))
            .child(ui::modal_header(
                title,
                Some(description),
                ui::close_button("auto-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AutomationsEvent::Dismissed))),
            ))
            .child(body.flex_1().max_h(px(520.)))
            .child(footer)
    }
}

/// Whether the editor has a field for everything `a` does.
fn can_edit(a: &Automation) -> bool {
    let when = matches!(
        a.trigger,
        Trigger::ByHand
            | Trigger::Schedule(
                Schedule::Manual
                    | Schedule::Hourly { .. }
                    | Schedule::Daily { .. }
                    | Schedule::Weekdays { .. }
                    | Schedule::Weekly { .. }
            )
    );
    when && matches!(a.steps[..], [Step::Agent { .. } | Step::Run { .. }])
        && matches!(a.runs_in, RunsIn::Main | RunsIn::Environment(_))
        && a.place == Place::ThisComputer
}

/// `old` with what the editor's fields say; everything else stays.
fn edited(
    old: &Automation,
    name: String,
    body: String,
    agent: Option<AgentKind>,
    schedule: Schedule,
    env: Option<PathBuf>,
) -> Automation {
    let step = match (agent, old.steps.first()) {
        (None, _) => Step::Run { command: body },
        // Its own agent and model stay as they are, also when it named none.
        (Some(kind), Some(Step::Agent { agent, model, .. }))
            if agent
                .as_deref()
                .map_or(AgentKind::Claude, AgentKind::from_id)
                == kind =>
        {
            Step::Agent {
                prompt: body,
                agent: agent.clone(),
                model: model.clone(),
            }
        }
        (Some(kind), _) => Step::Agent {
            prompt: body,
            agent: Some(kind.id().to_string()),
            model: None,
        },
    };
    Automation {
        name,
        trigger: match schedule {
            Schedule::Manual => Trigger::ByHand,
            schedule => Trigger::Schedule(schedule),
        },
        steps: vec![step],
        runs_in: env.map_or(RunsIn::Main, RunsIn::Environment),
        ..old.clone()
    }
}

fn how_it_went(state: &RunState) -> String {
    match state {
        RunState::Queued => t!("automations-run-queued"),
        RunState::Running => t!("automations-rule-running"),
        RunState::WaitingOnYou => t!("automations-run-waits"),
        RunState::Done => t!("automations-rule-done"),
        RunState::Failed(why) => t!("automations-rule-failed", why = why.as_str()),
        RunState::Skipped(why) => t!("automations-run-skipped", why = why.describe()),
        RunState::Stopped => t!("automations-run-stopped"),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{IfRunning, TellMe};

    fn agent(model: Option<&str>) -> Automation {
        Automation {
            id: 7,
            name: "Bugs".into(),
            trigger: Trigger::Schedule(Schedule::Daily { hour: 9, minute: 0 }),
            steps: vec![Step::Agent {
                prompt: "Look".into(),
                agent: Some("codex".into()),
                model: model.map(Into::into),
            }],
            project: Some("/work/app".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_save_keeps_what_the_dialog_does_not_show() {
        let mut old = agent(Some("gpt-5"));
        old.if_running = IfRunning::Wait;
        old.tell_me = TellMe::Always;
        old.ends = Some(5);
        let daily = Schedule::Daily { hour: 9, minute: 0 };
        let (name, prompt) = ("Bugs".to_string(), "Look".to_string());
        let codex = AgentKind::parse("codex");
        let same = edited(&old, name.clone(), prompt.clone(), codex, daily, None);
        assert_eq!(same, old);
        // Another agent has no use for that model.
        let claude = Some(AgentKind::Claude);
        let other = edited(&old, name, prompt, claude, daily, None);
        let Step::Agent { agent, model, .. } = &other.steps[0] else {
            panic!("still an agent");
        };
        assert_eq!((agent.as_deref(), model.as_deref()), (Some("claude"), None));
        assert_eq!(other.tell_me, TellMe::Always);
    }

    #[test]
    fn the_editor_opens_only_what_it_has_fields_for() {
        assert!(can_edit(&agent(None)));
        let with = |change: fn(&mut Automation)| {
            let mut a = agent(None);
            change(&mut a);
            can_edit(&a)
        };
        assert!(with(|a| a.trigger = Trigger::ByHand));
        assert!(with(|a| a.runs_in = RunsIn::Environment("/work/fix".into())));
        assert!(!with(|a| a.trigger = Trigger::At { at: 5 }));
        assert!(!with(
            |a| a.trigger = Trigger::Schedule(Schedule::Minutes { count: 5 })
        ));
        assert!(!with(|a| a.steps.push(Step::Notify {
            text: "Done".into()
        })));
        assert!(!with(|a| a.runs_in = RunsIn::NewEachTime));
        assert!(!with(|a| a.place = Place::Server("nas".into())));
    }
}
