//! The editor, in the detail's place: the fields of an automation, top to
//! bottom as it reads.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::agent::AgentKind;
use crate::automation::{Place, Repeat, RunsIn, limits};
use crate::input::{InputEvent, TextInput};
use crate::schedule::WEEKDAYS;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, icon, icon_button};

use super::form::{Every, Form, Happening, Kind, StepForm, When};
use super::menus::Menu;
use super::{AutomationsEvent, AutomationsTab, EnvInfo, Level, Pane, Then, now};

/// The widest the fields get.
const FORM_W: f32 = 640.;
const DAY_W: f32 = 38.;

pub(super) struct Editor {
    pub form: Form,
    /// As it was opened, to know whether something would be lost.
    was: Form,
    fields: Vec<(Field, Entity<TextInput>)>,
    more: bool,
    /// Why the last save was refused.
    pub refused: Option<String>,
    /// It is on its way to where it is kept, a server perhaps.
    pub saving: bool,
    subs: Vec<(Field, Subscription)>,
    /// The first field, or where it runs, takes the focus.
    at_place: bool,
    place_focus: FocusHandle,
}

/// A text field of the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Name,
    Date,
    Time,
    Minutes,
    Hours,
    Minute,
    MonthDay,
    Number,
    Branch,
    /// The text of the step with this key, for its kind.
    Step(u64, Kind),
}

impl Field {
    /// Every field but the steps'.
    const FIXED: [Self; 9] = [
        Self::Name,
        Self::Date,
        Self::Time,
        Self::Minutes,
        Self::Hours,
        Self::Minute,
        Self::MonthDay,
        Self::Number,
        Self::Branch,
    ];

    fn of(self, form: &mut Form) -> Option<&mut String> {
        Some(match self {
            Self::Name => &mut form.name,
            Self::Date => &mut form.date,
            Self::Time => &mut form.time,
            Self::Minutes => &mut form.minutes,
            Self::Hours => &mut form.hours,
            Self::Minute => &mut form.minute,
            Self::MonthDay => &mut form.month_day,
            Self::Number => &mut form.number,
            Self::Branch => &mut form.branch,
            Self::Step(key, _) => &mut form.step(key)?.text,
        })
    }

    /// Set as it draws, so a new Language setting reaches an open field.
    fn placeholder(self) -> SharedString {
        match self {
            Self::Name => t!("automations-name-placeholder"),
            Self::Branch => t!("automations-branch-placeholder"),
            Self::Step(_, Kind::Agent) => t!("automations-prompt-placeholder"),
            Self::Step(_, Kind::Notice) => t!("automations-notice-placeholder"),
            Self::Step(..) => "cargo test".into(), // l10n: a shell command.
            Self::Date => "2027-01-31".into(),
            Self::Time => "09:00".into(),
            Self::Minutes => "15".into(),
            Self::Hours | Self::MonthDay => "1".into(),
            Self::Minute => "00".into(),
            Self::Number => "412".into(),
        }
    }
}

impl Editor {
    fn new(form: Form, window: &mut Window, cx: &mut Context<AutomationsTab>) -> Self {
        let mut this = Self {
            was: form.clone(),
            form,
            fields: Vec::new(),
            more: false,
            refused: None,
            saving: false,
            subs: Vec::new(),
            at_place: false,
            place_focus: cx.focus_handle().tab_index(0).tab_stop(true),
        };
        this.sync(window, cx);
        this
    }

    pub fn changed(&self) -> bool {
        self.form != self.was
    }

    pub fn first_focus(&self, cx: &App) -> FocusHandle {
        if self.at_place {
            return self.place_focus.clone();
        }
        self.field(Field::Name)
            .map_or_else(|| self.place_focus.clone(), |i| i.focus_handle(cx))
    }

    pub(super) fn field(&self, field: Field) -> Option<&Entity<TextInput>> {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, input)| input)
    }

    /// Gives each step that came a field, and drops those of steps that went.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<AutomationsTab>) {
        let steps = self.form.steps.iter();
        let steps = steps
            .filter(|s| s.kind != Kind::Merge)
            .map(|s| Field::Step(s.key, s.kind));
        let wanted: Vec<Field> = Field::FIXED.into_iter().chain(steps).collect();
        self.fields.retain(|(f, _)| wanted.contains(f));
        self.subs.retain(|(f, _)| wanted.contains(f));
        for field in wanted {
            if self.field(field).is_some() {
                continue;
            }
            let text = field.of(&mut self.form).cloned().unwrap_or_default();
            let input = cx.new(|cx| {
                let input = TextInput::new(field.placeholder(), cx);
                let mut input = match field {
                    Field::Step(_, Kind::Agent) => input.multiline(3, 10),
                    Field::Name | Field::Step(_, Kind::Notice) => input,
                    _ => input.mono(),
                };
                input.set_text(text, cx);
                input
            });
            let sub = cx.subscribe_in(&input, window, move |this, input, ev, window, cx| {
                this.on_field(field, input, ev, window, cx)
            });
            self.fields.push((field, input));
            self.subs.push((field, sub));
        }
    }
}

impl AutomationsTab {
    // ---- opening and saving ----

    /// Opens the editor on automation `id`, at where it runs with `place`.
    pub(super) fn edit(
        &mut self,
        id: u64,
        place: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.row(id).filter(|_| self.is_open(id)) else {
            return;
        };
        let form = Form::from_automation(&row.entry.automation, now());
        self.picked = Some(id);
        self.open_form(form, window, cx);
        if let Some(editor) = self.editor.as_mut().filter(|_| place) {
            editor.at_place = true;
            // Where it runs is near the end.
            self.pane_scroll.glide_to_end();
        }
        self.focus(window, cx);
    }

    pub(super) fn duplicate(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.row(id) {
            let form = Form::copy_of(&row.entry.automation, now());
            self.open_form(form, window, cx);
            self.focus(window, cx);
        }
    }

    pub(super) fn open_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = Some(Editor::new(form, window, cx));
        self.show(Pane::Editor, cx);
        self.detail_shown = true;
    }

    /// Opens what a sentence says. Closing it asks first: the sentence is work
    /// that only the form still has.
    pub(super) fn open_described(
        &mut self,
        form: Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let empty = Form::empty(form.project.as_deref(), now());
        self.open_form(form, window, cx);
        if let Some(editor) = &mut self.editor {
            editor.was = empty;
        }
    }

    /// Changes the form from a control that is not a text field.
    pub(super) fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Form),
    ) {
        if let Some(editor) = &mut self.editor {
            change(&mut editor.form);
            editor.refused = None;
            editor.sync(window, cx);
            // An event may fill in its branch.
            if let Some(input) = editor.field(Field::Branch).cloned()
                && input.read(cx).text() != editor.form.branch
            {
                let branch = editor.form.branch.clone();
                input.update(cx, |i, cx| i.set_text(branch, cx));
            }
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.editor.as_ref().filter(|e| !e.saving).map(|e| &e.form) else {
            return;
        };
        if self.server_in_the_way(form).is_some() {
            return;
        }
        if let Ok(a) = form.automation(&self.around.projects, now()) {
            if let Some(editor) = &mut self.editor {
                editor.saving = true;
                editor.refused = None;
            }
            cx.emit(AutomationsEvent::Save(Box::new(a)));
            cx.notify();
        }
    }

    fn on_field(
        &mut self,
        field: Field,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Changed => {
                let text = input.read(cx).text().to_string();
                if let Some(editor) = &mut self.editor
                    && let Some(value) = field.of(&mut editor.form)
                {
                    *value = text;
                    editor.refused = None;
                }
                cx.notify();
            }
            InputEvent::SubmitAlt => self.save(cx),
            InputEvent::Submit | InputEvent::Complete => window.focus_next(cx),
            InputEvent::Cancel => self.on_escape(window, cx),
            InputEvent::Up | InputEvent::Down => {}
        }
    }

    fn on_editor_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.key == "enter" && k.modifiers.secondary(cx) {
            self.save(cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn set_placeholders(&mut self, cx: &mut Context<Self>) {
        self.describe.update(cx, |i, cx| {
            i.set_placeholder(t!("automations-describe-placeholder"), cx)
        });
        for (field, input) in self.editor.iter().flat_map(|e| &e.fields) {
            input.update(cx, |i, cx| i.set_placeholder(field.placeholder(), cx));
        }
    }

    // ---- what a step starts with ----

    /// The environment the steps work in, or the one a new one is made after.
    pub(super) fn env_of(&self, form: &Form) -> Option<&EnvInfo> {
        let envs = &self.project(form.project.as_deref())?.envs;
        match (&form.runs_in, &form.place) {
            (RunsIn::Environment(path), _) => envs.iter().find(|e| &e.path == path),
            (_, Place::ThisComputer) => envs.iter().find(|e| e.main).or(envs.first()),
            (_, Place::Server(id)) => {
                let its = |e: &&EnvInfo| e.server.as_ref().is_some_and(|(s, _)| s == id);
                let main = |e: &&EnvInfo| e.server.as_ref().is_some_and(|(_, main)| *main);
                let mut there = envs.iter().filter(its);
                there.clone().find(main).or_else(|| there.next())
            }
        }
    }

    pub(super) fn step_agent(&self, form: &Form, step: &StepForm) -> AgentKind {
        if let Some(named) = step.agent.as_deref().and_then(AgentKind::parse) {
            return named;
        }
        // An environment that is not there yet starts with the usual agent.
        let env = match form.runs_in {
            RunsIn::NewEachTime | RunsIn::PullRequest => None,
            _ => self.env_of(form),
        };
        env.map_or_else(crate::model::default_agent, |e| e.agent)
    }

    /// The environment and agent of each agent step.
    pub(super) fn step_places(&self, editor: &Editor) -> Vec<(std::path::PathBuf, AgentKind)> {
        let form = &editor.form;
        let Some(env) = self.env_of(form) else {
            return Vec::new();
        };
        let mut out: Vec<_> = form
            .steps
            .iter()
            .filter(|s| s.kind == Kind::Agent)
            .map(|s| (env.path.clone(), self.step_agent(form, s)))
            .collect();
        out.dedup();
        out
    }

    fn level(&self, form: &Form, agent: AgentKind) -> Option<&Level> {
        let env = self.env_of(form)?;
        let mut levels = self.around.levels.iter();
        levels
            .find(|((path, kind), _)| *path == env.path && *kind == agent)
            .map(|(_, level)| level)
    }

    // ---- drawing ----

    pub(super) fn render_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = self.editor.take() else {
            return div().into_any_element();
        };
        let form = &editor.form;
        let new = form.id() == 0;
        let title = if new {
            t!("automations-new-title")
        } else {
            t!("automations-edit-title")
        };
        let body = div()
            .id("automations-editor")
            .role(Role::Form)
            .aria_label(title.clone())
            .on_key_down(cx.listener(Self::on_editor_key))
            .flex()
            .flex_col()
            .gap(ui::sp(24.))
            .w_full()
            .max_w(px(FORM_W))
            .child(ui::page_title(title, None))
            .children(self.question(cx))
            .when(new, |d| d.child(self.describe_field(cx)))
            .child(labelled_field(
                t!("automations-field-name"),
                text_field(&editor, Field::Name),
            ))
            .child(self.when_section(&editor, window, cx))
            .child(self.do_section(&editor, window, cx))
            .child(self.where_section(&editor, cx))
            .child(self.more_section(&editor, cx))
            .into_any_element();
        self.editor = Some(editor);
        body
    }

    pub(super) fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let made = editor.form.automation(&self.around.projects, now());
        let closed = self.server_in_the_way(&editor.form);
        let ready = made.is_ok() && closed.is_none() && !editor.saving;
        // A server may take a moment; this computer never does.
        let saving = editor.saving.then(|| {
            let server = self.computer(&editor.form.place).to_string();
            t!("automations-saving", computer = server).to_string()
        });
        let color = match saving {
            Some(_) => theme::text_subtle(),
            None => theme::attention().into(),
        };
        let why = match (&editor.refused, made) {
            _ if saving.is_some() => saving,
            (Some(why), _) => Some(why.clone()),
            (None, Err(why)) => Some(why.describe()),
            (None, Ok(_)) => closed.map(String::from),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .px(ui::sp(ui::PAGE_PAD))
            .py(ui::sp(12.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .id("automations-why")
                    .role(Role::Status)
                    .aria_label(why.clone().unwrap_or_default())
                    .flex_1()
                    .min_w_0()
                    .children(why.map(|w| ui::text(Type::Label, color, w))),
            )
            .child(
                ui::button(
                    "automations-cancel",
                    t!("automations-cancel"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, it closes the form of this tab.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.leave_editor(Then::Close, cx);
                    if this.pane == Pane::Detail {
                        window.focus(&this.focus, cx);
                    }
                })),
            )
            .child(
                ui::button(
                    "automations-save",
                    t!("automations-save"),
                    ButtonKind::Primary,
                    ready,
                )
                .tooltip(ui::tip_text(crate::platform::shortcut_label(&t!(
                    "automations-save-tip"
                ))))
                // action: none, `arakun automation` adds and changes them.
                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
            .into_any_element()
    }

    fn when_section(
        &mut self,
        editor: &Editor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let form = &editor.form;
        let at = When::EACH.iter().position(|w| *w == form.when);
        let fill = self.glides.when.fill(form.when, at.unwrap_or(0), window);
        let mut track = radio_track("automations-when", &fill, t!("automations-when"));
        for (i, when) in When::EACH.into_iter().enumerate() {
            let label = match when {
                When::ByHand => t!("automations-trigger-by-hand"),
                When::Schedule => t!("automations-when-schedule"),
                When::Event => t!("automations-when-event"),
            };
            track = track.child(
                ui::segment_in(
                    &fill,
                    i,
                    ("automations-when", i),
                    None,
                    label,
                    form.when == when,
                )
                // action: none, it changes a field of this form.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change(window, cx, |f| f.set_when(when))
                })),
            );
        }
        section(t!("automations-when"))
            .child(div().flex().child(track))
            .map(|d| match form.when {
                When::ByHand => d.child(hint(t!("automations-by-hand-note"))),
                When::Schedule => d.children(self.schedule_fields(editor, window, cx)),
                When::Event => d.child(self.event_fields(editor, window, cx)),
            })
    }

    fn schedule_fields(
        &mut self,
        editor: &Editor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let form = &editor.form;
        let at = Every::EACH.iter().position(|e| *e == form.every);
        let fill = self.glides.every.fill(form.every, at.unwrap_or(0), window);
        let mut track = radio_track(
            "automations-when-schedule",
            &fill,
            t!("automations-when-schedule"),
        );
        for (i, every) in Every::EACH.into_iter().enumerate() {
            let label = match every {
                Every::Once => t!("automations-once"),
                Every::Minutes => t!("automations-every-minutes"),
                Every::Hours => t!("automations-every-hourly"),
                Every::Day => t!("automations-every-daily"),
                Every::Week => t!("automations-every-weekly"),
                Every::Month => t!("automations-every-monthly"),
            };
            track = track.child(
                ui::segment_in(
                    &fill,
                    i,
                    ("automations-every", i),
                    None,
                    label,
                    form.every == every,
                )
                // action: none, it changes a field of this form.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change(window, cx, |f| f.set_every(every))
                })),
            );
        }
        let line = div().flex().flex_wrap().items_center().gap(ui::sp(8.));
        let word = |text: SharedString| ui::text(Type::Label, theme::text_subtle(), text);
        let short = |field, width: f32| text_field(editor, field).w(px(width));
        let at_time = |d: gpui::Div| {
            d.child(word(t!("automations-at")))
                .child(short(Field::Time, 76.))
        };
        let line = match form.every {
            Every::Once => at_time(
                line.child(word(t!("automations-on-day")))
                    .child(short(Field::Date, 116.)),
            ),
            Every::Minutes => line
                .child(word(t!("automations-every")))
                .child(short(Field::Minutes, 60.))
                .child(word(t!("automations-minutes"))),
            Every::Hours => line
                .child(word(t!("automations-every")))
                .child(short(Field::Hours, 52.))
                .child(word(t!("automations-hours")))
                .when(form.hours.trim() == "1", |d| {
                    d.child(word(t!("automations-at-minute")))
                        .child(short(Field::Minute, 52.))
                }),
            Every::Day => at_time(line),
            Every::Week => at_time(line.child(self.days(form, cx))),
            Every::Month => at_time(
                line.child(word(t!("automations-on-month-day")))
                    .child(short(Field::MonthDay, 52.)),
            ),
        };
        let mut out = vec![
            div().flex().child(track).into_any_element(),
            line.into_any_element(),
        ];
        if form.every == Every::Month && form.month_day.trim().parse::<u8>().is_ok_and(|d| d > 28) {
            out.push(hint(t!("automations-short-month")).into_any_element());
        }
        out.extend(
            form.schedule_line(now())
                .map(|l| hint(l).into_any_element()),
        );
        out
    }

    fn days(&self, form: &Form, cx: &mut Context<Self>) -> gpui::Div {
        let mut row = div().flex().flex_wrap().gap(ui::sp(4.));
        // Monday first, as schedules read.
        for day in (1..=7u8).map(|d| d % 7) {
            let on = form.days.contains(day);
            let name = t!(
                "automations-schedule-day",
                day = WEEKDAYS[day as usize].to_ascii_lowercase()
            );
            row = row.child(
                ui::chip(("automations-day", day as usize), name, on)
                    .w(px(DAY_W))
                    .h(px(ui::BUTTON_H))
                    .px_0()
                    .justify_center()
                    // action: none, it changes a field of this form.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change(window, cx, |f| f.days = f.days.with(day, !on))
                    })),
            );
        }
        row
    }

    fn event_fields(
        &mut self,
        editor: &Editor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let picked = editor.form.event;
        let mut list = div()
            .id("automations-events")
            .role(Role::RadioGroup)
            .aria_label(t!("automations-when-event"))
            .flex()
            .flex_col()
            .p(ui::sp(4.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border());
        for (i, event) in Happening::EACH.into_iter().enumerate() {
            let on = picked == Some(event);
            let (label, icon_name) = event_label(event);
            let row = div()
                .id(("automations-event", i))
                .map(|d| ui::labelled(d, Role::RadioButton, label.clone()))
                .aria_toggled(ui::toggled(on))
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .h(px(30.))
                .px(ui::sp(8.))
                .rounded(ui::nested(ui::RADIUS_LG, 5.))
                .cursor_pointer()
                .map(ui::focusable)
                .child(ui::radio(on))
                .child(icon(icon_name, 13.).text_color(theme::text_muted()))
                .child(ui::text(
                    Type::Label,
                    if on {
                        theme::content()
                    } else {
                        theme::text_muted()
                    },
                    label,
                ))
                // action: none, it changes a field of this form.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change(window, cx, |f| f.set_event(event))
                }));
            let fields = on
                .then(|| self.event_line(event, editor, window, cx))
                .flatten();
            list = list.child(
                div()
                    .rounded(ui::nested(ui::RADIUS_LG, 5.))
                    .when(on, |d| d.bg(theme::fill_raised()))
                    .child(row)
                    .children(fields.map(|f| {
                        div()
                            .flex()
                            .pr(ui::sp(8.))
                            .pb(ui::sp(8.))
                            // In line with the event's name.
                            .child(div().flex_none().w(px(51.)))
                            .child(f)
                    })),
            );
        }
        list
    }

    /// The fields of the picked event.
    fn event_line(
        &mut self,
        event: Happening,
        editor: &Editor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let form = &editor.form;
        let word = |text: SharedString| ui::text(Type::Label, theme::text_muted(), text);
        let line = div().flex().flex_wrap().items_center().gap(ui::sp(8.));
        let line = match event {
            Happening::Opened => {
                let on = form.by_others;
                line.child(
                    div()
                        .id("automations-by-others")
                        .map(|d| ui::as_switch(d, t!("automations-by-others"), on))
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .rounded(ui::rad(ui::RADIUS))
                        .cursor_pointer()
                        .map(ui::focusable)
                        .child(ui::switch(on))
                        .child(word(t!("automations-by-others")))
                        // action: none, it changes a field of this form.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change(window, cx, |f| f.by_others = !on)
                        })),
                )
            }
            Happening::ChecksFail => return None,
            Happening::ChecksPass | Happening::Merged => line
                .child(word(t!("automations-number")))
                .child(text_field(editor, Field::Number).w(px(100.))),
            Happening::CiFails | Happening::Commits => line
                .child(word(t!("automations-branch")))
                .child(text_field(editor, Field::Branch).w(px(180.))),
            Happening::SessionDone => {
                let title = form.session.as_ref().map(|(_, title)| title.clone());
                line.child(self.select(
                    "automations-session",
                    Menu::Session,
                    Some("message01"),
                    t!("automations-session"),
                    title.map_or_else(|| t!("automations-session-pick"), Into::into),
                    cx,
                ))
            }
        };
        let line = if form.repeats().len() > 1 {
            let once = form.repeat == Repeat::Once;
            let fill = self.glides.repeat.fill(once, usize::from(!once), window);
            let mut track = radio_track("automations-repeat", &fill, t!("automations-repeat"));
            for (i, repeat) in [Repeat::Once, Repeat::EveryTime].into_iter().enumerate() {
                let label = match repeat {
                    Repeat::Once => t!("automations-once"),
                    Repeat::EveryTime => t!("automations-every-time"),
                };
                track = track.child(
                    ui::segment_in(
                        &fill,
                        i,
                        ("automations-repeat", i),
                        None,
                        label,
                        form.repeat == repeat,
                    )
                    // action: none, it changes a field of this form.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change(window, cx, |f| f.repeat = repeat)
                    })),
                );
            }
            line.child(track)
        } else {
            line
        };
        Some(line.into_any_element())
    }

    fn do_section(
        &mut self,
        editor: &Editor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut out = section(t!("automations-do"));
        let one = editor.form.steps.len() == 1;
        for (i, step) in editor.form.steps.iter().enumerate() {
            out = out.child(self.step_card(i, step, one, editor, window, cx));
        }
        out.child(
            div().flex().child(
                ui::button_with(
                    "automations-add-step",
                    Some("add01"),
                    t!("automations-add-step"),
                    ButtonKind::Ghost,
                    true,
                )
                // action: none, it changes a field of this form.
                .on_click(
                    cx.listener(|this, _, window, cx| this.change(window, cx, Form::add_step)),
                ),
            ),
        )
    }

    fn step_card(
        &mut self,
        i: usize,
        step: &StepForm,
        one: bool,
        editor: &Editor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = step.key;
        let form = &editor.form;
        let (kind_name, kind_icon) = kind_label(step.kind);
        let mut head = div()
            .flex()
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(ui::sp(8.))
            .child(self.select(
                ("automations-kind", key),
                Menu::Kind(key),
                Some(kind_icon),
                t!("automations-step-kind", number = i + 1),
                kind_name,
                cx,
            ));
        let mut warns = false;
        if step.kind == Kind::Agent {
            let agent = self.step_agent(form, step);
            let level = self.level(form, agent).cloned().unwrap_or_default();
            let model = step
                .model
                .as_deref()
                .map(|id| super::menus::model_name(agent, id))
                .or(level.model);
            let name = match model {
                Some(model) => format!("{} · {model}", agent.label()),
                None => agent.label().to_string(),
            };
            head = head.child(self.select(
                ("automations-agent", key),
                Menu::Agent(key),
                None,
                t!("automations-step-agent", number = i + 1),
                name.into(),
                cx,
            ));
            warns = level.never_asks;
            head = head.children(level.permission.map(|p| {
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(4.))
                    .when(warns, |d| {
                        d.child(icon("alert-circle", 13.).text_color(theme::attention()))
                    })
                    .child(ui::text(
                        Type::Label,
                        if warns {
                            theme::attention().into()
                        } else {
                            theme::text_subtle()
                        },
                        p,
                    ))
            }));
        }
        let refused = step.kind == Kind::Merge && !form.can_merge();
        let body = if step.kind == Kind::Merge {
            self.merge_method(step, window, cx)
        } else {
            text_field(editor, Field::Step(key, step.kind))
                .when(step.kind == Kind::Agent, |d| {
                    d.h_auto().items_start().py(ui::sp(6.))
                })
                .into_any_element()
        };
        div()
            .id(("automations-step", key))
            .role(Role::Group)
            .aria_label(t!("automations-step", number = i + 1))
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(ui::text(
                        Type::Label,
                        theme::text_subtle(),
                        (i + 1).to_string(),
                    ))
                    .child(head)
                    .when(!one, |d| {
                        d.child(
                            icon_button(
                                ("automations-remove-step", key),
                                "cancel01",
                                13.,
                                t!("automations-remove-step", number = i + 1),
                            )
                            // action: none, it changes a field of this form.
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.change(window, cx, |f| f.remove_step(key));
                                    // The button that had the focus is gone.
                                    this.focus(window, cx);
                                },
                            )),
                        )
                    }),
            )
            .child(body)
            .when(warns, |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::attention().into(),
                    t!("automations-never-asks"),
                ))
            })
            .when(refused, |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::attention().into(),
                    t!("automations-merge-only"),
                ))
            })
            .when(
                step.kind == Kind::Merge && !refused && !self.around.github,
                |d| {
                    d.child(ui::text(
                        Type::Caption,
                        theme::attention().into(),
                        t!("automations-merge-signed-out"),
                    ))
                },
            )
            .into_any_element()
    }

    fn merge_method(
        &mut self,
        step: &StepForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const METHODS: [&str; 3] = ["squash", "merge", "rebase"];
        let key = step.key;
        let at = METHODS.iter().position(|m| *m == step.method).unwrap_or(0);
        let fill = self
            .glides
            .method
            .entry(key)
            .or_default()
            .fill(at, at, window);
        let mut track = radio_track(
            ("automations-merge-methods", key),
            &fill,
            t!("automations-merge-method"),
        );
        for (i, method) in METHODS.into_iter().enumerate() {
            let label = match method {
                "merge" => t!("palette-rule-step-merge"),
                "rebase" => t!("palette-rule-step-rebase"),
                _ => t!("palette-rule-step-squash"),
            };
            let id = SharedString::from(format!("automations-method-{key}-{i}"));
            track = track.child(
                ui::segment_in(&fill, i, id, None, label, i == at)
                    // action: none, it changes a field of this form.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change(window, cx, |f| {
                            if let Some(step) = f.step(key) {
                                step.method = method.into();
                            }
                        })
                    })),
            );
        }
        div().flex().child(track).into_any_element()
    }

    fn where_section(&mut self, editor: &Editor, cx: &mut Context<Self>) -> gpui::Div {
        let form = &editor.form;
        let project = self.project(form.project.as_deref());
        let project_name = match (&form.project, project) {
            (_, Some(p)) => p.name.clone(),
            (Some(path), None) => super::rows::folder_name(path).into(),
            (None, None) => t!("automations-no-project"),
        };
        let gone = super::rows::environment_gone(&form.runs_in, project);
        let place = match &form.runs_in {
            _ if gone => t!("automations-skipped-environment-gone"),
            RunsIn::Main => t!("automations-main-checkout"),
            RunsIn::NewEachTime => t!("automations-place-new"),
            RunsIn::PullRequest => t!("automations-place-pull-request"),
            RunsIn::Environment(_) => self
                .env_of(form)
                .map_or_else(SharedString::default, |e| e.name.clone()),
        };
        let project = self.select(
            "automations-project",
            Menu::Project,
            Some("folder01"),
            t!("automations-project"),
            project_name,
            cx,
        );
        let runs_in = self.select(
            "automations-runs-in",
            Menu::RunsIn,
            Some("git-branch"),
            t!("automations-runs-in"),
            place,
            cx,
        );
        let on = form.place.clone();
        let paired = !self.around.servers.is_empty() || on != Place::ThisComputer;
        let runs_on = paired.then(|| {
            let select = self.select(
                "automations-runs-on",
                Menu::RunsOn,
                Some("computer"),
                t!("automations-runs-on"),
                self.computer(&on),
                cx,
            );
            // Every server says no to it: the reason needs no menu.
            let why = form.fits_server().err().map(|why| hint(why.describe()));
            let select = div().flex().flex_col().gap(ui::sp(4.)).child(select);
            option_line(t!("automations-runs-on"), select.children(why))
        });
        section(t!("automations-where"))
            .child(option_line(t!("automations-project"), project))
            .child(option_line(
                t!("automations-runs-in"),
                div()
                    .track_focus(&editor.place_focus)
                    .rounded(ui::rad(ui::RADIUS))
                    .child(runs_in),
            ))
            .when(form.runs_in == RunsIn::NewEachTime, |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("automations-kept", count = limits::ENVIRONMENTS_KEPT),
                ))
            })
            .children(runs_on)
    }

    fn more_section(&mut self, editor: &Editor, cx: &mut Context<Self>) -> gpui::Div {
        let form = &editor.form;
        let open = editor.more;
        let fold = self.folds.track("automations-options", open);
        let mut options: Vec<AnyElement> = Vec::new();
        for (menu, name) in Menu::OPTIONS {
            if menu == Menu::Ends && !form.waits() {
                continue;
            }
            let name = name.get();
            let value = super::menus::option_label(menu, form);
            let id = SharedString::from(format!("automations-option-{menu:?}"));
            let select = self.select(id, menu, None, name.clone(), value, cx);
            options.push(option_line(name, select).into_any_element());
        }
        let mut out = div().flex().flex_col().child(
            div()
                .id("automations-options")
                .map(|d| ui::labelled(d, Role::Button, t!("automations-options")))
                .aria_expanded(open)
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .py(ui::sp(4.))
                .rounded(ui::rad(ui::RADIUS_SM))
                .cursor_pointer()
                .map(ui::focusable)
                .child(ui::fold_arrow(fold.t, 12.).text_color(theme::text_subtle()))
                .child(ui::heading(t!("automations-options")).flex_none())
                .child(
                    ui::text(
                        Type::Label,
                        theme::text_subtle(),
                        super::menus::options_summary(form),
                    )
                    .min_w_0()
                    .truncate(),
                )
                // action: none, it folds a part of this form.
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(editor) = &mut this.editor {
                        editor.more = !editor.more;
                        cx.notify();
                    }
                })),
        );
        for row in fold.rows(8., options) {
            out = out.child(div().pt(ui::sp(8.)).child(row));
        }
        out
    }
}

// ---- pieces ----

fn section(title: SharedString) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(12.))
        .child(ui::heading(title))
}

fn hint(text: impl Into<SharedString>) -> gpui::Div {
    ui::text(Type::Caption, theme::text_subtle(), text)
}

fn text_field(editor: &Editor, field: Field) -> gpui::Div {
    let input = editor.field(field).cloned();
    ui::field().children(input.map(|i| div().flex_1().min_w_0().child(i)))
}

pub(super) fn labelled_field(name: SharedString, field: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(8.))
        .child(ui::text(Type::Label, theme::text_muted(), name))
        .child(field)
}

fn option_line(name: SharedString, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui::sp(8.))
        .child(
            ui::text(Type::Label, theme::text_muted(), name)
                .w(px(172.))
                .flex_none(),
        )
        .child(control)
}

fn radio_track(
    id: impl Into<gpui::ElementId>,
    fill: &ui::SegmentFill,
    name: SharedString,
) -> gpui::Stateful<gpui::Div> {
    ui::segmented_glide(fill)
        .id(id)
        .role(Role::RadioGroup)
        .aria_label(name)
}

fn event_label(event: Happening) -> (SharedString, &'static str) {
    match event {
        Happening::Opened => (t!("automations-happens-opened"), "git-pull-request"),
        Happening::ChecksFail => (t!("automations-happens-checks-fail"), "activity01"),
        Happening::ChecksPass => (t!("automations-happens-checks-pass"), "activity01"),
        Happening::Merged => (t!("automations-happens-merged"), "git-merge"),
        Happening::CiFails => (t!("automations-happens-ci-fails"), "activity01"),
        Happening::Commits => (t!("automations-happens-commits"), "git-branch"),
        Happening::SessionDone => (t!("automations-happens-session"), "message01"),
    }
}

pub(super) fn kind_label(kind: Kind) -> (SharedString, &'static str) {
    match kind {
        Kind::Agent => (t!("automations-field-agent"), "sparkles"),
        Kind::Command => (t!("automations-field-command"), "computer-terminal01"),
        Kind::Notice => (t!("automations-kind-notice"), "notification01"),
        Kind::Merge => (t!("automations-kind-merge"), "git-merge"),
    }
}
