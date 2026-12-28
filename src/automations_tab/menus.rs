//! The tab's menus, each under the control that opens it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use crate::agent::{AgentKind, Setting, acp_label};
use crate::automation::{IfMissed, IfRunning, Place, RunsIn, TellMe, limits};
use crate::l10n::Text;
use crate::model_default;
use crate::schedule;
use crate::t;
use crate::theme;
use crate::ui::{self, Type, icon, icon_button, motion};

use super::editor::kind_label;
use super::form::{Ends, Form, Kind};
use super::{AutomationsEvent, AutomationsTab, EnvInfo, Question, now};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    /// The tab's own.
    Tab,
    /// The picked automation's.
    Automation,
    /// Of the step with this key.
    Kind(u64),
    Agent(u64),
    Session,
    Project,
    RunsIn,
    RunsOn,
    IfRunning,
    IfMissed,
    TellMe,
    Ends,
}

impl Menu {
    /// The menus of the options under More, with their names.
    pub const OPTIONS: [(Self, Text); 4] = [
        (Self::IfRunning, Text::Key("automations-if-running")),
        (Self::IfMissed, Text::Key("automations-if-missed")),
        (Self::TellMe, Text::Key("automations-tell-me")),
        (Self::Ends, Text::Key("automations-stops-after")),
    ];

    fn width(self) -> f32 {
        match self {
            Self::Tab => 300.,
            Self::Automation => 200.,
            Self::Kind(_) => 330.,
            _ => 300.,
        }
    }

    /// Whether it opens from the right edge of its control.
    fn right(self) -> bool {
        matches!(self, Self::Tab | Self::Automation)
    }
}

type Pick = Box<dyn Fn(&mut Form)>;

impl AutomationsTab {
    pub(super) fn open_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(menu) {
            return self.close_menu(window, cx);
        }
        if self.menu.is_none() {
            self.before_menu = window.focused(cx);
        }
        self.menu = Some(menu);
        window.focus(&self.menu_focus, cx);
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let back = self.before_menu.take();
        window.focus(&back.unwrap_or_else(|| self.focus.clone()), cx);
        cx.notify();
    }

    fn on_menu_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "down" => window.focus_next(cx),
            "up" => window.focus_prev(cx),
            "escape" => self.close_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The ⋯ button of a menu.
    pub(super) fn menu_button(
        &mut self,
        id: &'static str,
        menu: Menu,
        name: SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .relative()
            .flex_none()
            .child(
                icon_button(id, "more-horizontal", 16., name)
                    // action: none, it opens a menu of this tab.
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_menu(menu, window, cx)),
                    ),
            )
            .children(self.menu_under(menu, cx))
    }

    /// A control that shows what is picked and opens the menu to pick from.
    /// `name` is what the choice is about.
    pub(super) fn select(
        &mut self,
        id: impl Into<ElementId>,
        menu: Menu,
        lead: Option<&str>,
        name: SharedString,
        value: SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // In a step's head they are as wide as what they say.
        let small = matches!(menu, Menu::Kind(_) | Menu::Agent(_) | Menu::Session);
        div()
            .relative()
            .min_w_0()
            .when(!small, |d| d.w(px(330.)).max_w_full())
            .child(
                div()
                    .id(id)
                    .role(Role::ComboBox)
                    .aria_label(name)
                    .aria_value(value.clone())
                    .aria_expanded(self.menu == Some(menu))
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(if small { ui::BUTTON_H } else { ui::INPUT_H }))
                    .px(ui::sp(if small { 8. } else { 12. }))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border_strong())
                    .when(!small, |d| d.bg(theme::background()))
                    .cursor_pointer()
                    .map(ui::focusable)
                    .child(ui::hover_fill(
                        motion::Fills::hover(theme::fill_hover()),
                        ui::rad(ui::RADIUS),
                    ))
                    .children(lead.map(|l| icon(l, 13.).text_color(theme::text_muted())))
                    .child(
                        ui::text(Type::Label, theme::content(), value)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(icon("arrow-down01", 12.).text_color(theme::text_subtle()))
                    // action: none, it opens a menu of this form.
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_menu(menu, window, cx)),
                    ),
            )
            .children(self.menu_under(menu, cx))
    }

    /// `menu` when it is open, or on its way out, placed under its control.
    fn menu_under(&self, menu: Menu, cx: &mut Context<Self>) -> Option<AnyElement> {
        let leaving = self.leaving.filter(|(m, _)| *m == menu);
        let panel = if self.menu == Some(menu) {
            let panel = self
                .menu_panel(menu, cx)
                .track_focus(&self.menu_focus)
                .on_key_down(cx.listener(Self::on_menu_key));
            let id = SharedString::from(format!("automations-menu-in-{menu:?}"));
            motion::enter(panel, id, motion::From::Above, 4., motion::FAST).into_any_element()
        } else {
            let (_, t) = leaving?;
            let (opacity, offset) = motion::leave_at(t, motion::From::Above, 4.);
            motion::inert(self.menu_panel(menu, cx).opacity(opacity).mt(px(offset)))
        };
        let corner = if menu.right() {
            gpui::Anchor::TopRight
        } else {
            gpui::Anchor::TopLeft
        };
        Some(
            div()
                .absolute()
                .top(gpui::relative(1.))
                .mt(px(4.))
                .map(|d| {
                    if menu.right() {
                        d.right_0()
                    } else {
                        d.left_0()
                    }
                })
                .child(gpui::deferred(
                    gpui::anchored()
                        .anchor(corner)
                        .snap_to_window_with_margin(px(8.))
                        .child(panel),
                ))
                .into_any_element(),
        )
    }

    fn menu_panel(&self, menu: Menu, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let panel = ui::menu_panel("automations-menu", menu.width())
            .max_h(px(420.))
            .overflow_y_scroll();
        match menu {
            Menu::Tab => panel.child(self.at_once(cx)),
            Menu::Automation => self.automation_menu(panel, cx),
            _ => match &self.menu_form {
                Some(form) => self.choices(menu, form, panel, cx),
                None => panel,
            },
        }
    }

    fn at_once(&self, cx: &mut Context<Self>) -> gpui::Div {
        let n = self.around.at_once;
        let step = |id, icon_name, name, to: usize, on: bool, cx: &mut Context<Self>| {
            icon_button(id, icon_name, 13., name)
                .when(!on, |d| d.opacity(0.4))
                // action: none, a setting of this tab's menu.
                .on_click(cx.listener(move |_, _, _, cx| {
                    if on {
                        cx.emit(AutomationsEvent::AtOnce(to));
                    }
                }))
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .p(ui::sp(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(4.))
                    .child(
                        ui::text(Type::Body, theme::content(), t!("automations-at-once")).flex_1(),
                    )
                    .child(step(
                        "automations-fewer",
                        "minus-sign",
                        t!("automations-at-once-fewer"),
                        n.saturating_sub(1),
                        n > 1,
                        cx,
                    ))
                    .child(
                        ui::text(Type::Mono, theme::content(), n.to_string())
                            .w(px(24.))
                            .text_center(),
                    )
                    .child(step(
                        "automations-more-at-once",
                        "add01",
                        t!("automations-at-once-more"),
                        n + 1,
                        n < limits::MOST_AT_ONCE,
                        cx,
                    )),
            )
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("automations-at-once-note"),
            ))
    }

    fn automation_menu(
        &self,
        panel: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(id) = self.picked else {
            return panel;
        };
        let open = self.is_open(id);
        panel
            .child(
                ui::menu_item(
                    "automation-edit",
                    "pencil-edit02",
                    t!("automations-edit"),
                    false,
                    open,
                )
                .child(ui::shortcut(&["E"]))
                // action: none, it opens the form in this tab.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_menu(window, cx);
                    this.edit(id, false, window, cx);
                })),
            )
            .child(
                ui::menu_item(
                    "automation-duplicate",
                    "copy01",
                    t!("automations-duplicate"),
                    false,
                    true,
                )
                // action: none, it opens the form in this tab.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_menu(window, cx);
                    this.duplicate(id, window, cx);
                })),
            )
            .child(ui::menu_divider())
            .child(
                ui::menu_item(
                    "automation-delete",
                    "delete02",
                    t!("automations-delete"),
                    true,
                    open,
                )
                // action: none, it asks in this tab first.
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.is_open(id) {
                        return;
                    }
                    this.close_menu(window, cx);
                    this.question = Some(Question::Delete);
                    this.pane_scroll.glide_to(0.);
                    cx.notify();
                })),
            )
    }

    /// A menu of the editor: one thing to pick.
    fn choices(
        &self,
        menu: Menu,
        form: &Form,
        mut panel: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut n = 0_usize;
        let mut row = |name: SharedString, on: bool, why_not: Option<SharedString>, pick: Pick| {
            n += 1;
            let enabled = why_not.is_none();
            ui::choice_row(("automations-choice", n), name.clone(), on)
                .when(!enabled, |d| d.opacity(0.5))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(name))
                        .children(
                            why_not.map(|w| ui::text(Type::Caption, theme::text_subtle(), w)),
                        ),
                )
                // action: none, it changes a field of this form.
                .on_click(cx.listener(move |this, _, window, cx| {
                    if enabled {
                        this.change(window, cx, |form| pick(form));
                        this.close_menu(window, cx);
                    }
                }))
        };
        match menu {
            Menu::Tab | Menu::Automation => {}
            Menu::Kind(key) => {
                let now = form.steps.iter().find(|s| s.key == key).map(|s| s.kind);
                for kind in Kind::EACH {
                    let why_not = (kind == Kind::Merge && !form.can_merge())
                        .then(|| t!("automations-merge-only"));
                    panel = panel.child(row(
                        kind_label(kind).0,
                        now == Some(kind),
                        why_not,
                        Box::new(move |f| f.set_kind(key, kind)),
                    ));
                }
            }
            Menu::Agent(key) => {
                let Some(step) = form.steps.iter().find(|s| s.key == key) else {
                    return panel;
                };
                let agent = self.step_agent(form, step);
                let set = move |id: Option<&'static str>| -> Pick {
                    Box::new(move |f| {
                        if let Some(step) = f.step(key) {
                            step.agent = id.map(Into::into);
                            // Another agent does not know this one's models.
                            step.model = None;
                        }
                    })
                };
                panel = panel.child(ui::menu_heading(&t!("automations-field-agent")));
                panel = panel.child(row(
                    t!("automations-agent-environment"),
                    step.agent.is_none(),
                    None,
                    set(None),
                ));
                let offered = AgentKind::all();
                for kind in offered
                    .into_iter()
                    .filter(|k| k.registry_id().is_none() || *k == agent)
                {
                    panel = panel.child(row(
                        kind.label().into(),
                        step.agent.is_some() && agent == kind,
                        None,
                        set(Some(kind.id())),
                    ));
                }
                let models = model_default::choices(agent, &Vec::new(), Setting::Model);
                let models = models.map(|(_, options)| options).unwrap_or_default();
                if !models.is_empty() {
                    panel = panel.child(ui::menu_heading(&t!("automations-model")));
                    panel = panel.child(row(
                        t!("automations-model-environment"),
                        step.model.is_none(),
                        None,
                        Box::new(move |f| {
                            if let Some(step) = f.step(key) {
                                step.model = None;
                            }
                        }),
                    ));
                }
                for option in models.iter().filter(|o| o.disabled.is_none()) {
                    let id = option.id.clone();
                    panel = panel.child(row(
                        acp_label(Setting::Model, &option.id, &models).into(),
                        step.model.as_ref() == Some(&option.id),
                        None,
                        Box::new(move |f| {
                            if let Some(step) = f.step(key) {
                                // A model belongs to its agent, whatever the
                                // environment uses later.
                                step.agent = Some(agent.id().into());
                                step.model = Some(id.clone());
                            }
                        }),
                    ));
                }
            }
            Menu::Session => {
                if self.around.sessions.is_empty() {
                    return panel.child(
                        ui::text(
                            Type::Label,
                            theme::text_subtle(),
                            t!("automations-no-sessions"),
                        )
                        .p(ui::sp(8.)),
                    );
                }
                for (id, title) in &self.around.sessions {
                    let on = form.session.as_ref().is_some_and(|(s, _)| s == id);
                    let session = (id.clone(), title.clone());
                    panel = panel.child(row(
                        title.clone().into(),
                        on,
                        None,
                        Box::new(move |f| f.session = Some(session.clone())),
                    ));
                }
            }
            Menu::Project => {
                for p in &self.around.projects {
                    let path = p.path.clone();
                    panel = panel.child(row(
                        p.name.clone(),
                        form.project.as_ref() == Some(&p.path),
                        None,
                        Box::new(move |f| f.set_project(&path)),
                    ));
                }
            }
            Menu::RunsIn => {
                let mut places = vec![
                    (t!("automations-main-checkout"), RunsIn::Main, None),
                    (t!("automations-place-new"), RunsIn::NewEachTime, None),
                    (
                        t!("automations-place-pull-request"),
                        RunsIn::PullRequest,
                        (!form.about_pull()).then(|| t!("automations-place-pull-only")),
                    ),
                ];
                let envs = self.project(form.project.as_deref()).map(|p| &p.envs);
                let its = |e: &&EnvInfo| match (&form.place, &e.server) {
                    (Place::ThisComputer, _) => !e.main,
                    (Place::Server(id), Some((server, main))) => server == id && !main,
                    (Place::Server(_), None) => false,
                };
                for env in envs.into_iter().flatten().filter(its) {
                    let server = env.server.as_ref().and_then(|(id, _)| self.server(id));
                    let name = match server.filter(|_| form.place == Place::ThisComputer) {
                        // An agent can be started there from here.
                        Some(server) => format!("{} · {}", env.name, server.name).into(),
                        None => env.name.clone(),
                    };
                    places.push((name, RunsIn::Environment(env.path.clone()), None));
                }
                for (name, place, why_not) in places {
                    let on = form.runs_in == place;
                    panel = panel.child(row(
                        name,
                        on,
                        why_not,
                        Box::new(move |f| {
                            f.runs_in = place.clone();
                            f.place_chosen = true;
                        }),
                    ));
                }
            }
            Menu::RunsOn => {
                let here = (Place::ThisComputer, None);
                let servers = self.around.servers.iter();
                let servers = servers.map(|s| (Place::Server(s.id.clone()), s.why_not(form)));
                for (place, why_not) in std::iter::once(here).chain(servers) {
                    let on = form.place == place;
                    panel = panel.child(row(
                        self.computer(&place),
                        on,
                        why_not,
                        Box::new(move |f| f.set_place(place.clone())),
                    ));
                }
            }
            Menu::IfRunning => {
                for v in [IfRunning::Skip, IfRunning::Wait] {
                    let on = form.if_running == v;
                    let pick: Pick = Box::new(move |f| f.if_running = v);
                    panel = panel.child(row(if_running(v), on, None, pick));
                }
            }
            Menu::IfMissed => {
                for v in [IfMissed::Skip, IfMissed::RunOnce] {
                    let on = form.if_missed() == v;
                    let pick: Pick = Box::new(move |f| f.set_if_missed(v));
                    panel = panel.child(row(if_missed(v), on, None, pick));
                }
            }
            Menu::TellMe => {
                for v in [TellMe::Always, TellMe::OnlyProblems, TellMe::Never] {
                    let on = form.tell_me == v;
                    let pick: Pick = Box::new(move |f| f.tell_me = v);
                    panel = panel.child(row(tell_me(v), on, None, pick));
                }
            }
            Menu::Ends => {
                let kept = match form.ends {
                    Ends::At(at) => Some(Ends::At(at)),
                    _ => None,
                };
                let days = Ends::DAYS.map(Ends::Days);
                for v in kept.into_iter().chain([Ends::Never]).chain(days) {
                    let on = form.ends == v;
                    panel = panel.child(row(ends(v), on, None, Box::new(move |f| f.ends = v)));
                }
            }
        }
        panel
    }
}

/// What a model's id is called.
pub(super) fn model_name(agent: AgentKind, id: &str) -> String {
    let options = model_default::choices(agent, &Vec::new(), Setting::Model);
    let options = options.map(|(_, options)| options).unwrap_or_default();
    acp_label(Setting::Model, id, &options)
}

fn if_running(v: IfRunning) -> SharedString {
    match v {
        IfRunning::Skip => t!("automations-skip-run"),
        IfRunning::Wait => t!("automations-wait-for-it"),
    }
}

fn if_missed(v: IfMissed) -> SharedString {
    match v {
        IfMissed::Skip => t!("automations-skip-run"),
        IfMissed::RunOnce => t!("automations-run-when-open"),
    }
}

fn tell_me(v: TellMe) -> SharedString {
    match v {
        TellMe::Always => t!("automations-tell-always"),
        TellMe::OnlyProblems => t!("automations-tell-problems"),
        TellMe::Never => t!("automations-never"),
    }
}

fn ends(v: Ends) -> SharedString {
    match v {
        Ends::Never => t!("automations-never"),
        Ends::At(at) => schedule::when(at, now()).into(),
        Ends::Days(count) => t!("automations-days", count = count),
    }
}

pub(super) fn option_label(menu: Menu, form: &Form) -> SharedString {
    match menu {
        Menu::IfRunning => if_running(form.if_running),
        Menu::IfMissed => if_missed(form.if_missed()),
        Menu::TellMe => tell_me(form.tell_me),
        Menu::Ends => ends(form.ends),
        _ => SharedString::default(),
    }
}

/// What the folded options come down to.
pub(super) fn options_summary(form: &Form) -> SharedString {
    match (form.if_running, form.if_missed()) {
        (IfRunning::Skip, IfMissed::Skip) => t!("automations-options-skips"),
        (IfRunning::Skip, IfMissed::RunOnce) => t!("automations-options-skips-running"),
        (IfRunning::Wait, IfMissed::Skip) => t!("automations-options-skips-missed"),
        (IfRunning::Wait, IfMissed::RunOnce) => t!("automations-options-none"),
    }
}
