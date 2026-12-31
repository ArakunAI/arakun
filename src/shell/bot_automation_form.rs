//! New automation and Edit automation: what a bot does, when, and in which
//! chat. "Set up in chat" hands it to the bot instead, which asks what is
//! missing.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::Shell;
use super::bot_automations::{event_label, place, runs_in_label};
use crate::bots::automation::{Automation, RunsIn};
use crate::bots::cron::Cron;
use crate::bots::event::{Kind, ME, Trigger, is_repo};
use crate::input::{InputEvent, TextInput};
use crate::model::unix_now;
use crate::schedule::{self, Schedule};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

/// The longest name taken from what it does.
const NAME_FROM_MAX: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Every {
    Never,
    Hourly,
    Daily,
    Weekdays,
    Weekly,
    Cron,
}

/// What the form says, checked as far as it can be without the others.
#[derive(Clone, Debug)]
pub(super) struct Filled {
    name: String,
    prompt: String,
    schedule: Option<Cron>,
    on: Vec<Trigger>,
    runs_in: RunsIn,
}

pub(super) enum FormEvent {
    Save(Filled),
    /// Goes on in the Home Chat, with these words in the composer.
    InChat(String),
    Dismissed,
}

/// What the form holds when what is around it wants to close it.
pub(super) enum Settled {
    /// A new one nothing was written in.
    Empty,
    /// Something is missing or wrong; the form shows what.
    Missing,
    Ready(Filled),
}

pub(super) struct AutomationForm {
    bot_name: String,
    /// The bot's repositories, where its events listen unless it names some.
    own: Vec<String>,
    /// The bot is connected to Linear, so its events are offered too.
    linear: bool,
    /// The field for others shows instead of the bot's.
    other_repos: bool,
    /// "Set up in chat" is offered; a bot not made yet has no chat.
    chat: bool,
    /// Drawn inside another dialog, without a frame or buttons of its own.
    embedded: bool,
    /// The automation being edited; None makes one.
    editing: Option<Automation>,
    what: Entity<TextInput>,
    name: Entity<TextInput>,
    /// A time, or the minute of the hour.
    time: Entity<TextInput>,
    cron: Entity<TextInput>,
    repos: Entity<TextInput>,
    every: Every,
    /// 0 is Sunday.
    day: u8,
    on: Vec<Trigger>,
    /// Its events listen in different repositories, as the bot can set up.
    /// One field cannot say that, so each keeps its own.
    mixed: bool,
    /// Its events are only about what the person opened, or about anyone's.
    /// None: each keeps the authors the bot set up.
    mine: Option<bool>,
    picking: bool,
    /// The hours and minutes show under the time.
    picking_time: bool,
    runs_in: RunsIn,
    /// The names of the bot's other automations.
    taken: Vec<String>,
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<FormEvent> for AutomationForm {}

/// A schedule as the form's fields: how often, the day, and the text of the
/// time or the cron line.
fn as_fields(cron: Option<&Cron>) -> (Every, u8, String) {
    let time = |h: u8, m: u8| format!("{h:02}:{m:02}");
    let Some(cron) = cron else {
        return (Every::Never, 1, "09:00".into());
    };
    match cron.schedule() {
        Some(Schedule::Hourly { minute }) => (Every::Hourly, 1, format!("{minute:02}")),
        Some(Schedule::Daily { hour, minute }) => (Every::Daily, 1, time(hour, minute)),
        Some(Schedule::Weekdays { hour, minute }) => (Every::Weekdays, 1, time(hour, minute)),
        Some(Schedule::Weekly { day, hour, minute }) => (Every::Weekly, day, time(hour, minute)),
        // The form shows any other as its cron line.
        _ => (Every::Cron, 1, "09:00".into()),
    }
}

/// The form's fields as a schedule, or what is wrong with them.
fn read_schedule(
    every: Every,
    day: u8,
    time: &str,
    cron: &str,
) -> Result<Option<Cron>, SharedString> {
    let at = || schedule::parse_time(time.trim()).ok_or_else(|| t!("automations-time-invalid"));
    let schedule = match every {
        Every::Never => return Ok(None),
        Every::Cron => {
            return Cron::parse(cron)
                .map(Some)
                .map_err(|_| t!("bots-auto-cron-invalid"));
        }
        Every::Hourly => match time.trim().trim_start_matches(':').parse::<u8>() {
            Ok(minute) if minute < 60 => Schedule::Hourly { minute },
            _ => return Err(t!("automations-minute-invalid")),
        },
        Every::Daily => {
            let (hour, minute) = at()?;
            Schedule::Daily { hour, minute }
        }
        Every::Weekdays => {
            let (hour, minute) = at()?;
            Schedule::Weekdays { hour, minute }
        }
        Every::Weekly => {
            let (hour, minute) = at()?;
            Schedule::Weekly { day, hour, minute }
        }
    };
    Ok(Cron::from_schedule(schedule))
}

/// A name from the first words of `what`, one that is not in `taken`.
fn name_from(what: &str, taken: &[String]) -> String {
    let mut name = String::new();
    for word in what.lines().next().unwrap_or_default().split_whitespace() {
        let longer = name.chars().count() + 1 + word.chars().count();
        if !name.is_empty() && longer > NAME_FROM_MAX {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(word);
    }
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_FROM_MAX)
        .collect();
    let name = name.trim_end_matches(|c: char| ",.;:".contains(c) || c.is_whitespace());
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if free(name) {
        return name.to_string();
    }
    (2..)
        .map(|i| format!("{name} {i}"))
        .find(|n| free(n))
        .unwrap_or_default()
}

/// The repositories in `text`, split at commas and spaces, or the first that
/// is none.
pub(super) fn read_repos(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split([',', ' ', '\n']).filter(|w| !w.is_empty()) {
        let repo = word
            .trim_start_matches("https://github.com/")
            .trim_end_matches('/')
            .trim_end_matches(".git");
        if !is_repo(repo) {
            return Err(word.to_string());
        }
        if !out.iter().any(|r| r.eq_ignore_ascii_case(repo)) {
            out.push(repo.to_string());
        }
    }
    Ok(out)
}

/// An event that listens in repositories, which the field for them is about.
fn in_repos(t: &Trigger) -> bool {
    t.subject.is_none() && !t.event.is_linear()
}

/// An event the form's "On whose" is about.
fn has_whose(t: &Trigger) -> bool {
    t.subject.is_none() && t.event.can_be_mine()
}

/// What "On whose" says of `on`; a new one starts on the person's own.
fn read_whose(on: &[Trigger]) -> Option<bool> {
    let mut all = on.iter().filter(|t| has_whose(t));
    let Some(first) = all.next() else {
        return Some(true);
    };
    let mine = first.only_mine();
    ((mine || first.author.is_empty()) && all.all(|t| t.author == first.author)).then_some(mine)
}

/// The next (`by` 1) or the last (-1) time on a five-minute mark, around the
/// clock, or around the hour when there is no `hour`.
fn stepped(hour: Option<u8>, minute: u8, by: i32) -> (Option<u8>, u8) {
    let now = i32::from(hour.unwrap_or(0)) * 60 + i32::from(minute);
    let mark = if by > 0 {
        (now / 5 + 1) * 5
    } else {
        (now - 1).div_euclid(5) * 5
    };
    let at = mark.rem_euclid(if hour.is_some() { 24 * 60 } else { 60 });
    (hour.map(|_| (at / 60) as u8), (at % 60) as u8)
}

/// The events by what they are about, as the picker lists them.
fn event_groups() -> [(SharedString, &'static [Kind]); 4] {
    [
        (
            t!("bots-events-pulls"),
            &[
                Kind::PrOpened,
                Kind::PrPushed,
                Kind::PrReady,
                Kind::PrConflicted,
                Kind::PrMerged,
                Kind::PrClosed,
                Kind::CiFailed,
                Kind::CiPassed,
                Kind::CiFinished,
            ],
        ),
        (
            t!("bots-events-talk"),
            &[
                Kind::Comment,
                Kind::ReviewComment,
                Kind::Review,
                Kind::ReviewRequested,
                Kind::Mentioned,
                Kind::Assigned,
            ],
        ),
        (
            t!("bots-events-issues"),
            &[Kind::IssueOpened, Kind::IssueClosed, Kind::Labeled],
        ),
        (
            // l10n: a product's name.
            "Linear".into(),
            &[
                Kind::LinearOpened,
                Kind::LinearAssigned,
                Kind::LinearComment,
                Kind::LinearMentioned,
                Kind::LinearMoved,
                Kind::LinearLabeled,
            ],
        ),
    ]
}

impl AutomationForm {
    pub(super) fn new(
        bot_name: String,
        editing: Option<Automation>,
        taken: Vec<String>,
        own: Vec<String>,
        linear: bool,
        chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let a = editing.as_ref();
        let (every, day, time_text) = as_fields(a.and_then(|a| a.schedule.as_ref()));
        let on = a.map(|a| a.on.clone()).unwrap_or_default();
        let wide: Vec<&Trigger> = on.iter().filter(|t| in_repos(t)).collect();
        let mixed = wide.windows(2).any(|w| w[0].repos != w[1].repos);
        let mine = read_whose(&on);
        let repos_text = wide
            .first()
            .filter(|_| !mixed)
            .map(|t| t.repos.join(", "))
            .unwrap_or_default();
        let other_repos = own.is_empty() || !repos_text.is_empty();
        let cron_text = a
            .and_then(|a| a.schedule.as_ref())
            .map(|c| c.text().to_string())
            .unwrap_or_default();
        let input = |hint: SharedString, text: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut i = TextInput::new(hint, cx).tab_stop();
                i.set_text(text, cx);
                i
            })
        };
        let what = cx.new(|cx| {
            let mut i = TextInput::new(t!("bots-auto-what-placeholder"), cx)
                .multiline(3, 8)
                .tab_stop();
            i.set_text(a.map(|a| a.prompt.clone()).unwrap_or_default(), cx);
            i
        });
        let name = input(
            t!("bots-auto-name-placeholder"),
            a.map(|a| a.name.clone()).unwrap_or_default(),
            cx,
        );
        let time = input("09:00".into(), time_text, cx);
        let cron = input("0 9 * * 1-5".into(), cron_text, cx);
        let repos = input(t!("bots-auto-repos-placeholder"), repos_text, cx);
        let subs = [&what, &name, &time, &cron, &repos]
            .into_iter()
            .map(|i| cx.subscribe_in(i, window, Self::on_input))
            .collect();
        window.focus(&what.focus_handle(cx), cx);
        Self {
            bot_name,
            own,
            linear,
            other_repos,
            chat,
            embedded: false,
            runs_in: a.map(|a| a.runs_in).unwrap_or_default(),
            editing,
            what,
            name,
            time,
            cron,
            repos,
            every,
            day,
            on,
            mixed,
            mine,
            picking: false,
            picking_time: false,
            taken,
            error: None,
            _subs: subs,
        }
    }

    pub(super) fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    /// What it says, for the dialog around it to keep.
    pub(super) fn settle(&mut self, cx: &mut Context<Self>) -> Settled {
        if self.editing.is_none() && !self.is_changed(cx) {
            return Settled::Empty;
        }
        let missing = !self.is_ready(cx);
        let why = match self.filled(cx) {
            _ if missing => t!("bots-auto-needs"),
            Ok(filled) => return Settled::Ready(filled),
            Err(why) => why,
        };
        self.error = Some(why);
        cx.notify();
        Settled::Missing
    }

    /// Whether closing it now would lose something.
    pub(super) fn is_changed(&self, cx: &App) -> bool {
        let Some(was) = &self.editing else {
            return !Self::typed(&self.what, cx).is_empty()
                || !Self::typed(&self.name, cx).is_empty()
                || !self.on.is_empty()
                || self.every != Every::Never;
        };
        self.filled(cx).map_or(true, |filled| {
            let mut now = was.clone();
            apply(&mut now, filled);
            now != *was
        })
    }

    fn on_input(
        &mut self,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            // Enter makes a new line in "What it does"; Ctrl+Enter saves.
            InputEvent::Submit if *input == self.what => {}
            InputEvent::Submit | InputEvent::SubmitAlt => self.submit(cx),
            InputEvent::Cancel if self.picking_time => self.close_times(cx),
            InputEvent::Cancel => cx.emit(FormEvent::Dismissed),
            InputEvent::Complete => {
                self.close_times(cx);
                window.focus_next(cx);
            }
            InputEvent::Up if *input == self.time => self.step_time(1, cx),
            InputEvent::Down if *input == self.time => self.step_time(-1, cx),
            InputEvent::Changed => {
                self.error = None;
                cx.notify();
            }
            _ => {}
        }
    }

    fn typed(input: &Entity<TextInput>, cx: &App) -> String {
        input.read(cx).text().trim().to_string()
    }

    /// A wait keeps its deadline, so nothing more has to say when.
    fn is_wait(&self) -> bool {
        self.editing.as_ref().is_some_and(|a| a.once)
    }

    fn schedule(&self, cx: &App) -> Result<Option<Cron>, SharedString> {
        read_schedule(
            self.every,
            self.day,
            &Self::typed(&self.time, cx),
            &Self::typed(&self.cron, cx),
        )
    }

    /// It says what to do and when.
    fn is_ready(&self, cx: &App) -> bool {
        let by_time =
            self.every != Every::Never || self.editing.as_ref().is_some_and(|a| a.by.is_some());
        !Self::typed(&self.what, cx).is_empty() && (by_time || !self.on.is_empty())
    }

    /// Saving failed: why, with the fields kept.
    fn failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.error = Some(t!("bots-auto-not-saved", why = why));
        cx.notify();
    }

    fn filled(&self, cx: &App) -> Result<Filled, SharedString> {
        let prompt = Self::typed(&self.what, cx);
        let name = match Self::typed(&self.name, cx) {
            n if n.is_empty() => name_from(&prompt, &self.taken),
            n => n,
        };
        if self.taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            return Err(t!("bots-auto-name-taken", name = name));
        }
        let mut on = self.on.clone();
        if !self.mixed {
            let repos = read_repos(&Self::typed(&self.repos, cx))
                .map_err(|bad| t!("bots-auto-repo-invalid", repo = bad))?;
            for t in on.iter_mut().filter(|t| in_repos(t)) {
                t.repos.clone_from(&repos);
            }
        }
        if let Some(mine) = self.mine {
            for t in on.iter_mut().filter(|t| has_whose(t)) {
                t.author = if mine { vec![ME.into()] } else { Vec::new() };
            }
        }
        Ok(Filled {
            name,
            prompt,
            schedule: self.schedule(cx)?,
            on,
            runs_in: self.runs_in,
        })
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if !self.is_ready(cx) {
            return;
        }
        match self.filled(cx) {
            Ok(filled) => cx.emit(FormEvent::Save(filled)),
            Err(why) => {
                self.error = Some(why);
                cx.notify();
            }
        }
    }

    fn to_chat(&self, cx: &App) -> String {
        match &self.editing {
            Some(a) => t!("bots-auto-chat-edit", name = a.name.as_str()).to_string(),
            None => match Self::typed(&self.what, cx) {
                what if what.is_empty() => t!("bots-auto-chat-new").to_string(),
                what => t!("bots-auto-chat-new-what", what = what).to_string(),
            },
        }
    }

    fn set_every(&mut self, every: Every, cx: &mut Context<Self>) {
        // The field takes a minute for Hourly and a time for the rest, and
        // the cron line starts from what was picked before it.
        let text = Self::typed(&self.time, cx);
        let time = match (self.every == Every::Hourly, every == Every::Hourly) {
            (false, true) => {
                Some(schedule::parse_time(&text).map_or("00".into(), |(_, m)| format!("{m:02}")))
            }
            (true, false) if every != Every::Cron => Some("09:00".to_string()),
            _ => None,
        };
        if every == Every::Cron
            && self.every != Every::Cron
            && let Ok(Some(was)) = self.schedule(cx)
        {
            self.cron
                .update(cx, |i, cx| i.set_text(was.text().to_string(), cx));
        }
        if let Some(time) = time {
            self.time.update(cx, |i, cx| i.set_text(time, cx));
        }
        self.every = every;
        self.picking_time = false;
        self.error = None;
        cx.notify();
    }

    fn close_times(&mut self, cx: &mut Context<Self>) {
        self.picking_time = false;
        cx.notify();
    }

    /// The hour and minute typed, as far as they can be read. Hourly has no
    /// hour.
    fn time_parts(&self, cx: &App) -> (Option<u8>, Option<u8>) {
        let text = Self::typed(&self.time, cx);
        if self.every == Every::Hourly {
            return (None, text.trim_start_matches(':').parse().ok());
        }
        schedule::parse_time(&text).unzip()
    }

    fn set_time(&mut self, hour: Option<u8>, minute: u8, cx: &mut Context<Self>) {
        let text = match hour {
            Some(hour) => format!("{hour:02}:{minute:02}"),
            None => format!("{minute:02}"),
        };
        self.time.update(cx, |i, cx| i.set_text(text, cx));
        self.error = None;
        cx.notify();
    }

    /// Up and Down in the field: the next or the last five minutes.
    fn step_time(&mut self, by: i32, cx: &mut Context<Self>) {
        let (hour, Some(minute)) = self.time_parts(cx) else {
            return;
        };
        let (hour, minute) = stepped(hour, minute, by);
        self.set_time(hour, minute, cx);
    }

    /// Every hour, and every five minutes: two clicks for most times. Any
    /// other minute is typed in the field, which is the keyboard's way too, so
    /// these are no Tab stops.
    fn render_times(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (hour, minute) = self.time_parts(cx);
        let hourly = self.every == Every::Hourly;
        let cell = |id: (&'static str, usize), shown: String, name: String, on: bool| {
            div()
                .id(id)
                .map(|d| ui::labelled(d, gpui::Role::Button, name))
                .aria_toggled(ui::toggled(on))
                .flex()
                .items_center()
                .justify_center()
                .w(px(36.))
                .h(px(28.))
                .rounded(ui::rad(ui::RADIUS_SM))
                .cursor_pointer()
                .ty(Type::Body)
                .map(|d| match on {
                    true => d.bg(theme::fill_selected()).text_color(theme::text()),
                    false => d
                        .text_color(theme::text_muted())
                        .hover(|d| d.bg(theme::fill_hover())),
                })
                .child(shown)
        };
        let mut panel = ui::menu_panel("bot-auto-times", 242.)
            .role(gpui::Role::Group)
            .aria_label(t!("bots-auto-pick-time"))
            .gap(ui::sp(8.))
            .p(ui::sp(12.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_times(cx)));
        if !hourly {
            let mut hours = div().flex().flex_wrap();
            for h in 0..24u8 {
                hours = hours.child(
                    cell(
                        ("bot-auto-hour", h as usize),
                        format!("{h:02}"),
                        format!("{h:02}:{:02}", minute.unwrap_or(0)),
                        hour == Some(h),
                    )
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let minute = this.time_parts(cx).1.unwrap_or(0);
                        this.set_time(Some(h), minute, cx);
                    })),
                );
            }
            panel = panel.child(labelled(t!("bots-auto-hour"), hours));
        }
        let mut minutes = div().flex().flex_wrap();
        for m in (0..60u8).step_by(5) {
            minutes = minutes.child(
                cell(
                    ("bot-auto-minute", m as usize),
                    format!(":{m:02}"),
                    match hour {
                        Some(h) => format!("{h:02}:{m:02}"),
                        None => format!(":{m:02}"),
                    },
                    minute == Some(m),
                )
                // action: none, a choice in this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let hour = match this.every {
                        Every::Hourly => None,
                        _ => Some(this.time_parts(cx).0.unwrap_or(9)),
                    };
                    this.set_time(hour, m, cx);
                    this.close_times(cx);
                })),
            );
        }
        panel.child(labelled(t!("bots-auto-minute"), minutes))
    }

    fn render_schedule(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = ui::segmented().self_start();
        for (i, (every, label)) in [
            (Every::Never, t!("bots-auto-every-never")),
            (Every::Hourly, t!("automations-every-hourly")),
            (Every::Daily, t!("automations-every-daily")),
            (Every::Weekdays, t!("bots-auto-every-weekdays")),
            (Every::Weekly, t!("automations-every-weekly")),
            (Every::Cron, t!("bots-auto-every-cron")),
        ]
        .into_iter()
        .enumerate()
        {
            row = row.child(
                ui::segment(("bot-auto-every", i), None, label, every == self.every)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| this.set_every(every, cx))),
            );
        }
        let mut col = div().flex().flex_col().gap(ui::sp(8.)).child(row);
        if self.every == Every::Weekly {
            let mut days = div().flex().flex_wrap().gap(ui::sp(4.));
            for d in [1u8, 2, 3, 4, 5, 6, 0] {
                days = days.child(
                    ui::chip(
                        ("bot-auto-day", d as usize),
                        &schedule::WEEKDAYS[d as usize][..3],
                        self.day == d,
                    )
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.day = d;
                        cx.notify();
                    })),
                );
            }
            col = col.child(days);
        }
        if self.every == Every::Never {
            return col.into_any_element();
        }
        let (input, width) = match self.every {
            Every::Cron => (self.cron.clone(), 200.),
            _ => (self.time.clone(), 96.),
        };
        let (says, color) = match self.schedule(cx) {
            Ok(cron) => (
                cron.and_then(|c| c.next_after(unix_now()))
                    .map(|at| t!("bots-auto-next-run", when = schedule::when(at, unix_now())))
                    .unwrap_or_default(),
                theme::text_subtle(),
            ),
            Err(why) => (why, theme::error().into()),
        };
        let mut field = ui::field().w(px(width));
        if self.every == Every::Hourly {
            field = field.gap(ui::sp(2.)).child(":");
        }
        field = field.child(div().flex_1().min_w_0().child(input));
        let field =
            if self.every == Every::Cron {
                field.into_any_element()
            } else {
                let field = field
                    .id("bot-auto-time")
                    .child(icon("clock01", 14.).text_color(theme::text_subtle()))
                    // a11y: the text field in it has its own role; the click only
                    // shows choices for what can be typed.
                    // action: none, shows the times in this dialog.
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.picking_time = true;
                        cx.notify();
                    }));
                // Over the rest of the dialog: opening it moves nothing.
                div()
                    .relative()
                    .child(field)
                    .when(self.picking_time, |d| {
                        d.child(div().absolute().left_0().top(px(ui::INPUT_H)).child(
                            gpui::deferred(
                                gpui::anchored().snap_to_window_with_margin(px(8.)).child(
                                    ui::motion::enter(
                                        div().pt(ui::sp(4.)).child(self.render_times(cx)),
                                        "bot-auto-times-in",
                                        ui::motion::From::Above,
                                        4.,
                                        ui::motion::FAST,
                                    ),
                                ),
                            ),
                        ))
                    })
                    .into_any_element()
            };
        col.child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .child(field)
                .child(div().ty(Type::Caption).text_color(color).child(says)),
        )
        .into_any_element()
    }

    fn render_events(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut picked = div().flex().flex_wrap().items_center().gap(ui::sp(6.));
        for (i, t) in self.on.iter().enumerate() {
            let label = event_label(t.event);
            // Its place, when the field below does not say it.
            let own = place(t).filter(|_| self.mixed || !in_repos(t));
            let shown: SharedString = match own {
                Some(at) => format!("{label} · {at}").into(),
                None => label,
            };
            picked = picked.child(
                ui::chip(("bot-auto-on", i), shown.clone(), true)
                    .aria_label(t!("bots-auto-event-remove", event = shown.as_ref()))
                    .child(icon("cancel01", 10.).text_color(theme::text_subtle()))
                    // action: none, takes an event out in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.on.remove(i);
                        this.error = None;
                        cx.notify();
                    })),
            );
        }
        picked = picked.child(
            ui::button_with(
                "bot-auto-event-add",
                Some("add01"),
                t!("bots-auto-event-add"),
                ButtonKind::Outline,
                true,
            )
            .aria_expanded(self.picking)
            // action: none, shows the events in this dialog.
            .on_click(cx.listener(|this, _, _, cx| {
                this.picking = !this.picking;
                cx.notify();
            })),
        );
        let mut col = div().flex().flex_col().gap(ui::sp(8.)).child(picked);
        if self.picking {
            col = col.child(self.render_picker(cx));
        }
        if self.on.is_empty() {
            return col.into_any_element();
        }
        if !self.mixed && self.on.iter().any(in_repos) {
            let repos = if self.other_repos {
                ui::field().child(self.repos.clone()).into_any_element()
            } else {
                self.render_own_repos(cx)
            };
            col = col.child(labelled(t!("bots-auto-repos"), repos));
        }
        col.child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(t!("bots-auto-events-own")),
        )
        .into_any_element()
    }

    /// The bot's repositories, which it follows as they change, and the way
    /// to name others for this one.
    fn render_own_repos(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .child(t!("bots-auto-repos-own", repos = self.own.join(", "))),
            )
            .child(
                ui::button(
                    "bot-auto-repos-change",
                    t!("bots-auto-repos-change"),
                    ButtonKind::Ghost,
                    true,
                )
                // action: none, shows the field in this dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    let own = this.own.join(", ");
                    this.repos.update(cx, |i, cx| i.set_text(own, cx));
                    this.other_repos = true;
                    window.focus(&this.repos.focus_handle(cx), cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    fn render_whose(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = ui::segmented().self_start();
        for (i, (mine, label)) in [
            (true, t!("bots-auto-whose-mine")),
            (false, t!("bots-auto-whose-anyone")),
        ]
        .into_iter()
        .enumerate()
        {
            row = row.child(
                ui::segment(("bot-auto-whose", i), None, label, self.mine == Some(mine))
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mine = Some(mine);
                        cx.notify();
                    })),
            );
        }
        row
    }

    /// The events not picked yet, one click each.
    fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = ui::inset_panel()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .p(ui::sp(12.));
        for (label, kinds) in event_groups() {
            if !self.linear && kinds.iter().all(|k| k.is_linear()) {
                continue;
            }
            let mut row = div().flex().flex_wrap().gap(ui::sp(4.));
            for &k in kinds {
                // One picked already may be picked again only with filters of
                // its own, which the chat sets up.
                if self.on.iter().any(|t| t.event == k) {
                    continue;
                }
                row = row.child(
                    ui::chip(("bot-auto-pick", k as usize), event_label(k), false)
                        // action: none, picks an event in this dialog.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.on.push(Trigger::new(k));
                            this.picking = false;
                            this.error = None;
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(labelled(label, row));
        }
        panel
    }

    fn render_runs_in(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = ui::segmented().self_start();
        for (i, r) in [RunsIn::Home, RunsIn::New].into_iter().enumerate() {
            row = row.child(
                ui::segment(
                    ("bot-auto-in", i),
                    None,
                    runs_in_label(r),
                    self.runs_in == r,
                )
                // action: none, a choice in this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.runs_in = r;
                    cx.notify();
                })),
            );
        }
        row
    }
}

/// A part of the form under its name.
pub(super) fn labelled(label: SharedString, content: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(6.))
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(content)
}

impl Focusable for AutomationForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.what.focus_handle(cx)
    }
}

impl Render for AutomationForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new = self.editing.is_none();
        let title = if new {
            t!("bots-auto-new")
        } else {
            t!("bots-auto-edit-title")
        };
        let ready = self.is_ready(cx);
        // A field of several rows grows with them; `ui::field` is one high.
        let what = div()
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border_strong())
            .bg(theme::background())
            .ty(Type::Body)
            .child(self.what.clone());
        let mut body = div()
            .id("bot-auto-body")
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .when(!self.embedded, |d| {
                d.flex_1().min_h_0().overflow_y_scroll().p(ui::sp(16.))
            })
            .child(labelled(t!("bots-auto-what"), what))
            .child(labelled(
                t!("bots-auto-name"),
                ui::field().child(self.name.clone()),
            ));
        if !self.is_wait() {
            let schedule = self.render_schedule(cx);
            body = body.child(labelled(t!("bots-auto-schedule"), schedule));
        } else if let Some(by) = self.editing.as_ref().and_then(|a| a.by) {
            let when = schedule::when(by, unix_now());
            body = body.child(labelled(
                t!("bots-auto-when"),
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .child(if self.on.is_empty() {
                        t!("bots-auto-once", when = when)
                    } else {
                        t!("bots-auto-or-by", when = when)
                    }),
            ));
        }
        let events = self.render_events(cx);
        body = body
            .child(labelled(t!("bots-auto-events"), events))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(ui::sp(24.))
                    .when(self.on.iter().any(has_whose), |d| {
                        d.child(labelled(t!("bots-auto-whose"), self.render_whose(cx)))
                    })
                    .child(labelled(t!("bots-auto-runs-in"), self.render_runs_in(cx))),
            )
            .when(!ready && self.error.is_none(), |d| {
                d.child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(t!("bots-auto-needs")),
                )
            })
            // A wrong time or cron line already shows next to its field.
            .when_some(
                self.error
                    .clone()
                    .filter(|e| self.schedule(cx).err().as_ref() != Some(e)),
                |d, e| d.child(div().ty(Type::Label).text_color(theme::error()).child(e)),
            );
        if self.embedded {
            return body.into_any_element();
        }
        ui::modal_panel("bot-automation", 620., title.clone())
            .child(ui::modal_header(
                title,
                Some(t!("bots-auto-about", bot = self.bot_name.as_str())),
                // action: none, closes this dialog.
                ui::close_button("bot-auto-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Dismissed))),
            ))
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .px(ui::sp(16.))
                    .pb(ui::sp(16.))
                    .when(self.chat, |d| {
                        d.child(
                            ui::button(
                                "bot-auto-chat",
                                if new {
                                    t!("bots-auto-in-chat")
                                } else {
                                    t!("bots-auto-edit-in-chat")
                                },
                                ButtonKind::Outline,
                                true,
                            )
                            // action: none, starts a message to the bot.
                            .on_click(cx.listener(|this, _, _, cx| {
                                let words = this.to_chat(cx);
                                cx.emit(FormEvent::InChat(words));
                            })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        ui::button(
                            "bot-auto-cancel",
                            t!("dialog-cancel"),
                            ButtonKind::Ghost,
                            true,
                        )
                        // action: none, closes this dialog.
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FormEvent::Dismissed))),
                    )
                    .child(
                        ui::button(
                            "bot-auto-save",
                            if new {
                                t!("bots-new-create")
                            } else {
                                t!("bots-auto-save")
                            },
                            ButtonKind::Primary,
                            ready,
                        )
                        .font_weight(FontWeight::SEMIBOLD)
                        // action: none, the same as `arakun bot automation create`.
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
            .into_any_element()
    }
}

/// Puts what the form says into `a`. A precheck goes before scheduled runs,
/// so it goes with the schedule.
pub(super) fn apply(a: &mut Automation, f: Filled) {
    a.name = f.name;
    a.prompt = f.prompt;
    a.on = f.on;
    a.runs_in = f.runs_in;
    if f.schedule.is_none() {
        a.precheck = None;
    }
    a.schedule = f.schedule;
}

impl Shell {
    /// Opens New automation, or Edit automation for number `n`.
    pub(super) fn open_automation_form(
        &mut self,
        bot: &str,
        n: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(l) = self.bots.iter().find(|l| l.bot.id == bot) else {
            return;
        };
        let editing = n.and_then(|n| l.automations.get(n).cloned());
        if n.is_some() && editing.is_none() {
            return;
        }
        let taken = l
            .automations
            .list
            .iter()
            .filter(|a| Some(a.id) != n)
            .map(|a| a.name.clone())
            .collect();
        let name = l.bot.name.clone();
        let own = l.bot.repo_names();
        let linear = l.bot.linear().is_some();
        let form =
            cx.new(|cx| AutomationForm::new(name, editing, taken, own, linear, true, window, cx));
        let bot = bot.to_string();
        let sub = cx.subscribe_in(&form, window, move |this, form, ev, window, cx| match ev {
            FormEvent::Save(filled) => {
                let now = unix_now();
                let filled = filled.clone();
                let done = super::bot_runs::edit(&bot, |all| {
                    let done = match n {
                        Some(n) => all.update(n, now, |a| apply(a, filled)),
                        None => {
                            let mut a = Automation::new("", "", now);
                            apply(&mut a, filled);
                            all.add(a, now).map(|_| ())
                        }
                    };
                    (done.is_ok(), done)
                });
                match done {
                    Some(Ok(())) => {
                        this.close_modal(window, cx);
                        this.bots_changed(cx);
                    }
                    Some(Err(why)) => form.update(cx, |f, cx| f.failed(why, cx)),
                    None => {
                        let why = t!("bots-auto-disk").to_string();
                        form.update(cx, |f, cx| f.failed(why, cx));
                    }
                }
            }
            FormEvent::InChat(words) => {
                this.close_modal(window, cx);
                this.write_in_home_chat(&bot, words, window, cx);
            }
            FormEvent::Dismissed => this.close_modal(window, cx),
        });
        self.modal = Some((super::Modal::Session(form.into()), sub));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_and_down_go_to_the_next_five_minutes_around_the_clock() {
        assert_eq!(stepped(Some(9), 0, 1), (Some(9), 5));
        assert_eq!(stepped(Some(9), 7, 1), (Some(9), 10));
        assert_eq!(stepped(Some(9), 7, -1), (Some(9), 5));
        assert_eq!(stepped(Some(9), 0, -1), (Some(8), 55));
        assert_eq!(stepped(Some(23), 55, 1), (Some(0), 0));
        assert_eq!(stepped(Some(0), 0, -1), (Some(23), 55));
        assert_eq!(stepped(None, 58, 1), (None, 0));
        assert_eq!(stepped(None, 0, -1), (None, 55));
    }

    #[test]
    fn a_schedule_goes_through_the_fields_and_back() {
        for line in [
            "15 * * * *",
            "30 9 * * *",
            "0 9 * * 1-5",
            "5 17 * * 0",
            "*/20 9-17 * * *",
        ] {
            let cron = Cron::parse(line).unwrap();
            let (every, day, time) = as_fields(Some(&cron));
            let back = read_schedule(every, day, &time, line).unwrap().unwrap();
            assert_eq!(back.text(), line);
        }
        let (every, day, time) = as_fields(None);
        assert_eq!(read_schedule(every, day, &time, "").unwrap(), None);
        for (every, time, cron) in [
            (Every::Daily, "25:00", ""),
            (Every::Hourly, "60", ""),
            (Every::Cron, "09:00", "every day"),
        ] {
            assert!(read_schedule(every, 1, time, cron).is_err(), "{every:?}");
        }
    }

    #[test]
    fn a_name_comes_from_the_first_words() {
        let none: &[String] = &[];
        assert_eq!(
            name_from("Tell me the news.\nThen rest", none),
            "Tell me the news"
        );
        assert_eq!(
            name_from(
                "Tell me what my open pull requests need today, the oldest first",
                none
            ),
            "Tell me what my open pull requests need"
        );
        assert_eq!(
            name_from("Tell me", &["tell me".into(), "Tell me 2".into()]),
            "Tell me 3"
        );
        assert_eq!(name_from(&"x".repeat(200), none).len(), NAME_FROM_MAX);
    }

    #[test]
    fn repositories_are_read_as_people_type_them() {
        assert_eq!(read_repos("").unwrap(), Vec::<String>::new());
        assert_eq!(
            read_repos("a/b, https://github.com/c/d  A/B").unwrap(),
            ["a/b", "c/d"]
        );
        assert_eq!(read_repos("a/b, arakun"), Err("arakun".into()));
    }

    #[test]
    fn whose_is_read_from_the_events_it_is_about() {
        let on = |rules: &[&str]| -> Vec<Trigger> {
            rules.iter().map(|r| Trigger::parse(r).unwrap()).collect()
        };
        assert_eq!(read_whose(&[]), Some(true));
        assert_eq!(read_whose(&on(&["ci_failed"])), Some(false));
        assert_eq!(
            read_whose(&on(&["ci_failed author=me", "review author=me"])),
            Some(true)
        );
        assert_eq!(
            read_whose(&on(&["ci_failed author=me", "review_requested"])),
            Some(true),
            "a review asked of the person is never about their own"
        );
        assert_eq!(read_whose(&on(&["ci_failed author=me", "review"])), None);
        assert_eq!(read_whose(&on(&["ci_failed author=ana"])), None);
    }

    #[test]
    fn every_event_can_be_picked() {
        let offered: Vec<Kind> = event_groups()
            .iter()
            .flat_map(|(_, kinds)| kinds.iter().copied())
            .collect();
        assert_eq!(offered.len(), Kind::ALL.len());
        assert!(Kind::ALL.iter().all(|k| offered.contains(k)));
    }

    #[test]
    fn losing_the_schedule_loses_its_precheck() {
        let mut a = Automation::new("A", "do it", 1);
        a.schedule = Cron::parse("0 * * * *").ok();
        a.precheck = Some("true".into());
        apply(
            &mut a,
            Filled {
                name: "A".into(),
                prompt: "do it".into(),
                schedule: None,
                on: vec![Trigger::new(Kind::Comment)],
                runs_in: RunsIn::Home,
            },
        );
        assert_eq!(a.precheck, None);
        assert!(a.check().is_ok());
    }
}
