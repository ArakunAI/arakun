//! Pop-up menus: the environment menu, setting menus and right-click context menus.

use super::*;
use crate::t;
use crate::ui::Type;

/// The setup menu: one column, wide enough for seven agents in its strip
/// and for five focuses with their icons side by side.
const SETUP_MENU_W: f32 = 380.;
/// Claude offers some twenty models; past this many rows the list scrolls.
const SETUP_LIST_ROWS: usize = 7;
/// The room inside a track of the menu: the menu less its own padding, the
/// section's and the track's.
const SETUP_TRACK_W: f32 = SETUP_MENU_W - 28.;
/// About how wide a letter of a segment's label is, to know whether a row of
/// levels fits before it is drawn.
const SEGMENT_LETTER_W: f32 = 6.5;

/// The fills of the setup menu's segmented rows and of its strip of agents.
#[derive(Default)]
pub(super) struct SetupGlides {
    focus: ui::SegmentGlide<crate::agent::Focus>,
    mode: ui::SegmentGlide<String>,
    autonomy: ui::SegmentGlide<String>,
    agents: ui::SegmentGlide<AgentKind>,
}

impl SetupGlides {
    fn level(&mut self, s: crate::agent::Setting) -> &mut ui::SegmentGlide<String> {
        match s {
            crate::agent::Setting::Autonomy => &mut self.autonomy,
            _ => &mut self.mode,
        }
    }
}

/// How a setting's levels show in the setup menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Levels {
    /// Side by side in one track; the picked one is at this index, which is
    /// past the end when none is picked.
    Segments(usize),
    /// One row each, where the names are too many or too long for a track.
    Rows,
    /// Stops on a slider, for levels that run from less to more; the picked
    /// one is at this index, if any is.
    Slider(Option<usize>),
}

impl Shell {
    /// The environment menu, opened from `at` (see `env_menu_at`). `leaving`
    /// as for `render_menu_layer`.
    pub(super) fn render_env_menu(
        &self,
        at: Option<gpui::Point<Pixels>>,
        viewport_h: f32,
        leaving: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = self.project();
        let pi = self.active_project;
        let from = if at.is_some() {
            ui::motion::From::Below
        } else {
            ui::motion::From::Above
        };
        let menu =
            div()
                .id("env-menu")
                .absolute()
                .map(|d| match at {
                    Some(p) => d
                        .left(p.x)
                        .bottom(px(viewport_h) - p.y)
                        .max_h((p.y - px(12.)).max(px(120.))),
                    None => d
                        .top(px(gap() + 38.))
                        .right(px(gap() + 6.))
                        .max_h(px((viewport_h - gap() - 46.).max(120.))),
                })
                .w(px(280.))
                .overflow_y_scroll()
                .p(crate::ui::sp(4.))
                .flex()
                .flex_col()
                .gap(crate::ui::sp(1.))
                .bg(theme::dialog())
                .border_1()
                .border_color(theme::border())
                .rounded(crate::ui::rad(ui::MENU_RADIUS))
                .shadow_xl()
                .occlude()
                .child(
                    div()
                        .px(crate::ui::sp(8.))
                        .pt(crate::ui::sp(4.))
                        .pb(crate::ui::sp(6.))
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(t!("menu-env-heading", project = &*project.name)),
                )
                .children(project.environments.iter().enumerate().map(|(ei, env)| {
                    let active = ei == project.active_env;
                    div()
                        .id(("env-menu-item", ei))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .h(px(32.))
                        .px(crate::ui::sp(8.))
                        .rounded(ui::menu_row_radius())
                        .cursor_pointer()
                        .ty(Type::Body)
                        .when(active, |d| d.bg(theme::fill_selected()))
                        .hover(|s| s.bg(theme::selection_hover()))
                        .child(
                            icon(
                                if env.is_checkout {
                                    "folder01"
                                } else {
                                    "git-branch"
                                },
                                14.,
                            )
                            .text_color(theme::text_subtle()),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(
                            if env.branch.is_empty() {
                                env.name.clone()
                            } else {
                                env.branch.clone()
                            },
                        ))
                        .child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(t!(
                                    "menu-env-tabs",
                                    tabs = self
                                        .strip
                                        .tabs
                                        .iter()
                                        .filter(|t| t.is_in(&env.path))
                                        .count(),
                                    terminals = env.terminals.len()
                                )),
                        )
                        .child(status_dot(self.env_status(pi, ei, cx)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_env(pi, ei, window, cx)
                        }))
                }))
                .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                .child(
                    div()
                        .id("env-new")
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .h(px(32.))
                        .px(crate::ui::sp(8.))
                        .rounded(ui::menu_row_radius())
                        .cursor_pointer()
                        .ty(Type::Body)
                        .text_color(theme::text_subtle())
                        .hover(|s| s.bg(theme::selection_hover()).text_color(theme::content()))
                        .child(icon("add01", 14.).text_color(theme::text_subtle()))
                        .child(t!("menu-new-env"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_create_env(pi, window, cx)
                        })),
                );
        // Placed by its bottom when it opens above the anchor, where a top
        // margin would not move it.
        let shift = move |d: gpui::Stateful<gpui::Div>, offset: f32| match from {
            ui::motion::From::Below => d.mb(px(-offset)),
            ui::motion::From::Above => d.mt(px(offset)),
        };
        match leaving {
            Some(t) => {
                let (opacity, offset) = ui::motion::leave_at(t, from, 3.);
                ui::motion::inert(shift(menu.opacity(opacity), offset))
            }
            None => menu
                .with_animation(
                    "env-menu-in",
                    gpui::Animation::new(ui::motion::FAST),
                    move |d, t| {
                        let (opacity, offset) = ui::motion::enter_at(t, from, 4.);
                        shift(d.opacity(opacity), offset)
                    },
                )
                .into_any_element(),
        }
    }

    // ---- composer menus: agent, model and permissions -------------------------

    pub(super) fn open_composer_menu(
        &mut self,
        target: MenuTarget,
        at: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.menu_agent = None;
        self.menu_scroll.scroll_to_item(0);
        self.menu_cursor = None;
        self.focus_hover = None;
        self.level_hover = None;
        self.menu_paged = None;
        // The fills start where the picks are, not where they were when the
        // menu last closed.
        *self.setup_glides.borrow_mut() = SetupGlides::default();
        // A server's environment: its models come from the server, which is
        // asked again each time, and the menu fills in as it answers.
        if matches!(target, MenuTarget::Setup) && self.has_projects() && self.env().remote.is_some()
        {
            let session = match self.strip.tabs.get(self.composer_tab()).map(|t| &t.kind) {
                Some(TabKind::Session { id, .. }) => Some(id.to_string()),
                _ => None,
            };
            let path = self.env().path.clone();
            self.servers_ask_settings(&path, session.as_deref());
        }
        self.menu = Some(ContextMenu { target, at });
        cx.notify();
    }

    /// Opens the setup menu with the caret in its search field.
    pub(super) fn open_setup_menu(
        &mut self,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_composer_menu(MenuTarget::Setup, at, cx);
        let input = match &self.setup_search {
            Some((input, _)) => input.clone(),
            None => {
                let input = cx.new(|cx| TextInput::new(t!("menu-setup-search"), cx));
                let sub = cx.subscribe_in(&input, window, Self::on_setup_search);
                self.setup_search = Some((input.clone(), sub));
                input
            }
        };
        self.clear_setup_search(cx);
        window.focus(&input.focus_handle(cx), cx);
    }

    /// Empties the setup menu's search: the shown agent's models are back.
    fn clear_setup_search(&mut self, cx: &mut Context<Self>) {
        if let Some((input, _)) = &self.setup_search {
            input.update(cx, |input, cx| input.clear(cx));
        }
        self.setup_query.clear();
        self.setup_found = Default::default();
        self.menu_cursor = None;
        self.menu_scroll.scroll_to_item(0);
    }

    /// Once the setup menu is closed its search field gives the focus back.
    /// A focused control that is no longer drawn leaves the window with none.
    pub(super) fn release_setup_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = matches!(
            self.menu.as_ref().map(|m| m.target),
            Some(MenuTarget::Setup)
        );
        if !open
            && let Some((input, _)) = &self.setup_search
            && input.focus_handle(cx).is_focused(window)
        {
            self.focus_composer(window, cx);
        }
    }

    fn on_setup_search(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => {
                self.setup_query = input.read(cx).text().trim().to_string();
                self.search_setup(cx);
                self.menu_paged = None;
                // The first match is the one Enter picks.
                self.menu_cursor = self.setup_found.rows().next().map(|_| 0);
                self.menu_scroll.scroll_to_item(0);
                if !self.setup_query.is_empty() {
                    let said = if self.setup_found.total == 0 {
                        t!(
                            "menu-setup-no-match",
                            query = &self.setup_query,
                            count = self.setup_found.searched
                        )
                    } else {
                        t!("menu-setup-matches", count = self.setup_found.total)
                    };
                    self.announce(said.to_string(), cx);
                }
                cx.notify();
            }
            // The shell takes these keys before the field does; where the
            // field's own bindings win, they do the same.
            InputEvent::Up => {
                self.menu_key("up", window, cx);
            }
            InputEvent::Down => {
                self.menu_key("down", window, cx);
            }
            InputEvent::Submit | InputEvent::SubmitAlt => {
                self.menu_key("enter", window, cx);
            }
            InputEvent::Cancel => {
                if !self.menu_key("escape", window, cx) {
                    self.menu = None;
                    cx.notify();
                }
            }
            InputEvent::Complete => {}
        }
    }

    /// Searches the models of every agent the menu offers, the composer's
    /// agent first.
    fn search_setup(&mut self, cx: &App) {
        use crate::agent::model_search::{AgentModels, search};
        let current = self.composer_agent();
        let mut agents = self.menu_agents();
        agents.sort_by_key(|agent| *agent != current);
        let listed: Vec<AgentModels> = agents
            .into_iter()
            .map(|agent| AgentModels {
                agent,
                label: agent.label().to_string(),
                models: self
                    .agent_choices(agent, crate::agent::Setting::Model, cx)
                    .map(|(_, options)| options),
            })
            .collect();
        self.setup_found = search(&self.setup_query, &listed);
    }

    /// Whether the setup menu lists what its search found.
    fn setup_searching(&self) -> bool {
        !self.setup_query.is_empty()
    }

    /// Where row `i` of the search's results is among the list's children,
    /// which have a heading before each agent's rows.
    fn setup_found_item(&self, i: usize) -> usize {
        let mut before = 0;
        for (headings, group) in self.setup_found.groups.iter().enumerate() {
            if i < before + group.hits.len() {
                return i + headings + 1;
            }
            before += group.hits.len();
        }
        i
    }

    /// The permissions chip: Claude's and OpenCode's mode; Droid's autonomy, after
    /// "Spec" when it plans first. True when the agent may act without asking at all.
    pub(super) fn permissions_label(&self, cx: &App) -> Option<(String, bool)> {
        use crate::agent::Setting;
        let current = |s| self.setting_choices(s, cx).map(|(c, _)| c);
        match self.composer_agent() {
            // Claude's mode, Codex's sandbox and approval preset, and Devin's
            // mode: Code, Smart, Ask, Plan or Bypass.
            kind @ (AgentKind::Claude | AgentKind::Codex | AgentKind::Devin) => {
                let label = self.setting_value_label(Setting::Mode, cx)?;
                let mode = current(Setting::Mode).unwrap_or_default();
                Some((label, crate::agent::swarm::never_asks(&kind, &mode)))
            }
            // Build or Plan; what Build may do without asking is OpenCode's own config.
            AgentKind::OpenCode => self
                .setting_value_label(Setting::Mode, cx)
                .map(|l| (l, false)),
            // Grok Build's mode: Agent, Plan or Ask. None of them skips asking.
            AgentKind::GrokBuild => {
                let label = self.setting_value_label(Setting::Mode, cx)?;
                Some((label, false))
            }
            // Antigravity's modes come from agy, and a registry agent's from
            // itself; what each may do without asking is the agent's own setting.
            AgentKind::Antigravity | AgentKind::Registry(_) => self
                .setting_value_label(Setting::Mode, cx)
                .map(|l| (l, false)),
            // It asks before commands and edits; `arakun agent new` sessions don't.
            AgentKind::WorkersAi => None,
            AgentKind::Droid => {
                let Some(autonomy) = self.setting_value_label(Setting::Autonomy, cx) else {
                    // Droid over ACP: its modes carry the autonomy.
                    return self
                        .setting_value_label(Setting::Mode, cx)
                        .map(|l| (l, false));
                };
                let level = current(Setting::Autonomy).unwrap_or_default();
                let auto = if level == "off" {
                    autonomy
                } else {
                    t!("menu-droid-auto", level = &autonomy).to_string()
                };
                let label = if current(Setting::Mode).as_deref() == Some("spec") {
                    t!("menu-droid-spec", autonomy = &auto).to_string()
                } else {
                    auto
                };
                Some((label, level == "high"))
            }
        }
    }

    // ---- what the composer and rail menus can do, for clicks and keys ---------

    /// The agent whose models the setup menu shows.
    fn menu_agent(&self) -> AgentKind {
        self.menu_agent.unwrap_or_else(|| self.composer_agent())
    }

    /// The agents the model menu offers: all of them, or in a server's
    /// environment those the server can start, unless the session can't be
    /// handed over. The composer's own agent is always one of them.
    fn menu_agents(&self) -> Vec<AgentKind> {
        let current = self.composer_agent();
        if !self.can_switch_agent() {
            return vec![current];
        }
        offered_agents(self.server_agents(self.env()), current)
    }

    /// The agents in the model menu's strip: the built-ins, the registry
    /// agents used last, the composer's and the one shown. The rest are under
    /// "More agents…".
    fn strip_agents(&self) -> Vec<AgentKind> {
        strip_from(
            self.menu_agents(),
            &self.used_registry_agents(),
            &[self.composer_agent(), self.menu_agent()],
        )
    }

    /// The registry agents of the latest sessions, newest first, at most
    /// [`USED_IN_STRIP`] of them.
    pub(super) fn used_registry_agents(&self) -> Vec<AgentKind> {
        let mut used: Vec<(u64, AgentKind)> = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .filter(|s| s.agent.registry_id().is_some())
            .map(|s| (s.updated, s.agent))
            .collect();
        used.sort_by_key(|(updated, _)| std::cmp::Reverse(*updated));
        let mut agents: Vec<AgentKind> = Vec::new();
        for (_, agent) in used {
            if !agents.contains(&agent) {
                agents.push(agent);
            }
            if agents.len() == USED_IN_STRIP {
                break;
            }
        }
        agents
    }

    /// The registry agents the menu offers that the strip leaves out.
    fn more_agents(&self) -> bool {
        self.menu_agents().iter().any(|a| a.registry_id().is_some())
    }

    /// Opens "More agents": every registry agent the menu offers, to search.
    pub(super) fn open_agent_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::agent_picker::{AgentPicker, AgentPickerEvent};
        if self.modal_busy(cx) || !self.has_projects() {
            return;
        }
        self.menu = None;
        let offered = self.menu_agents();
        let current = self.composer_agent();
        let picker = cx.new(|cx| AgentPicker::new(&offered, current, window, cx));
        let sub = cx.subscribe_in(
            &picker,
            window,
            |this, _, ev: &AgentPickerEvent, window, cx| match ev {
                AgentPickerEvent::Picked(agent) => {
                    let agent = *agent;
                    this.close_modal(window, cx);
                    this.switch_agent(agent, window, cx);
                }
                AgentPickerEvent::Dismissed => this.close_modal(window, cx),
            },
        );
        self.modal = Some((super::Modal::Agents(picker), sub));
        cx.notify();
    }

    /// The rows the keyboard walks in the open menu, top to bottom. In the
    /// model menu these are the hovered agent's; ← and → change the agent.
    pub(super) fn menu_keys(&self, cx: &App) -> Vec<MenuKey> {
        use crate::agent::{AgentKind, Setting};
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        let choices = |agent: AgentKind, s: Setting| -> Vec<MenuKey> {
            self.agent_choices(agent, s, cx)
                .map(|(_, options)| {
                    options
                        .into_iter()
                        .map(|o| MenuKey::Choice(agent, s, o.id.clone(), o.disabled.is_none()))
                        .collect()
                })
                .unwrap_or_default()
        };
        match menu.target {
            MenuTarget::Setup => {
                let agent = self.menu_agent();
                let current = self.composer_agent();
                let mut keys = if self.setup_searching() {
                    self.setup_found
                        .rows()
                        .map(|(agent, hit)| {
                            MenuKey::Choice(
                                agent,
                                Setting::Model,
                                hit.option.id.clone(),
                                hit.option.disabled.is_none(),
                            )
                        })
                        .collect()
                } else {
                    choices(agent, Setting::Model)
                };
                if self.effort_levels(agent, cx).is_some() {
                    keys.push(MenuKey::Effort(agent));
                }
                if let Some((current, _)) = self.agent_choices(agent, Setting::Fast, cx) {
                    keys.push(MenuKey::Fast(agent, current == "on"));
                }
                keys.push(MenuKey::Reset(agent));
                keys.extend(self.default_key(agent, cx));
                // Enter can move to the agent even before it has models.
                if agent != current {
                    keys.push(MenuKey::Agent(agent));
                }
                if self.setup_focus().is_some() {
                    keys.push(MenuKey::FocusRow);
                }
                if self.setup_swarm() {
                    keys.push(MenuKey::Swarm(self.swarm_on()));
                }
                // The levels are the composer's agent's: while another
                // agent's models show they are out of reach.
                if agent == current {
                    for s in self.permission_sections(cx) {
                        match self.setup_levels(s, cx) {
                            Some(Levels::Segments(_) | Levels::Slider(_)) => {
                                keys.push(MenuKey::LevelRow(current, s))
                            }
                            Some(Levels::Rows) => keys.extend(choices(current, s)),
                            None => {}
                        }
                    }
                }
                keys
            }
            MenuTarget::RailUsage => AgentKind::WITH_PLAN
                .into_iter()
                .map(MenuKey::Rail)
                .chain([MenuKey::OpenUsage])
                .collect(),
            MenuTarget::TreeSort => crate::tab_layout::Sort::ALL
                .into_iter()
                .map(MenuKey::TreeSort)
                .chain([MenuKey::TreeGroup, MenuKey::TreeArchived])
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Does what a row of a composer or rail menu does.
    pub(super) fn menu_run(&mut self, key: MenuKey, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .menu_cursor
            .and_then(|i| self.menu_keys(cx).get(i).cloned());
        self.menu_run_key(key, window, cx);
        // A pick can add or drop rows (another model may have no reasoning
        // levels), so the cursor follows its action, not its old index.
        if let Some(focused) = focused {
            self.menu_cursor = self
                .menu_keys(cx)
                .iter()
                .position(|k| same_action(k, &focused));
        }
        cx.notify();
    }

    fn menu_run_key(&mut self, key: MenuKey, window: &mut Window, cx: &mut Context<Self>) {
        use crate::agent::Setting;
        match key {
            MenuKey::Choice(agent, s, id, enabled) => {
                if enabled {
                    if closes_on_pick(s, agent, self.composer_agent()) {
                        self.menu = None;
                    }
                    self.pick_setting(agent, s, &id, window, cx);
                }
            }
            MenuKey::Effort(agent) => self.step_effort(agent, true, window, cx),
            MenuKey::Fast(agent, on) => {
                self.pick_setting(
                    agent,
                    Setting::Fast,
                    if on { "off" } else { "on" },
                    window,
                    cx,
                );
            }
            MenuKey::Reset(agent) => {
                self.menu = None;
                self.reset_settings(agent, cx);
            }
            MenuKey::Default(agent, default) => self.set_model_default(agent, default, cx),
            MenuKey::Agent(agent) => {
                self.menu = None;
                self.switch_agent(agent, window, cx);
            }
            MenuKey::Rail(agent) => {
                usage_card::set_rail_shows(agent, !usage_card::rail_shows(agent));
                self.save(cx);
            }
            MenuKey::OpenUsage => {
                self.menu = None;
                self.open_usage_tab(window, cx);
            }
            // The tree's menu stays open: the tree changes beside it, and
            // the next row is one click away.
            MenuKey::TreeSort(sort) => self.set_tree_sort(sort, cx),
            MenuKey::TreeGroup => {
                self.drop_pick();
                let layout = crate::tab_layout::current().with(|l| l.group = !l.group);
                self.apply_tab_layout(layout, None, cx);
            }
            MenuKey::TreeArchived => {
                self.drop_pick();
                self.show_settled = !self.show_settled;
            }
            // The menu stays open: the fill glides to the pick, and the
            // model and the permissions are one row away.
            MenuKey::Focus(focus) => {
                if self.has_projects() {
                    self.env_mut().focus = Some(focus);
                    self.save(cx);
                }
            }
            MenuKey::FocusRow => self.step_focus(true, cx),
            // Refused where a session can't lead one: the row says why.
            MenuKey::Swarm(_) => {
                let _ = self.run_action(
                    crate::actions::Act::LeadSwarm,
                    crate::actions::Caller::Person,
                    None,
                    window,
                    cx,
                );
            }
            MenuKey::LevelRow(agent, s) => self.step_level(agent, s, true, window, cx),
        }
    }

    /// Whether the setup menu has the Swarm switch: not on a server, whose
    /// sessions can't lead one yet.
    fn setup_swarm(&self) -> bool {
        self.has_projects() && self.env().remote.is_none() && !self.project().is_remote()
    }

    /// What the next session here is for, while it can still be picked: not
    /// in a session, and not on a server, whose sessions have no focus yet.
    fn setup_focus(&self) -> Option<crate::agent::Focus> {
        (self.has_projects()
            && !self.composer_in_session()
            && self.env().remote.is_none()
            && !self.project().is_remote())
        .then(|| self.project().next_focus(self.env()))
    }

    /// The next (or previous) focus, without wrapping.
    fn step_focus(&mut self, up: bool, cx: &mut Context<Self>) {
        use crate::agent::Focus;
        let Some(now) = self.setup_focus() else {
            return;
        };
        let at = Focus::ALL.iter().position(|f| *f == now).unwrap_or(0);
        let next = if up { at + 1 } else { at.wrapping_sub(1) };
        if let Some(focus) = Focus::ALL.get(next) {
            self.env_mut().focus = Some(*focus);
            self.save(cx);
        }
    }

    /// How the composer's agent's levels of `s` show: `None` without any.
    fn setup_levels(&self, s: crate::agent::Setting, cx: &App) -> Option<Levels> {
        let (now, options) = self.agent_choices(self.composer_agent(), s, cx)?;
        let names: Vec<String> = options.iter().map(|o| level_short(&o.name)).collect();
        let picked = options.iter().position(|o| o.id == now);
        // Autonomy runs from asking first to never asking: a slider says so.
        if s == crate::agent::Setting::Autonomy && options.len() > 1 {
            return Some(Levels::Slider(picked));
        }
        Some(levels_layout(&names, picked))
    }

    /// The next (or previous) level of `agent`'s setting `s`, without wrapping.
    fn step_level(
        &mut self,
        agent: AgentKind,
        s: crate::agent::Setting,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((current, options)) = self.agent_choices(agent, s, cx) else {
            return;
        };
        let usable: Vec<&str> = options
            .iter()
            .filter(|o| o.disabled.is_none())
            .map(|o| o.id.as_str())
            .collect();
        let at = usable.iter().position(|id| *id == current);
        let next = match (at, up) {
            (None, _) => usable.first(),
            (Some(i), true) => usable.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| usable.get(i)),
        };
        if let Some(id) = next.map(|id| id.to_string()) {
            self.pick_setting(agent, s, &id, window, cx);
        }
    }

    /// Shows `agent`'s models in the setup menu; the list comes in from the
    /// side the agent is on.
    fn page_setup(&mut self, agent: AgentKind) {
        let agents = self.strip_agents();
        let at = |a: AgentKind| agents.iter().position(|x| *x == a);
        let side = if at(agent) < at(self.menu_agent()) {
            ui::motion::Side::Left
        } else {
            ui::motion::Side::Right
        };
        self.menu_agent = Some(agent);
        self.menu_paged = Some(side);
        self.menu_cursor = None;
        self.menu_scroll.scroll_to_item(0);
    }

    /// What the model menu's default button does: sets what is shown, or
    /// clears the default that is shown.
    fn default_key(&self, agent: AgentKind, cx: &App) -> Option<MenuKey> {
        let shown = self.default_on_offer(agent, cx)?;
        let is_default = crate::settings::model_default(agent).as_ref() == Some(&shown);
        Some(MenuKey::Default(agent, (!is_default).then_some(shown)))
    }

    /// `agent`'s reasoning levels, when there are two or more to pick from.
    fn effort_levels(
        &self,
        agent: AgentKind,
        cx: &App,
    ) -> Option<(String, Vec<crate::agent::SettingOption>)> {
        use crate::agent::Setting;
        self.agent_choices(agent, Setting::Effort, cx)
            .filter(|(_, options)| options.len() > 1)
    }

    /// The next (or previous) reasoning level of `agent`, without wrapping.
    fn step_effort(
        &mut self,
        agent: AgentKind,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::agent::Setting;
        let Some((current, options)) = self.agent_choices(agent, Setting::Effort, cx) else {
            return;
        };
        let usable: Vec<&str> = options
            .iter()
            .filter(|o| o.disabled.is_none())
            .map(|o| o.id.as_str())
            .collect();
        let at = usable.iter().position(|id| *id == current);
        let next = match (at, up) {
            (None, _) => usable.first(),
            (Some(i), true) => usable.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| usable.get(i)),
        };
        if let Some(id) = next.map(|id| id.to_string()) {
            self.pick_setting(agent, Setting::Effort, &id, window, cx);
        }
    }

    /// Arrows, Enter and Space in a composer or rail menu. True when the key
    /// was the menu's.
    pub(super) fn menu_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = self.menu_keys(cx);
        if keys.is_empty() {
            return false;
        }
        let setup = matches!(
            self.menu.as_ref().map(|m| m.target),
            Some(MenuTarget::Setup)
        );
        let searching = setup && self.setup_searching();
        // The search field has the focus: a space is typed, and with text
        // in it these move its caret.
        if (setup && key == "space")
            || (searching && matches!(key, "left" | "right" | "home" | "end"))
        {
            return false;
        }
        if key == "escape" {
            // Esc empties the search first, and closes the menu after.
            if searching {
                self.clear_setup_search(cx);
                cx.notify();
            }
            return searching;
        }
        let usable = |k: &MenuKey| !matches!(k, MenuKey::Choice(_, _, _, false));
        let step = |from: Option<usize>, down: bool| -> Option<usize> {
            let n = keys.len();
            let mut i = from.map_or(if down { n - 1 } else { 0 }, |i| i.min(n - 1));
            for _ in 0..n {
                i = if down { (i + 1) % n } else { (i + n - 1) % n };
                if usable(&keys[i]) {
                    return Some(i);
                }
            }
            None
        };
        match key {
            "down" | "up" => {
                // The first press lands on the current choice, if there is one.
                self.menu_cursor = match self.menu_cursor {
                    Some(i) => step(Some(i), key == "down"),
                    None => keys
                        .iter()
                        .position(|k| self.menu_key_is_current(k, cx))
                        .or_else(|| step(None, key == "down")),
                };
            }
            "home" => self.menu_cursor = step(None, true),
            "end" => self.menu_cursor = step(None, false),
            "left" | "right" if setup => {
                let right = key == "right";
                match self.menu_cursor.and_then(|i| keys.get(i)) {
                    Some(MenuKey::Effort(agent)) => {
                        self.step_effort(*agent, right, window, cx);
                    }
                    Some(MenuKey::FocusRow) => self.step_focus(right, cx),
                    Some(MenuKey::LevelRow(agent, s)) => {
                        self.step_level(*agent, *s, right, window, cx);
                    }
                    // Anywhere else they page through the agents.
                    _ => {
                        let agents = self.strip_agents();
                        let n = agents.len();
                        let at = agents
                            .iter()
                            .position(|a| *a == self.menu_agent())
                            .unwrap_or(0);
                        let next = agents[if right {
                            (at + 1) % n
                        } else {
                            (at + n - 1) % n
                        }];
                        self.page_setup(next);
                        // Wrapping around, it still comes from the key's side.
                        self.menu_paged = Some(if right {
                            ui::motion::Side::Right
                        } else {
                            ui::motion::Side::Left
                        });
                    }
                }
            }
            "right" => return true,
            "enter" | "space" => {
                if let Some(k) = self.menu_cursor.and_then(|i| keys.get(i)).cloned() {
                    self.menu_run(k, window, cx);
                }
            }
            _ => return false,
        }
        if setup
            && let Some(i) = self.menu_cursor
            && matches!(
                keys.get(i),
                Some(MenuKey::Choice(_, crate::agent::Setting::Model, ..))
            )
        {
            let i = if searching {
                self.setup_found_item(i)
            } else {
                i
            };
            self.menu_scroll.scroll_to_item(i);
        }
        cx.notify();
        true
    }

    fn menu_key_is_current(&self, k: &MenuKey, cx: &App) -> bool {
        match k {
            MenuKey::Choice(agent, s, id, _) => self
                .agent_choices(*agent, *s, cx)
                .is_some_and(|(c, _)| c == *id),
            MenuKey::TreeSort(sort) => self.tree_menu_sort() == Some(*sort),
            _ => false,
        }
    }

    /// Whether the keyboard is on row `i` of the menu, in `menu_keys` order.
    fn menu_focus(&self, i: usize) -> bool {
        self.menu_cursor == Some(i)
    }

    fn permission_sections(&self, cx: &App) -> Vec<crate::agent::Setting> {
        use crate::agent::Setting;
        match self.composer_agent() {
            AgentKind::Claude
            | AgentKind::OpenCode
            | AgentKind::Codex
            | AgentKind::Devin
            | AgentKind::GrokBuild
            | AgentKind::Antigravity
            | AgentKind::Registry(_) => vec![Setting::Mode],
            AgentKind::WorkersAi => Vec::new(),
            AgentKind::Droid => [Setting::Mode, Setting::Autonomy]
                .into_iter()
                .filter(|s| self.setting_choices(*s, cx).is_some())
                .collect(),
        }
    }

    /// Which providers the rail's usage card shows; the Usage tab keeps them all.
    pub(super) fn render_rail_usage_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::agent::AgentKind;
        ui::menu_panel("rail-usage-menu", 220.)
            .child(ui::menu_heading(&t!("menu-rail-usage-heading")))
            .children(
                AgentKind::WITH_PLAN
                    .into_iter()
                    .enumerate()
                    .map(|(i, agent)| {
                        ui::switch_row(
                            ("rail-usage-opt", i),
                            agent.label(),
                            usage_card::rail_shows(agent),
                        )
                        .when(self.menu_focus(i), |d| d.bg(theme::fill_hover()))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.menu_run(MenuKey::Rail(agent), window, cx)
                            },
                        ))
                    }),
            )
            .child(ui::menu_divider())
            .child(
                ui::menu_item(
                    "rail-usage-open",
                    "dashboard-square01",
                    t!("menu-rail-usage-open"),
                    false,
                    true,
                )
                .when(self.menu_focus(AgentKind::WITH_PLAN.len()), |d| {
                    d.bg(theme::fill_hover())
                })
                .on_click(
                    cx.listener(|this, _, window, cx| {
                        this.menu_run(MenuKey::OpenUsage, window, cx)
                    }),
                ),
            )
    }

    /// The tree's menu: the order of its sessions, the two switches for
    /// what it lists, and which projects the order goes to. Settings has the
    /// order and the grouping too, and the end of the tree shows the archived
    /// sessions as well. On Select projects the list of projects opens beside it.
    pub(super) fn render_tree_sort_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::tab_layout::Sort;
        let layout = crate::tab_layout::current();
        let orders = Sort::ALL.len();
        let shown = self.tree_menu_sort();
        let select = self.rail.tree_sort_select && layout.group;
        let picked = self.tree_sort_picked().len();
        let menu = ui::menu_panel("tree-sort-menu", 240.)
            .child(ui::menu_heading(&t!("menu-tree-sort-heading")))
            .children(Sort::ALL.into_iter().enumerate().map(|(i, sort)| {
                ui::choice_row(("tree-sort-order", i), sort.label(), shown == Some(sort))
                    .child(div().flex_1().child(sort.label()))
                    .child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(sort.hint()),
                    )
                    .when(self.menu_focus(i), |d| d.bg(theme::fill_hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu_run(MenuKey::TreeSort(sort), window, cx)
                    }))
            }))
            .child(ui::menu_divider())
            .child(
                ui::switch_row("tree-sort-group", &t!("menu-tree-sort-group"), layout.group)
                    .when(self.menu_focus(orders), |d| d.bg(theme::fill_hover()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.menu_run(MenuKey::TreeGroup, window, cx)
                    })),
            )
            .child(
                ui::switch_row(
                    "tree-sort-archived",
                    &t!("menu-tree-sort-archived"),
                    self.show_settled,
                )
                .when(self.menu_focus(orders + 1), |d| d.bg(theme::fill_hover()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.menu_run(MenuKey::TreeArchived, window, cx)
                })),
            )
            // Without project headings there is one list, so one order.
            .when(layout.group, |d| {
                let label = if select && picked > 0 {
                    t!("menu-tree-sort-picked", count = picked)
                } else {
                    t!("menu-tree-sort-select")
                };
                d.child(ui::menu_divider())
                    .child(ui::menu_heading(&t!("menu-tree-sort-applies")))
                    .child(
                        div().px(crate::ui::sp(4.)).pb(crate::ui::sp(4.)).child(
                            ui::segmented()
                                .w_full()
                                .child(
                                    ui::segment(
                                        "tree-sort-all",
                                        None,
                                        t!("menu-tree-sort-all"),
                                        !select,
                                    )
                                    .flex_1()
                                    .justify_center()
                                    .on_click(cx.listener(
                                        |this, _, _, cx| this.set_tree_sort_scope(false, cx),
                                    )),
                                )
                                .child(
                                    ui::segment("tree-sort-select", None, label, select)
                                        .flex_1()
                                        .justify_center()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_tree_sort_scope(true, cx)
                                        })),
                                ),
                        ),
                    )
            });
        div()
            .flex()
            .items_start()
            .gap(crate::ui::sp(4.))
            .child(menu)
            .when(select, |d| d.child(self.render_tree_sort_projects(cx)))
    }

    /// The projects Applies to › Select projects… can give an order of
    /// their own, each with a tick.
    fn render_tree_sort_projects(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let all = crate::tab_layout::current().sort;
        let picked = self.tree_sort_picked();
        let note = match (picked.len(), self.tree_menu_sort()) {
            (0, _) => t!("menu-tree-sort-note-none"),
            (n, Some(sort)) => t!(
                "menu-tree-sort-note",
                count = n,
                order = sort.label().to_string(),
                rest = all.label().to_string()
            ),
            (n, None) => t!(
                "menu-tree-sort-note-own",
                count = n,
                rest = all.label().to_string()
            ),
        };
        ui::menu_panel("tree-sort-projects", 230.)
            .child(ui::menu_heading(&t!("menu-tree-sort-projects")))
            .children(self.projects.iter().enumerate().map(|(pi, project)| {
                let on = project.sort.is_some();
                let logo: Hsla = gpui::rgb(project.logo).into();
                div()
                    .id(("tree-sort-project", pi))
                    .role(gpui::Role::MenuItemCheckBox)
                    .aria_label(project.name.clone())
                    .aria_toggled(ui::toggled(on))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(10.))
                    .h(px(ui::MENU_ROW_H))
                    .px(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .ty(Type::Body)
                    .text_color(theme::text())
                    .cursor_pointer()
                    .map(ui::focusable)
                    .hover(|d| d.bg(theme::fill_hover()))
                    .child(ui::check_box(on))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(14.))
                            .child(ui::project_badge(
                                project.icon_file(),
                                project.icon,
                                1.25,
                                logo,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(project.name.clone()),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_tree_sort_project(pi, cx)),
                    )
            }))
            .child(ui::menu_divider())
            .child(
                div()
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(note),
            )
    }

    /// One panel for what the next prompt runs with: the shown agent's
    /// models, its reasoning level and fast mode, what the session is for,
    /// what the agent may do without asking, and the agents in a strip at
    /// the bottom. The menu opens upward, so the strip sits by the chip.
    /// Picking another agent's model moves the composer to it.
    pub(super) fn render_setup_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use super::composer::{focus_hint, focus_icon, focus_label};
        use crate::agent::{Focus, Setting};
        let current = self.composer_agent();
        let shown = self.menu_agent();
        let agents = self.strip_agents();
        let more = self.more_agents();
        let in_session = self.composer_in_session();
        let keys = self.menu_keys(cx);
        // Whether the keyboard is on the row that does `key`.
        let on = |key: &MenuKey| {
            self.menu_cursor
                .and_then(|i| keys.get(i))
                .is_some_and(|k| same_action(k, key))
        };
        let searching = self.setup_searching();
        let models = if searching {
            self.found_rows(cx)
        } else {
            self.choice_rows(shown, Setting::Model, false, 0, cx)
        };
        let n_models = models.len();
        let effort = self.effort_levels(shown, cx);
        let fast = self
            .agent_choices(shown, Setting::Fast, cx)
            .map(|(c, _)| c == "on");
        let default = self.default_key(shown, cx);
        let switch_label = if in_session {
            t!("menu-model-continue", agent = shown.label())
        } else {
            t!("menu-model-use", agent = shown.label())
        };

        let heading = div()
            .flex()
            .items_center()
            .justify_between()
            .pr(crate::ui::sp(8.))
            .child(ui::menu_heading(&if searching {
                t!("menu-setup-results")
            } else {
                t!("menu-model-heading", agent = shown.label())
            }))
            .when(shown != current && !searching, |d| {
                d.child(
                    div()
                        .pt(crate::ui::sp(3.))
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(t!("menu-model-switches")),
                )
            });

        let models = if n_models == 0 {
            div()
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(6.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(if searching {
                    t!(
                        "menu-setup-no-match",
                        query = &self.setup_query,
                        count = self.setup_found.searched
                    )
                } else {
                    t!("menu-model-empty", agent = shown.label())
                })
        } else {
            // In a short window the list gives way first: it scrolls anyway.
            div().flex().flex_col().min_h(px(0.)).child(
                div()
                    .id("model-list")
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(1.))
                    .max_h(px(SETUP_LIST_ROWS as f32 * (ui::MENU_ROW_H + 1.)))
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.menu_scroll)
                    .children(models),
            )
        };
        let shown_ix = agents.iter().position(|a| *a == shown).unwrap_or(0);
        // Paged to, the list comes in from the side its agent is on. It
        // fades once when it turns into results or back; a keystroke in a
        // search moves nothing.
        let models = match self.menu_paged {
            None => ui::motion::fade_in(
                models,
                ("setup-list", usize::from(searching)),
                ui::motion::FAST,
            )
            .into_any_element(),
            Some(side) => ui::motion::enter_from_side(
                models,
                ("setup-models", shown_ix),
                side,
                12.,
                ui::motion::FAST,
            )
            .into_any_element(),
        };
        let search = self.setup_search.as_ref().map(|(input, _)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(ui::INPUT_H))
                .mb(crate::ui::sp(4.))
                .px(crate::ui::sp(8.))
                .rounded(ui::menu_row_radius())
                .border_1()
                .border_color(theme::border())
                .bg(theme::background())
                .ty(Type::Body)
                .child(icon("search01", 14.).text_color(theme::text_subtle()))
                .child(input.clone())
                // With nothing typed there is no caret to move: the field
                // would take ← and → for it, so they page the agents here.
                .capture_action(cx.listener(|this, _: &crate::input::Left, window, cx| {
                    if !this.setup_searching() && this.menu_key("left", window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(|this, _: &crate::input::Right, window, cx| {
                    if !this.setup_searching() && this.menu_key("right", window, cx) {
                        cx.stop_propagation();
                    }
                }))
        });

        let effort_row = effort.map(|(now, options)| {
            self.render_effort_row(shown, &now, options, on(&MenuKey::Effort(shown)), cx)
        });

        // Fast mode and reset share a row: both are small and rarely used.
        let settings_row = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(4.))
            .when_some(fast, |d, fast_on| {
                d.child(
                    div()
                        .id("model-fast")
                        .role(gpui::Role::Switch)
                        .aria_label(Setting::Fast.label())
                        .aria_toggled(crate::ui::toggled(fast_on))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .h(px(ui::MENU_ROW_H))
                        .px(crate::ui::sp(8.))
                        .rounded(ui::menu_row_radius())
                        .cursor_pointer()
                        .map(crate::ui::focusable)
                        .ty(Type::Body)
                        .text_color(theme::text())
                        .hover(|d| d.bg(theme::fill_hover()))
                        .when(on(&MenuKey::Fast(shown, fast_on)), |d| {
                            d.bg(theme::fill_hover())
                        })
                        .child(icon("flash", 13.).text_color(if fast_on {
                            theme::text()
                        } else {
                            theme::text_subtle()
                        }))
                        .child(Setting::Fast.label())
                        .child(ui::switch(fast_on))
                        .tooltip(ui::tip_text(t!("menu-model-fast-tip")))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.menu_run(MenuKey::Fast(shown, fast_on), window, cx)
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                ui::menu_item("model-reset", "undo", t!("menu-model-reset"), false, true)
                    .ty(Type::Label)
                    .when(on(&MenuKey::Reset(shown)), |d| d.bg(theme::fill_hover()))
                    .tooltip(ui::tip_text(t!("menu-model-reset-tip")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu_run(MenuKey::Reset(shown), window, cx)
                    })),
            );

        let default_row = default.map(|key| {
            let (label, tip) = match &key {
                MenuKey::Default(_, None) => (
                    t!("menu-model-clear-default"),
                    t!("menu-model-clear-default-tip"),
                ),
                _ => (
                    t!("menu-model-set-default"),
                    t!("menu-model-set-default-tip", agent = shown.label()),
                ),
            };
            ui::menu_item("model-default", "pin", label, false, true)
                .when(on(&key), |d| d.bg(theme::fill_hover()))
                .tooltip(ui::tip_text(tip))
                // action: none, a setting, as Enter on the row does
                .on_click(
                    cx.listener(move |this, _, window, cx| this.menu_run(key.clone(), window, cx)),
                )
        });

        let focus_row = self.setup_focus().map(|now| {
            let index = Focus::ALL.iter().position(|f| *f == now).unwrap_or(0);
            let fill = self
                .setup_glides
                .borrow_mut()
                .focus
                .fill(now, index, window);
            let track = ui::segmented_glide(&fill).w_full().children(
                Focus::ALL.into_iter().enumerate().map(|(i, focus)| {
                    ui::segment_in(
                        &fill,
                        i,
                        ("setup-focus", i),
                        Some(focus_icon(focus)),
                        focus_label(focus),
                        focus == now,
                    )
                    .flex_1()
                    .justify_center()
                    .aria_description(focus_hint(focus))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.focus_hover = Some(focus);
                        } else if this.focus_hover == Some(focus) {
                            // The next segment's enter can come before this one's leave.
                            this.focus_hover = None;
                        } else {
                            return;
                        }
                        cx.notify();
                    }))
                    // action: none, picks for the open composer, as the arrow keys on the row do
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu_run(MenuKey::Focus(focus), window, cx)
                    }))
                }),
            );
            setup_section(
                "setup-focus-meaning",
                "sparkles",
                false,
                t!("menu-setup-focus"),
                Some(focus_hint(self.focus_hover.unwrap_or(now))),
                on(&MenuKey::FocusRow),
                track,
            )
        });

        let swarm_row = self.setup_swarm().then(|| {
            let swarm_on = self.swarm_on();
            let line = t!(
                "menu-setup-swarm-line",
                count = crate::agent::swarm::limits().at_once
            );
            let row = ui::switch_row("setup-swarm", &t!("menu-setup-swarm-lead"), swarm_on)
                .aria_description(line.clone())
                .on_click(cx.listener(|this, _, window, cx| {
                    let _ = this.run_action(
                        crate::actions::Act::LeadSwarm,
                        crate::actions::Caller::Person,
                        None,
                        window,
                        cx,
                    );
                }));
            setup_section(
                "setup-swarm-meaning",
                "steering",
                false,
                t!("menu-setup-swarm"),
                Some(line),
                on(&MenuKey::Swarm(swarm_on)),
                row,
            )
        });

        let sections = self.permission_sections(cx);
        let one_section = sections.len() == 1;
        let mut level_rows: Vec<AnyElement> = Vec::new();
        for s in sections {
            let Some((now, options)) = self.agent_choices(current, s, cx) else {
                continue;
            };
            let label: SharedString = if one_section {
                t!("menu-setup-permissions")
            } else {
                s.label().into()
            };
            let never_asks = level_never_asks(current, s, &now);
            let section_icon = if never_asks {
                "shield-alert"
            } else if s == Setting::Autonomy {
                "gauge"
            } else {
                "square-lock02"
            };
            let layout = self.setup_levels(s, cx);
            if let Some(Levels::Slider(picked)) = layout {
                let said = picked.and_then(|i| options.get(i));
                let meaning = said.map(|o| match o.disabled.as_ref().or(o.description.as_ref()) {
                    Some(text) => format!("{} · {text}", o.name),
                    None => o.name.clone(),
                });
                let key = MenuKey::LevelRow(current, s);
                level_rows.push(
                    setup_section(
                        "setup-autonomy-meaning",
                        section_icon,
                        never_asks,
                        label.clone(),
                        meaning.map(SharedString::from),
                        on(&key),
                        div()
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(2.))
                            .child(self.level_slider(
                                "setup-autonomy",
                                current,
                                s,
                                label,
                                &options,
                                picked,
                                never_asks,
                                cx,
                            ))
                            // The stops by name, under where each one is.
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .px(crate::ui::sp(2.))
                                    .ty(Type::Caption)
                                    .children(options.iter().enumerate().map(|(i, o)| {
                                        div()
                                            .text_color(if Some(i) != picked {
                                                theme::text_faint()
                                            } else if never_asks {
                                                theme::warn().into()
                                            } else {
                                                theme::text()
                                            })
                                            .child(level_short(&o.name))
                                    })),
                            ),
                    )
                    .into_any_element(),
                );
                continue;
            }
            let Some(Levels::Segments(index)) = layout else {
                // Where the keyboard's order has this setting's first row.
                let offset = keys
                    .iter()
                    .position(|k| matches!(k, MenuKey::Choice(_, ks, ..) if *ks == s))
                    .unwrap_or(usize::MAX - options.len());
                level_rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(crate::ui::sp(1.))
                        .child(ui::menu_heading(&label))
                        .children(self.choice_rows(current, s, true, offset, cx))
                        .into_any_element(),
                );
                continue;
            };
            let said = self
                .level_hover
                .as_ref()
                .filter(|(hs, _)| *hs == s)
                .and_then(|(_, id)| options.iter().find(|o| o.id == *id))
                .or(options.get(index));
            let meaning = said
                .and_then(|o| o.disabled.clone().or(o.description.clone()))
                .map(SharedString::from);
            let fill = self
                .setup_glides
                .borrow_mut()
                .level(s)
                .fill(now.clone(), index, window);
            let track =
                ui::segmented_glide(&fill)
                    .w_full()
                    .children(options.iter().enumerate().map(|(i, o)| {
                        let enabled = o.disabled.is_none();
                        let key = MenuKey::Choice(current, s, o.id.clone(), enabled);
                        let id = o.id.clone();
                        ui::segment_in(
                            &fill,
                            i,
                            ("setup-level", s as usize * 100 + i),
                            None,
                            level_short(&o.name),
                            o.id == now,
                        )
                        .flex_1()
                        .justify_center()
                        .when(level_never_asks(current, s, &o.id), |d| {
                            d.text_color(theme::warn())
                        })
                        .when(!enabled, |d| d.opacity(0.45).cursor_default())
                        // gpui has no disabled state to give screen readers; the
                        // reason says the level is out of reach.
                        .when_some(o.disabled.clone().or(o.description.clone()), |d, text| {
                            d.aria_description(text)
                        })
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            let here = this
                                .level_hover
                                .as_ref()
                                .is_some_and(|(hs, hid)| *hs == s && *hid == id);
                            if *over && !here {
                                this.level_hover = Some((s, id.clone()));
                            } else if !*over && here {
                                this.level_hover = None;
                            } else {
                                return;
                            }
                            cx.notify();
                        }))
                        .when(enabled, |d| {
                            // action: none, a setting, as the arrow keys on the row do
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                this.menu_run(key.clone(), window, cx)
                            }))
                        })
                    }));
            level_rows.push(
                setup_section(
                    "setup-mode-meaning",
                    section_icon,
                    never_asks,
                    label,
                    meaning,
                    on(&MenuKey::LevelRow(current, s)),
                    track,
                )
                .into_any_element(),
            );
        }
        // The levels are the composer's agent's. While another agent's
        // models show they stay where they are, dimmed and out of reach.
        let levels = (!level_rows.is_empty()).then(|| {
            let rows = div().flex().flex_col().children(level_rows);
            if shown == current {
                rows.into_any_element()
            } else {
                ui::motion::inert(rows.opacity(0.45))
            }
        });

        let agent_strip = (agents.len() > 1 || more).then(|| {
            let fill = self
                .setup_glides
                .borrow_mut()
                .agents
                .fill(shown, shown_ix, window);
            div()
                .relative()
                .flex()
                .items_center()
                .gap(crate::ui::sp(2.))
                .px(crate::ui::sp(2.))
                .child(fill.measure_track())
                // The fill glides to the agent whose models show.
                .when_some(fill.at(), |d, at| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(at.pos))
                            .w(px(at.len))
                            .h(px(ui::MENU_ROW_H))
                            .rounded(ui::menu_row_radius())
                            .bg(theme::fill_selected()),
                    )
                })
                .children(agents.into_iter().enumerate().map(|(i, agent)| {
                    let mut tip = match self.agent_value_label(agent, Setting::Model, cx) {
                        Some(m) => format!("{} · {m}", agent.label()),
                        None => agent.label().to_string(),
                    };
                    if let Some(formerly) = agent.formerly() {
                        tip = format!("{tip} · {formerly}");
                    }
                    div()
                        .id(gpui::SharedString::from(format!(
                            "model-agent-{}",
                            agent.id()
                        )))
                        .role(gpui::Role::Tab)
                        .aria_label(agent.label())
                        .aria_selected(agent == shown)
                        .relative()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .h(px(ui::MENU_ROW_H))
                        .rounded(ui::menu_row_radius())
                        .cursor_pointer()
                        .when(agent != shown, |d| d.hover(|d| d.bg(theme::fill_hover())))
                        // Before the strip was drawn once nobody knows where
                        // the fill goes, and the tab draws its own.
                        .when(agent == shown && !fill.gliding(), |d| {
                            d.bg(theme::fill_selected())
                        })
                        .child(fill.measure(i))
                        .child(agent.icon(16.))
                        // The agent the composer uses now: a dot under its icon.
                        .when(agent == current, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom(px(1.))
                                    .size(px(3.))
                                    .rounded_full()
                                    .bg(theme::text_muted()),
                            )
                        })
                        .tooltip(ui::tip_text(tip))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // From a search it goes back to this agent's models.
                            let searching = this.setup_searching();
                            if searching {
                                this.clear_setup_search(cx);
                            }
                            if searching || this.menu_agent() != agent {
                                this.page_setup(agent);
                                cx.notify();
                            }
                        }))
                }))
                .when(more, |d| {
                    d.child(
                        ui::icon_button(
                            "model-more-agents",
                            "more-horizontal",
                            16.,
                            t!("menu-model-more"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            let _ = this.run_action(
                                crate::actions::Act::MoreAgents,
                                crate::actions::Caller::Person,
                                None,
                                window,
                                cx,
                            );
                        })),
                    )
                })
        });

        let below = focus_row.is_some() || swarm_row.is_some() || levels.is_some();
        // In a window too short for it the menu scrolls.
        ui::menu_panel("setup-menu", SETUP_MENU_W)
            .min_h_0()
            .overflow_y_scroll()
            .children(search)
            .child(heading)
            .child(models)
            .child(ui::menu_divider())
            .children(effort_row)
            .child(settings_row)
            .children(default_row)
            .when(shown != current, |d| {
                d.child(
                    ui::menu_item("model-switch", "arrow-right01", switch_label, false, true)
                        .when(on(&MenuKey::Agent(shown)), |d| d.bg(theme::fill_hover()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.menu_run(MenuKey::Agent(shown), window, cx)
                        })),
                )
            })
            .when(below, |d| d.child(ui::menu_divider()))
            .children(focus_row)
            .children(swarm_row)
            .children(levels)
            .when_some(agent_strip, |d, strip| {
                d.child(ui::menu_divider()).child(strip)
            })
    }

    /// What the search found as rows: each agent's name, then its models
    /// with the typed letters in semibold. The row the keys are on says what
    /// picking it does when it is another agent's.
    fn found_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::agent::Setting;
        let current = self.composer_agent();
        let in_use = self
            .agent_choices(current, Setting::Model, cx)
            .map(|(id, _)| id);
        let in_session = self.composer_in_session();
        let strong = gpui::HighlightStyle {
            font_weight: Some(gpui::FontWeight::SEMIBOLD),
            color: Some(theme::content()),
            ..Default::default()
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut i = 0;
        for group in &self.setup_found.groups {
            let agent = group.agent;
            rows.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(6.))
                    .pb(crate::ui::sp(2.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(agent.icon(13.))
                    .child(agent.label())
                    .when(group.hits.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(theme::text_faint())
                                .child(t!("menu-model-empty", agent = agent.label())),
                        )
                    })
                    .into_any_element(),
            );
            for hit in &group.hits {
                let o = &hit.option;
                let enabled = o.disabled.is_none();
                let key = MenuKey::Choice(agent, Setting::Model, o.id.clone(), enabled);
                let focused = self.menu_focus(i);
                let note = if let Some(why) = &o.disabled {
                    Some(why.clone())
                } else if focused && agent != current {
                    Some(if in_session {
                        t!("menu-setup-continues", agent = agent.label()).to_string()
                    } else {
                        t!("menu-setup-uses", agent = agent.label()).to_string()
                    })
                } else {
                    o.detail.clone()
                };
                let marks: Vec<_> = hit.marks.iter().map(|r| (r.clone(), strong)).collect();
                rows.push(
                    ui::choice_row(
                        ("found", i),
                        format!("{} · {}", o.name, agent.label()),
                        agent == current && in_use.as_deref() == Some(o.id.as_str()),
                    )
                    .flex_none()
                    .when(focused, |d| d.bg(theme::fill_hover()))
                    .when(!enabled, |d| d.opacity(0.45).cursor_default())
                    .when_some(note.clone(), |d, text| d.aria_description(text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(gpui::StyledText::new(o.name.clone()).with_highlights(marks)),
                    )
                    .when_some(note, |d, note| {
                        d.child(
                            div()
                                .flex_none()
                                .max_w(px(160.))
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(note),
                        )
                    })
                    .when(enabled, |d| {
                        // action: none, a setting, as Enter on the row does
                        d.on_click(cx.listener(move |this, _, window, cx| {
                            this.menu_run(key.clone(), window, cx)
                        }))
                    })
                    .into_any_element(),
                );
                i += 1;
            }
        }
        rows
    }

    /// The reasoning level as a slider with a stop per level, in the agent's
    /// order, and the level's name at its end.
    fn render_effort_row(
        &self,
        agent: AgentKind,
        now: &str,
        options: Vec<crate::agent::SettingOption>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::agent::Setting;
        let picked = options.iter().position(|o| o.id == now);
        let label = picked.map(|i| effort_short(&options[i].id, &options[i].name));
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(ui::MENU_ROW_H))
            .px(crate::ui::sp(8.))
            .rounded(ui::menu_row_radius())
            .ty(Type::Body)
            .text_color(theme::text())
            .when(focused, |d| d.bg(theme::fill_hover()))
            .child(icon("ai-idea", 13.).text_color(theme::text_subtle()))
            .child(div().flex_none().child(t!("menu-model-reasoning")))
            .child(div().flex_1().child(self.level_slider(
                "model-effort",
                agent,
                Setting::Effort,
                t!("menu-model-reasoning"),
                &options,
                picked,
                false,
                cx,
            )))
            .child(
                div()
                    .flex_none()
                    .w(px(40.))
                    .text_right()
                    .ty(Type::Label)
                    .text_color(theme::text_muted())
                    .children(label),
            )
            .into_any_element()
    }

    /// A slider with a stop per level of `agent`'s setting `s`: a click or a
    /// drag picks the nearest level that can be picked. `name` and the level
    /// are what screen readers call it; `warn` fills it in the warning color.
    #[allow(clippy::too_many_arguments)]
    fn level_slider(
        &self,
        id: &'static str,
        agent: AgentKind,
        s: crate::agent::Setting,
        name: SharedString,
        options: &[crate::agent::SettingOption],
        picked: Option<usize>,
        warn: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let last = options.len().saturating_sub(1).max(1) as f32;
        let value = picked.map_or(0., |i| i as f32 / last);
        let fill: gpui::Hsla = if warn {
            theme::warn().into()
        } else {
            theme::active()
        };
        let track = div()
            .size_full()
            .flex()
            .bg(theme::fill_selected())
            .child(div().h_full().w(gpui::relative(value)).bg(fill));
        let stops: Vec<(String, bool)> = options
            .iter()
            .map(|o| (o.id.clone(), o.disabled.is_none()))
            .collect();
        let shell = cx.weak_entity();
        let said = match picked.and_then(|i| options.get(i)) {
            Some(o) => format!("{name}: {}", o.name),
            None => name.to_string(),
        };
        let slider = ui::slider(
            id,
            value,
            track,
            theme::background(),
            move |v, window, cx| {
                let i = (v * last).round() as usize;
                // A stop that can't be picked, or the one in use: nothing to do.
                let Some((id, true)) = stops.get(i).cloned() else {
                    return;
                };
                if Some(i) == picked {
                    return;
                }
                shell
                    .update(cx, |this, cx| {
                        this.menu_run(MenuKey::Choice(agent, s, id, true), window, cx)
                    })
                    .ok();
            },
        );
        ui::labelled(slider, gpui::Role::Slider, said)
    }

    /// `agent`'s choices of a setting as radio rows; `offset` is where they
    /// start in the keyboard's order.
    fn choice_rows(
        &self,
        agent: AgentKind,
        s: crate::agent::Setting,
        describe: bool,
        offset: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::agent::Setting;
        let (current, options) = self.agent_choices(agent, s, cx).unwrap_or_default();
        let default = (s == Setting::Model && self.default_on_offer(agent, cx).is_some())
            .then(|| crate::settings::model_default(agent))
            .flatten()
            .map(|d| d.model);
        options
            .into_iter()
            .enumerate()
            .map(|(i, o)| {
                let enabled = o.disabled.is_none();
                let key = MenuKey::Choice(agent, s, o.id.clone(), enabled);
                // Claude's "Default (recommended)" model says which model it is.
                let note = o.disabled.clone().or(o.detail.clone()).or_else(|| {
                    (s == Setting::Model && o.id == "default")
                        .then(|| o.description.clone())
                        .flatten()
                });
                let note = if default.as_ref() == Some(&o.id) {
                    let mark = t!("menu-model-default").to_string();
                    Some(note.map_or_else(|| mark.clone(), |n| format!("{n} · {mark}")))
                } else {
                    note
                };
                let description = o.description.filter(|_| describe);
                // Plain children don't reach screen readers, so the row says
                // what it shows next to its name: the description and the
                // note, which for an unavailable choice is the reason.
                let mut spoken: Vec<&str> = Vec::new();
                for text in [description.as_deref(), note.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if !spoken.contains(&text) {
                        spoken.push(text);
                    }
                }
                let spoken = (!spoken.is_empty()).then(|| spoken.join(". "));
                ui::choice_row(
                    ("choice", s as usize * 1000 + i),
                    o.name.clone(),
                    o.id == current,
                )
                .when(self.menu_focus(offset + i), |d| d.bg(theme::fill_hover()))
                .when(!enabled, |d| d.opacity(0.45).cursor_default())
                // gpui has no disabled state to give screen readers; the
                // reason, part of the note, says the choice is out of reach.
                .when_some(spoken, |d, text| d.aria_description(text))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().child(o.name))
                        .when_some(description, |d, text| {
                            d.child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(text),
                            )
                        }),
                )
                .when_some(note, |d, note| {
                    d.child(
                        div()
                            .flex_none()
                            .max_w(px(130.))
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(note),
                    )
                })
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| {
                        this.menu_run(key.clone(), window, cx)
                    }))
                })
                .into_any_element()
            })
            .collect()
    }

    /// A context menu as the shell places it: where it opens, whether above
    /// its anchor, and the menu sliding out of the anchor. `leaving` is how far
    /// (0 to 1) it is on its way out after it closed; then it fades back into
    /// the anchor and takes no clicks.
    pub(super) fn render_menu_layer(
        &self,
        m: &ContextMenu,
        viewport_h: f32,
        leaving: Option<f32>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (gpui::Point<Pixels>, bool, AnyElement) {
        let above = match m.target {
            MenuTarget::Setup | MenuTarget::RailUsage => true,
            // Help can be anywhere in the rail; low down it opens upward.
            // So can Running, which the status bar opens too.
            MenuTarget::Help | MenuTarget::Running | MenuTarget::MoreViews => {
                m.at.y.as_f32() > viewport_h / 2.
            }
            _ => false,
        };
        // The room between the anchor and the window edge the menu opens toward.
        let room = if above {
            m.at.y.as_f32() - 24.
        } else {
            viewport_h - m.at.y.as_f32() - 8.
        };
        let menu = div()
            .flex()
            .flex_col()
            .max_h(px(room.max(120.)))
            .child(self.render_context_menu(m, window, cx));
        let from = if above {
            ui::motion::From::Below
        } else {
            ui::motion::From::Above
        };
        let menu = match leaving {
            Some(t) => {
                let (opacity, offset) = ui::motion::leave_at(t, from, 3.);
                ui::motion::inert(menu.opacity(opacity).mt(px(offset)))
            }
            None => {
                // Keyed by where it opened, so a menu opened at another spot
                // arrives again; it slides out of its anchor.
                let key = ((m.at.x.as_f32() as usize) << 16) ^ m.at.y.as_f32() as usize;
                ui::motion::enter(menu, ("menu-in", key), from, 4., ui::motion::FAST)
                    .into_any_element()
            }
        };
        (m.at, above, menu)
    }

    pub(super) fn render_context_menu(
        &self,
        menu: &ContextMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Grows with its items' labels, which a translation can make longer.
        let mut panel = ui::menu_panel("context-menu", 220.)
            .w_auto()
            .min_w(px(220.))
            .max_w(px(360.))
            .min_h_0()
            .overflow_y_scroll();
        match menu.target {
            MenuTarget::Inbox => return self.render_inbox(cx).into_any_element(),
            MenuTarget::Running => return self.render_running_menu(cx),
            MenuTarget::Project(pi) => {
                let path = self
                    .projects
                    .get(pi)
                    .map(|p| p.path.clone())
                    .unwrap_or_default();
                let reveal = path.clone();
                let (place, places) = self.project_place(pi);
                // The main checkout is not in the list while no session is
                // there. A project can have one here and one on each server
                // that shares its origin: each gets its own entry, by machine.
                let checkouts: Vec<(usize, String)> = self
                    .projects
                    .get(pi)
                    .map(|p| {
                        p.environments
                            .iter()
                            .enumerate()
                            .filter(|(_, e)| e.is_checkout)
                            .map(|(ei, e)| {
                                let label = match &e.remote {
                                    Some(r) => t!(
                                        "menu-open-checkout-on",
                                        machine = crate::redact::text(&r.machine)
                                    )
                                    .to_string(),
                                    None => t!("menu-open-checkout").to_string(),
                                };
                                (ei, label)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                panel = panel.child(
                    ui::menu_item("cm-new-env", "git-branch", t!("menu-new-env"), false, true)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_create_env(pi, window, cx)
                        })),
                );
                for (ei, label) in checkouts {
                    panel = panel.child(
                        ui::menu_item(("cm-checkout", ei), "folder01", label, false, true)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.menu = None;
                                this.select_env(pi, ei, window, cx)
                            })),
                    );
                }
                panel = panel
                    .child(
                        ui::menu_item("cm-reveal", "folder-open", t!("menu-reveal"), false, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                open_external(&reveal);
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::menu_item("cm-copy", "copy01", t!("menu-copy-path"), false, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                cx.write_clipboard(
                                    gpui::ClipboardKind::Standard,
                                    gpui::ClipboardItem::new_string(path.display().to_string()),
                                );
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::menu_item("cm-icon", "paint-board", t!("menu-edit-icon"), false, true)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_icon_editor(pi, window, cx)
                            })),
                    )
                    .child(
                        ui::menu_item(
                            "cm-setup",
                            "computer-terminal01",
                            t!("menu-setup-script"),
                            false,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_project_command(pi, false, None, window, cx)
                            },
                        )),
                    )
                    .child(
                        ui::menu_item(
                            "cm-check",
                            "checkmark-circle02",
                            t!("menu-check-command"),
                            false,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_project_command(pi, true, None, window, cx)
                            },
                        )),
                    )
                    .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                    .when(self.can_group(pi), |d| {
                        d.child(
                            ui::menu_item(
                                "cm-profile",
                                "folder01",
                                t!("profiles-move"),
                                false,
                                true,
                            )
                            // action: none, opens the list of profiles in this menu's place.
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(m) = &mut this.menu {
                                        m.target = MenuTarget::ProjectProfile(pi);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        ui::menu_item(
                            "cm-move-up",
                            "arrow-up01",
                            t!("menu-move-up"),
                            false,
                            place > 0,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.nudge_project(pi, -1, cx)),
                        ),
                    )
                    .child(
                        ui::menu_item(
                            "cm-move-down",
                            "arrow-down01",
                            t!("menu-move-down"),
                            false,
                            place + 1 < places,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.nudge_project(pi, 1, cx))),
                    )
                    .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                    .child(
                        ui::menu_item(
                            "cm-remove",
                            "cancel-circle",
                            t!("menu-project-remove"),
                            true,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.remove_project(pi, window, cx),
                        )),
                    );
            }
            MenuTarget::Pin(n) => {
                let last = self.pins.items.len().saturating_sub(1);
                let key = self.pins.items.get(n).map(|p| p.key()).unwrap_or_default();
                for (id, icon, label, delta, shown) in [
                    ("cm-pin-up", "arrow-up01", t!("menu-move-up"), -1, n > 0),
                    (
                        "cm-pin-down",
                        "arrow-down01",
                        t!("menu-move-down"),
                        1,
                        n < last,
                    ),
                ] {
                    if !shown {
                        continue;
                    }
                    let key = key.clone();
                    panel = panel.child(ui::menu_item(id, icon, label, false, true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.edit_pins(cx, |p| {
                                p.nudge(&key, delta);
                            });
                        }),
                    ));
                }
                panel = panel.child(
                    ui::menu_item("cm-pin-off", "pin-off", t!("menu-pin-unpin"), false, true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.edit_pins(cx, |p| p.items.retain(|x| x.key() != key));
                        })),
                );
            }
            MenuTarget::Automations => {
                if self.has_projects() {
                    let count = self.project().automations.len();
                    for ai in 0..count {
                        let automation = self.project().automations[ai].clone();
                        let id: SharedString = format!("cm-auto-{ai}").into();
                        let when = match automation.next_run(model::unix_now()) {
                            Some(next) => crate::schedule::when(next, model::unix_now()),
                            None => automation.schedule.describe(),
                        };
                        panel = panel.child(
                            ui::menu_item(
                                id,
                                if automation.agent.is_some() {
                                    "play"
                                } else {
                                    "flash"
                                },
                                format!("{}  ·  {when}", automation.name),
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.menu = None;
                                    this.run_automation(this.active_project, ai, true, window, cx);
                                },
                            )),
                        );
                    }
                    if count > 0 {
                        panel = panel.child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()));
                    }
                    panel = panel
                        .child(
                            ui::menu_item(
                                "cm-auto-new",
                                "add01",
                                t!("menu-automation-new"),
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| this.open_automations(true, window, cx),
                            )),
                        )
                        .child(
                            ui::menu_item(
                                "cm-auto-manage",
                                "clock01",
                                t!("menu-automation-manage"),
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| this.open_automations(false, window, cx),
                            )),
                        );
                }
            }
            MenuTarget::Setup => return self.render_setup_menu(window, cx).into_any_element(),
            MenuTarget::RailUsage => return self.render_rail_usage_menu(cx).into_any_element(),
            MenuTarget::Session(i) => return self.render_session_menu(i, cx),
            MenuTarget::Tab(i) => return self.render_tab_menu(i, cx),
            #[cfg(feature = "coderlabs")]
            MenuTarget::TaskProject => return self.render_task_project_menu(cx),
            MenuTarget::RailBlock(i, j) => return self.render_rail_block_menu(i, j, cx),
            MenuTarget::RailSection => return self.render_rail_section_menu(cx),
            MenuTarget::Profile(i) => return self.render_profile_menu(i, cx),
            MenuTarget::ProfilesPage => return self.render_profiles_page_menu(cx),
            MenuTarget::ProjectProfile(pi) => return self.render_project_profile_menu(pi, cx),
            MenuTarget::ProjectSwitch => return self.render_project_switch_menu(cx),
            MenuTarget::TreeSession(pi, ei, si) => return self.render_tree_menu(pi, ei, si, cx),
            MenuTarget::Picked => return self.render_pick_menu(cx),
            MenuTarget::TreePicked => return self.render_tree_pick_menu(cx),
            MenuTarget::TreeSort => return self.render_tree_sort_menu(cx).into_any_element(),
            MenuTarget::MoreTabs => return self.render_more_menu(cx),
            MenuTarget::Sessions => return self.render_sessions_menu(cx),
            MenuTarget::Help => return self.render_help_menu(cx),
            MenuTarget::MoreViews => return self.render_more_views_menu(cx),
            MenuTarget::Widget(i) => return self.render_widget_menu(i, cx),
            MenuTarget::WidgetsSegment => return self.render_widgets_segment_menu(cx),
            MenuTarget::Change(i, side) => {
                let change = self
                    .has_projects()
                    .then(|| self.env().changes.get(i).cloned())
                    .flatten();
                let Some(change) = change else {
                    return panel.into_any_element();
                };
                let (open, file, discard) = (change.clone(), change.path.clone(), change.clone());
                let staged = side == ChangeSide::Staged;
                panel = panel
                    .child(
                        ui::menu_item(
                            "cm-open-diff",
                            "file-diff",
                            t!("menu-change-open-diff"),
                            false,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.menu = None;
                                this.open_doc_tab(
                                    TabKind::Diff {
                                        path: open.path.clone(),
                                        untracked: open.kind == git::ChangeKind::Untracked,
                                    },
                                    window,
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(
                        ui::menu_item(
                            "cm-toggle-stage",
                            if staged { "minus-sign" } else { "add01" },
                            if staged {
                                t!("menu-change-unstage")
                            } else {
                                t!("menu-change-stage")
                            },
                            false,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.set_staged(vec![file.clone()], !staged, cx);
                        })),
                    )
                    .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                    .child(
                        ui::menu_item("cm-discard", "undo", t!("menu-change-discard"), true, true)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_discard(discard.clone(), window, cx)
                            })),
                    );
            }
            // A server's folder: nothing here acts on it but the Computers tab.
            MenuTarget::Env(pi, ei)
                if self
                    .projects
                    .get(pi)
                    .and_then(|p| p.environments.get(ei))
                    .is_some_and(|e| e.remote.is_some()) =>
            {
                let server = self.projects[pi].environments[ei]
                    .remote
                    .as_ref()
                    .map(|r| r.server.clone())
                    .unwrap_or_default();
                let machine = self.projects[pi].environments[ei]
                    .remote
                    .as_ref()
                    .map(|r| r.machine.to_string())
                    .unwrap_or_default();
                panel = panel.child(
                    ui::menu_item(
                        "cm-server-new-env",
                        "add01",
                        t!("menu-server-new-env", machine = machine),
                        false,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.servers_new_env(pi, ei, None, cx)
                    })),
                );
                panel = panel
                    .child(
                        ui::menu_item(
                            "cm-server-add-place",
                            "folder01",
                            t!("menu-server-add-folder"),
                            false,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.menu = None;
                                this.servers_add_place(&server, window, cx)
                            },
                        )),
                    )
                    .child(
                        ui::menu_item(
                            "cm-servers",
                            "computer",
                            t!("menu-server-open-computers"),
                            false,
                            true,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_servers_tab(window, cx)),
                        ),
                    );
                let env = &self.projects[pi].environments[ei];
                let can_settle = env
                    .sessions
                    .iter()
                    .any(|s| matches!(s.status, Status::NeedsInput | Status::Error));
                let deletable = !env.is_checkout;
                let settle = env.path.clone();
                panel = panel
                    .child(
                        ui::menu_item(
                            "cm-server-settle",
                            "archive02",
                            t!("menu-env-archive"),
                            false,
                            can_settle,
                        )
                        .when(can_settle, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.servers_settle_env(&settle, cx);
                                cx.notify();
                            }))
                        }),
                    )
                    .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                    .child(
                        ui::menu_item(
                            "cm-server-delete",
                            "delete02",
                            if deletable {
                                t!("menu-env-delete")
                            } else {
                                t!("menu-env-delete-checkout")
                            },
                            true,
                            deletable,
                        )
                        .when(deletable, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                this.servers_delete_env(pi, ei, window, cx)
                            }))
                        }),
                    );
            }
            MenuTarget::Env(pi, ei) => {
                let env = self.projects.get(pi).and_then(|p| p.environments.get(ei));
                let path = env.map(|e| e.path.clone()).unwrap_or_default();
                let deletable = env.is_some_and(|e| !e.is_checkout);
                let archived = env.is_some_and(|e| e.archived());
                let can_archive = env.is_some_and(|e| {
                    e.sessions
                        .iter()
                        .any(|s| !s.settled && s.status != Status::Working)
                });
                let reveal = path.clone();
                let archive = path.clone();
                panel = panel
                    .child(if archived {
                        ui::menu_item("cm-restore", "undo", t!("menu-env-restore"), false, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.restore_sessions(&archive, None, cx);
                            }))
                    } else {
                        ui::menu_item(
                            "cm-archive",
                            "archive02",
                            t!("menu-env-archive"),
                            false,
                            can_archive,
                        )
                        .tooltip(ui::tip_text(t!("menu-env-archive-tip")))
                        .when(can_archive, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.archive_env(&archive, cx);
                            }))
                        })
                    })
                    .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                    .child(
                        ui::menu_item("cm-reveal", "folder-open", t!("menu-reveal"), false, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                open_external(&reveal);
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::menu_item("cm-copy", "copy01", t!("menu-copy-path"), false, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                cx.write_clipboard(
                                    gpui::ClipboardKind::Standard,
                                    gpui::ClipboardItem::new_string(path.display().to_string()),
                                );
                                cx.notify();
                            })),
                    )
                    .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
                    .child(
                        ui::menu_item(
                            "cm-delete",
                            "delete02",
                            if deletable {
                                t!("menu-env-delete")
                            } else {
                                t!("menu-env-delete-checkout")
                            },
                            true,
                            deletable,
                        )
                        .when(deletable, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                this.open_delete_env(pi, ei, window, cx)
                            }))
                        }),
                    );
            }
        }
        panel.into_any_element()
    }
}

/// A reasoning level as short as the meter's label can hold.
fn effort_short(id: &str, name: &str) -> String {
    match id {
        "default" | "auto" => t!("menu-effort-auto").to_string(),
        "none" | "off" => t!("menu-effort-off").to_string(),
        "minimal" => t!("menu-effort-min").to_string(),
        "low" => t!("menu-effort-low").to_string(),
        "medium" => t!("menu-effort-med").to_string(),
        "high" => t!("menu-effort-high").to_string(),
        "xhigh" => t!("menu-effort-xhigh").to_string(),
        "max" => t!("menu-effort-max").to_string(),
        "ultra" => t!("menu-effort-ultra").to_string(),
        _ => name.to_string(),
    }
}

/// Whether two menu rows do the same thing, whatever state they show now.
fn same_action(a: &MenuKey, b: &MenuKey) -> bool {
    match (a, b) {
        (MenuKey::Choice(a1, s1, id1, _), MenuKey::Choice(a2, s2, id2, _)) => {
            a1 == a2 && s1 == s2 && id1 == id2
        }
        (MenuKey::Fast(a1, _), MenuKey::Fast(a2, _)) => a1 == a2,
        (MenuKey::Default(a1, _), MenuKey::Default(a2, _)) => a1 == a2,
        (MenuKey::Swarm(_), MenuKey::Swarm(_)) => true,
        _ => a == b,
    }
}

/// Whether picking `agent`'s choice of `s` closes the menu. Only another
/// agent's model does: it switches the agent or hands the session over. The
/// rest stays open, since the next row (reasoning under the models, the
/// focus, the permissions) is often the next pick.
fn closes_on_pick(s: crate::agent::Setting, agent: AgentKind, composer_agent: AgentKind) -> bool {
    s == crate::agent::Setting::Model && agent != composer_agent
}

/// A level's name as short as a segment can hold: "Bypass permissions" and
/// "Plan mode" say their second word in the row's label already.
fn level_short(name: &str) -> String {
    let lower = name.to_lowercase();
    for tail in [" permissions", " mode"] {
        if lower.ends_with(tail) && name.len() > tail.len() {
            return name[..name.len() - tail.len()].to_string();
        }
    }
    name.to_string()
}

/// Whether levels with these names fit side by side in the setup menu.
/// `picked` is the one in use.
fn levels_layout(names: &[String], picked: Option<usize>) -> Levels {
    let (pad, gap): (f32, f32) = (ui::sp(8.).into(), ui::sp(2.).into());
    let letters: usize = names.iter().map(|n| n.chars().count()).sum();
    let n = names.len() as f32;
    let needs = letters as f32 * SEGMENT_LETTER_W + n * 2. * pad + (n - 1.).max(0.) * gap;
    if names.len() > 1 && needs <= SETUP_TRACK_W {
        Levels::Segments(picked.unwrap_or(usize::MAX))
    } else {
        Levels::Rows
    }
}

/// Whether `agent` never asks at level `id` of `s`: the level shows in the
/// warning color, as the chip does.
fn level_never_asks(agent: AgentKind, s: crate::agent::Setting, id: &str) -> bool {
    use crate::agent::Setting;
    match (agent, s) {
        (AgentKind::Claude, Setting::Mode) => id == "bypassPermissions",
        (AgentKind::Codex, Setting::Mode) => id == "agent-full-access",
        (AgentKind::Devin, Setting::Mode) => id == "bypass",
        (AgentKind::Droid, Setting::Autonomy) => id == "high",
        _ => false,
    }
}

/// One section of the setup menu under the models: what it sets and what
/// the pick means on one line after its icon, and the control under it. The meaning fades
/// in when it changes, so a hover reads as a preview.
fn setup_section(
    id: &'static str,
    lead: &'static str,
    warn: bool,
    label: SharedString,
    meaning: Option<SharedString>,
    focused: bool,
    control: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(4.))
        .p(ui::sp(4.))
        .rounded(ui::menu_row_radius())
        .when(focused, |d| d.bg(theme::fill_hover()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(6.))
                .px(ui::sp(4.))
                .ty(Type::Caption)
                .child(icon(lead, 12.).flex_none().text_color(if warn {
                    theme::warn().into()
                } else {
                    theme::text_subtle()
                }))
                .child(
                    div()
                        .flex_none()
                        .text_color(theme::text_muted())
                        .child(label),
                )
                .when_some(meaning, |d, meaning| {
                    let said = {
                        use std::hash::{Hash as _, Hasher as _};
                        let mut hasher = std::collections::hash_map::DefaultHasher::new();
                        meaning.hash(&mut hasher);
                        hasher.finish() as usize
                    };
                    d.child(ui::motion::fade_in(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(theme::text_subtle())
                            .child(meaning),
                        (id, said),
                        ui::motion::FAST,
                    ))
                }),
        )
        .child(control)
}

/// Where the Help menu's Documentation row goes.
const DOCS_URL: &str = "https://arakun.ai/docs";

impl Shell {
    /// The rail's Help: the feedback form, by kind, and the docs.
    pub(super) fn render_help_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let feedback = [
            ("help-feedback", "message01", t!("menu-help-feedback"), None),
            ("help-bug", "alert-circle", t!("menu-help-bug"), Some("bug")),
            (
                "help-feature",
                "ai-idea",
                t!("menu-help-feature"),
                Some("feature"),
            ),
        ];
        let mut panel = ui::menu_panel("help-menu", 220.);
        for (id, icon_name, label, kind) in feedback {
            panel = panel.child(ui::menu_item(id, icon_name, label, false, true).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.send_feedback_as(kind, window, cx);
                }),
            ));
        }
        panel
            .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
            .child(
                ui::menu_item(
                    "help-docs",
                    "link-square02",
                    t!("menu-help-docs"),
                    false,
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.menu = None;
                    this.open_page(DOCS_URL.into(), window, cx);
                })),
            )
            .into_any_element()
    }
}

/// The agents to offer, in their usual order: those `listed`, or every one
/// when nothing is, and always `current`.
fn offered_agents(listed: Option<&[AgentKind]>, current: AgentKind) -> Vec<AgentKind> {
    offered_from(AgentKind::all(), listed, current)
}

/// How many used registry agents the model menu's strip shows.
const USED_IN_STRIP: usize = 4;

/// The `offered` agents the strip shows, in their usual order: every
/// built-in, and of the registry's those `used` or in `keep`.
fn strip_from(offered: Vec<AgentKind>, used: &[AgentKind], keep: &[AgentKind]) -> Vec<AgentKind> {
    offered
        .into_iter()
        .filter(|a| a.registry_id().is_none() || used.contains(a) || keep.contains(a))
        .collect()
}

fn offered_from(
    all: Vec<AgentKind>,
    listed: Option<&[AgentKind]>,
    current: AgentKind,
) -> Vec<AgentKind> {
    all.into_iter()
        .filter(|a| *a == current || listed.is_none_or(|l| l.contains(a)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Setting;

    #[test]
    fn a_server_offers_its_agents_and_the_current_one() {
        use AgentKind::*;
        let gemini = Registry(crate::agent::RegistryId::new("gemini"));
        let all = || [Claude, Droid, WorkersAi, gemini].to_vec();
        assert_eq!(offered_from(all(), None, Droid), all());
        assert_eq!(
            offered_from(all(), Some(&[WorkersAi, Claude]), Droid),
            [Claude, Droid, WorkersAi]
        );
        // Registry agents come after the built-ins, which every list starts with.
        assert_eq!(offered_agents(None, Droid)[..8], AgentKind::ALL);
        assert_eq!(offered_from(all(), Some(&[gemini]), Droid), [Droid, gemini]);
    }

    #[test]
    fn the_strip_has_the_built_ins_then_the_used_registry_agents() {
        use AgentKind::*;
        let reg = |id| Registry(crate::agent::RegistryId::new(id));
        let (cline, gemini, goose) = (reg("cline"), reg("gemini"), reg("goose"));
        let offered = || [Claude, Droid, cline, gemini, goose].to_vec();
        assert_eq!(strip_from(offered(), &[], &[Droid]), [Claude, Droid]);
        // Used newest first, shown in the registry's order after the built-ins.
        assert_eq!(
            strip_from(offered(), &[goose, cline], &[Claude]),
            [Claude, Droid, cline, goose]
        );
        // The composer's agent and the one shown stay, used or not.
        assert_eq!(
            strip_from(offered(), &[], &[gemini, cline]),
            [Claude, Droid, cline, gemini]
        );
    }

    #[test]
    fn only_another_agents_model_closes_the_setup_menu() {
        let (claude, codex) = (AgentKind::Claude, AgentKind::Codex);
        assert!(!closes_on_pick(Setting::Model, claude, claude));
        assert!(closes_on_pick(Setting::Model, codex, claude));
        for s in [
            Setting::Effort,
            Setting::Mode,
            Setting::Autonomy,
            Setting::Fast,
        ] {
            assert!(!closes_on_pick(s, claude, claude), "{s:?}");
            assert!(!closes_on_pick(s, codex, claude), "{s:?}");
        }
    }

    #[test]
    fn a_level_drops_the_word_its_row_says_already() {
        assert_eq!(level_short("Bypass permissions"), "Bypass");
        assert_eq!(level_short("Plan mode"), "Plan");
        assert_eq!(level_short("Accept edits"), "Accept edits");
        // Nothing but the word: it stays.
        assert_eq!(level_short("Mode"), "Mode");
    }

    #[test]
    fn levels_sit_side_by_side_while_they_fit() {
        let names = |all: &[&str]| all.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let claude = names(&["Manual", "Accept edits", "Plan", "Auto", "Bypass"]);
        assert_eq!(levels_layout(&claude, Some(1)), Levels::Segments(1));
        // Too long for one track: a row each.
        let long = names(&[
            "Ask before every edit",
            "Edit without asking",
            "Run commands without asking",
        ]);
        assert_eq!(levels_layout(&long, Some(0)), Levels::Rows);
        // One level is no choice.
        assert_eq!(levels_layout(&claude[..1], Some(0)), Levels::Rows);
        // Nothing picked: the track shows, with no segment filled.
        assert_eq!(levels_layout(&claude, None), Levels::Segments(usize::MAX));
    }

    #[test]
    fn only_the_levels_that_never_ask_warn() {
        let (claude, droid) = (AgentKind::Claude, AgentKind::Droid);
        assert!(level_never_asks(claude, Setting::Mode, "bypassPermissions"));
        assert!(!level_never_asks(claude, Setting::Mode, "acceptEdits"));
        assert!(level_never_asks(droid, Setting::Autonomy, "high"));
        assert!(!level_never_asks(droid, Setting::Mode, "high"));
    }

    #[test]
    fn effort_levels_fit_the_label() {
        for id in [
            "default", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
        ] {
            assert!(effort_short(id, id).len() <= 5, "{id}");
        }
        assert_eq!(effort_short("turbo", "Turbo"), "Turbo");
    }

    #[test]
    fn the_cursor_follows_the_action_not_its_state() {
        use crate::agent::Setting;
        let c = AgentKind::Claude;
        let pick = |id: &str, on| MenuKey::Choice(c, Setting::Effort, id.into(), on);
        assert!(same_action(&pick("high", true), &pick("high", false)));
        assert!(!same_action(&pick("high", true), &pick("low", true)));
        assert!(same_action(
            &MenuKey::Fast(c, true),
            &MenuKey::Fast(c, false)
        ));
        assert!(!same_action(&MenuKey::Effort(c), &MenuKey::Reset(c)));
        // Enter on the Swarm switch flips it: the cursor stays on its row.
        assert!(same_action(&MenuKey::Swarm(true), &MenuKey::Swarm(false)));
        assert!(!same_action(&MenuKey::Swarm(true), &MenuKey::FocusRow));
    }
}
