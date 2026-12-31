//! Runs the actions of `crate::actions` in the window: the one place a key,
//! the palette, a button or `arakun action` makes something happen. Replies
//! are for the command line, so they stay English.

use std::path::{Path, PathBuf};

use gpui::{Context, Window};

use super::*;
use crate::actions::{self, Act, Caller, Class, Refusal, Scope};
use crate::automation::Cause;
use crate::model::{SplitDir, Status};

impl Shell {
    /// Runs `act` for `caller` and says in one line what changed. `env` is
    /// where a command came from or names; an on-screen action for an
    /// environment not on screen shows that environment first.
    pub(crate) fn run_action(
        &mut self,
        act: Act,
        caller: Caller,
        env: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, Refusal> {
        // A pin can hold any action, so a command runs what the pin holds,
        // gated as that action: opening the pin as a person would let it
        // quit or flip a guarded setting unasked.
        if let (Act::Pinned(n), Caller::Command { .. }) = (&act, caller) {
            let n = *n;
            actions::gate(act.def(), caller)?;
            let Some(inner) = self.pinned_act(usize::from(n) - 1, cx) else {
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                return Err(Refusal::NotFound(format!("pin {n} runs no action")));
            };
            return self.run_action(inner, caller, env, window, cx);
        }
        let def = act.def();
        actions::gate(def, caller)?;
        if def.mac_only && !cfg!(target_os = "macos") {
            return Err(Refusal::NotNow(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "{} is only on macOS",
                def.name
            )));
        }
        if def.project && !self.has_projects() {
            return Err(no_project());
        }
        let mut back = None;
        if let Some(env) = env.filter(|_| def.scope != Scope::Window)
            && !self.shows_env(&env)
        {
            let Some((pi, ei)) = self.env_position(&env) else {
                return Err(not_found_env(&env));
            };
            back = self.has_projects().then(|| {
                (
                    self.active_project,
                    self.projects[self.active_project].active_env,
                )
            });
            self.select_env(pi, ei, window, cx);
        }
        let switched = back.is_some();
        let result = self.run_here(act, caller, switched, window, cx);
        // A refused command leaves the person's screen where it was.
        if result.is_err()
            && let Some((pi, ei)) = back
        {
            self.select_env(pi, ei, window, cx);
        }
        result
    }

    /// The rest of `run_action`, once the action's environment is on screen.
    fn run_here(
        &mut self,
        act: Act,
        caller: Caller,
        switched: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, Refusal> {
        let def = act.def();
        // Closing a tab whose turn is still open stops that work for good.
        if act == Act::CloseTab && self.active_turn_open() {
            let held = actions::Def {
                class: Class::Irreversible,
                ..*def
            };
            actions::gate(&held, caller)?;
        }
        let command = matches!(caller, Caller::Command { .. });
        // Only the command line reads the reply; keys and clicks drop it.
        let detail = command.then(|| self.act_detail(&act)).flatten();
        self.run_act(act, command, window, cx)?;
        if !command {
            return Ok(String::new());
        }
        if def.raises {
            crate::background::show(window);
            window.activate_window();
        }
        Ok(self.action_reply(def, detail, switched))
    }

    fn run_act(
        &mut self,
        act: Act,
        command: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Refusal> {
        match act {
            Act::OpenPalette => self.open_switcher(window, cx),
            Act::NextEnv => self.cycle_env(1, window, cx),
            Act::PrevEnv => self.cycle_env(-1, window, cx),
            Act::TabBack => self.tab_history(true, window, cx),
            Act::TabForward => self.tab_history(false, window, cx),
            Act::ToggleSidebar => self.toggle_rail(cx),
            Act::TogglePanel => self.toggle_panel(cx),
            Act::ToggleSubagents => self.toggle_subagents(cx),
            // In the Marketplace, Ctrl+F focuses its search box.
            Act::SearchSession if self.subnav_view() == Some(crate::sidebar::View::Marketplace) => {
                self.views
                    .extensions
                    .update(cx, |v, cx| v.focus(window, cx));
            }
            Act::SearchSession => match self.active_thread_view() {
                Some(view) => view.update(cx, |v, cx| v.open_search(window, cx)),
                None => {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotNow("no session is in front".into()));
                }
            },
            Act::SessionPageUp
            | Act::SessionPageDown
            | Act::PrevPrompt
            | Act::NextPrompt
            | Act::JumpToLatest => {
                let Some(view) = self.active_thread_view() else {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotNow("no session is in front".into()));
                };
                view.update(cx, |v, cx| match act {
                    Act::SessionPageUp => v.scroll_page(false, cx),
                    Act::SessionPageDown => v.scroll_page(true, cx),
                    Act::PrevPrompt => v.go_to_prompt(false, cx),
                    Act::NextPrompt => v.go_to_prompt(true, cx),
                    _ => v.glide_to_latest(cx),
                });
            }
            Act::Pinned(n) => {
                if self.pins.items.get(usize::from(n) - 1).is_none() {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotFound(format!("there is no pin {n}")));
                }
                self.open_pinned(usize::from(n) - 1, window, cx)
            }
            Act::Settings => self.open_settings(window, cx),
            Act::OpenSetting(id) => {
                crate::settings_view::start_on_setting(id);
                self.open_settings(window, cx);
            }
            Act::SelectProject { path } => {
                let Some(pi) = self.projects.iter().position(|p| p.path == path) else {
                    return Err(Refusal::NotFound(format!(
                        // l10n: CLI reply to `arakun action`, printed in a terminal.
                        "no project at {}",
                        path.display()
                    )));
                };
                self.select_project(pi, window, cx)
            }
            Act::SelectEnv { env } => {
                let (pi, ei) = self.env_position(&env).ok_or_else(|| not_found_env(&env))?;
                self.select_env(pi, ei, window, cx)
            }
            Act::ShowProfile(name) => {
                let id = self.profile_named(name.as_deref())?;
                self.show_profile(id.as_deref(), cx);
            }
            Act::MoveToProfile { path, profile } => {
                let id = self.profile_named(profile.as_deref())?;
                self.group_project(&path, id.as_deref(), cx);
            }
            Act::ShowChanges => self.show_changes(cx),
            Act::OpenSession { env, id } => {
                let (pi, ei) = self.env_position(&env).ok_or_else(|| not_found_env(&env))?;
                if self.projects[pi].environments[ei]
                    .session_index(&id)
                    .is_none()
                {
                    return Err(Refusal::NotFound(format!(
                        // l10n: CLI reply to `arakun action`, printed in a terminal.
                        "no session {id} in {}",
                        self.env_label(&env)
                    )));
                }
                self.open_session_at(pi, ei, id, window, cx)
            }
            Act::ProjectSessions(n) => self.project_keys(usize::from(n) - 1, window, cx),
            Act::NewSession => self.new_session(window, cx),
            Act::NewChat => self.new_chat(window, cx),
            Act::NewEnv => self.quick_create_env(self.active_project, window, cx),
            Act::NewEnvOptions => self.open_create_env(self.active_project, window, cx),
            Act::AddProject => self.open_picker(window, cx),
            Act::CleanUp => self.open_clean_up(window, cx),
            Act::Onboarding => self.start_onboarding(window, cx),
            Act::MoreAgents => self.open_agent_picker(window, cx),
            // The person is offered a folder to add; a command has nobody to pick one.
            Act::Ask { .. } | Act::RunInTerminal(_) if command && !self.has_projects() => {
                return Err(no_project());
            }
            Act::Ask {
                prompt,
                model,
                branch,
            } => self.palette_ask(prompt, model, branch, window, cx),
            Act::Send => self.submit_with(false, window, cx),
            Act::SendNow => self.submit_with(true, window, cx),
            Act::Stop => {
                if !self.cancel_active(window, cx) {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotNow("no turn is running".into()));
                }
            }
            Act::SignIn(kind) => self.sign_in(kind, window, cx),
            Act::CloseTab => self.close_tab(self.strip.active_tab, window, cx),
            Act::ReopenTab => self.reopen_closed_tab(window, cx),
            Act::NextTab => self.cycle_tab(1, window, cx),
            Act::PrevTab => self.cycle_tab(-1, window, cx),
            Act::SelectTab(9) => self.select_tab_number(usize::MAX, window, cx),
            Act::SelectTab(n) => self.select_tab_number(usize::from(n) - 1, window, cx),
            Act::MoveTabLeft => self.move_active_tab(-1, cx),
            Act::MoveTabRight => self.move_active_tab(1, cx),
            Act::PinTab => self.toggle_pin_here(cx),
            Act::LeadSwarm => self.toggle_lead_here(cx)?,
            Act::StopSwarm => self.stop_swarm_here(cx)?,
            Act::SplitRight => self.toggle_split(SplitDir::Right, window, cx),
            Act::SplitDown => self.toggle_split(SplitDir::Down, window, cx),
            Act::FocusPrevPane => self.focus_next_pane(-1, window, cx),
            Act::FocusNextPane => self.focus_next_pane(1, window, cx),
            Act::SwapPanes => self.swap_panes(cx),
            Act::KeepDiff => self.pin_preview(cx),
            Act::ToggleAuthorship => self.toggle_authorship_in_front(cx)?,
            Act::ToggleDock => self.toggle_dock(window, cx),
            Act::NewTerminal => self.new_terminal(window, cx),
            Act::NewBrowser => self.open_browser_tab(String::new(), window, cx),
            Act::RunInTerminal(_) if !self.has_projects() => self.open_picker(window, cx),
            Act::RunInTerminal(command) => self.spawn_terminal_command(
                Some(crate::platform::run_then_shell(&command)),
                true,
                window,
                cx,
            ),
            Act::HistoryUndo(n) | Act::HistoryRestore(n) => {
                let env_path = self.env().path.clone();
                let undo = matches!(act, Act::HistoryUndo(_));
                self.history_put_back(&env_path, u64::from(n), undo, cx);
            }
            Act::SyncBase | Act::SyncBaseStart => {
                let env_path = self.env().path.clone();
                let start = matches!(act, Act::SyncBaseStart);
                self.sync_base(&env_path, start, window, cx);
            }
            Act::LandBranch(name) => {
                let env_path = self.env().path.clone();
                self.land_branch(&env_path, name, window, cx);
            }
            Act::OpenFile { path, line } => {
                let env_path = self.env().path.clone();
                let id = self.open_doc_in(&env_path, TabKind::File { path }, true, cx);
                if let (Some(id), Some(line)) = (id, line) {
                    self.reveal_line(&env_path, id, line as usize, cx);
                }
                self.save(cx);
            }
            Act::OpenUrl(url) => self.open_url(url, window, cx),
            Act::OpenAutomation(id) => {
                if self.automation(id).is_none() {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotFound(format!("there is no automation {id}")));
                }
                self.open_automation(id, window, cx);
            }
            Act::RunAutomation(id) | Act::ToggleAutomation(id) | Act::RemoveAutomation(id) => {
                let found = self.automation(id).map(|e| &e.automation);
                let Some((on, github)) = found.map(|a| (a.on, a.trigger.needs_github())) else {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotFound(format!("there is no automation {id}")));
                };
                match act {
                    Act::RunAutomation(_) if !command || self.automation_server(id).is_some() => {
                        self.run_automation(id, window, cx)
                    }
                    Act::RunAutomation(_) if !github => {
                        let cause = Cause::Command { session: None };
                        self.run_now(id, cause, None, window, cx)
                            .map_err(|e| Refusal::NotNow(e.why()))?;
                    }
                    // What it runs on is read first, after the reply.
                    Act::RunAutomation(_) => {
                        let ran = self
                            .run_by_command(id, None, None, window, cx)
                            .map_err(Refusal::BadArgument)?;
                        cx.spawn(async move |this, cx| {
                            if let Err(why) = ran.await {
                                let _ = this.update(cx, |this, cx| {
                                    this.tell_automation(id, &why.message, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    Act::ToggleAutomation(_) => {
                        let done = self.switch_automation(id, !on, window, cx);
                        self.tell_when_not_done(id, done, cx);
                    }
                    _ => {
                        let done = self.delete_automation(id, window, cx);
                        self.tell_when_not_done(id, done, cx);
                    }
                }
            }
            Act::OpenView(v) => {
                self.open_view(v, gpui::point(gpui::px(0.), gpui::px(0.)), window, cx)
            }
            Act::OpenRuns { id } => self.open_runs_tab(id, window, cx),
            Act::OpenBranches => self.open_branches_tab(window, cx),
            Act::RevealBranch(name) => self.reveal_branch(name, window, cx),
            Act::OpenGitHub => self.open_github_tab(window, cx),
            Act::OpenMemory => self.open_memory_tab(window, cx),
            #[cfg(feature = "canvas")]
            Act::OpenCanvas(None) => self.open_canvas_tab(None, window, cx),
            #[cfg(feature = "canvas")]
            Act::OpenCanvas(Some(at)) => self.open_canvas_at(at, window, cx),
            #[cfg(feature = "canvas")]
            Act::CanvasOpen => {
                self.open_canvas_tab(None, window, cx);
                self.canvas_view.update(cx, |v, cx| v.open_dialog(cx));
            }
            #[cfg(feature = "bots")]
            Act::OpenBot(_) if !crate::settings::bots() => {
                return Err(Refusal::NotNow(crate::bots::cli::OFF.into()));
            }
            #[cfg(feature = "bots")]
            Act::OpenBot(who) => {
                let Some(bot) = crate::bots::store::find(&crate::bots::store::root(), &who) else {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotFound(format!("there is no bot {who}")));
                };
                // With no prompt nothing is started, so nothing fails.
                let _ = self.open_home_chat(&bot, false, "", window, cx);
            }
            #[cfg(feature = "bots")]
            Act::NewBot => self.open_new_bot(false, window, cx),
            #[cfg(feature = "bots")]
            Act::NewBotFromTemplate => self.open_new_bot(true, window, cx),
            Act::ToggleTodo(id) => {
                let mut todos = crate::palette::todos::Todos::load();
                if !todos.items.iter().any(|t| t.id == id) {
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    return Err(Refusal::NotFound(format!("there is no to-do {id}")));
                }
                todos.toggle(id, crate::memory::now());
                todos.save();
            }
            Act::RerunCi { root, id } => self.ci.update(cx, |ci, cx| ci.act(&root, id, false, cx)),
            Act::FixRun { root, id } => {
                let agent = self.views.runs.read(cx).fix_agent();
                self.fix_run(&root, id, agent, window, cx)
            }
            Act::OpenPull(item) => self.reveal_pull(&item, window, cx),
            Act::MergePull { pull, head } => {
                let palette = match &self.modal {
                    Some((Modal::Palette(p), _)) => Some(p.downgrade()),
                    _ => None,
                };
                self.merge_pull(pull, head, palette, window, cx)
            }
            Act::ApprovePull(item) => {
                self.reveal_pull(&item, window, cx);
                if !self.views.github.update(cx, |v, cx| v.start_approve(cx)) {
                    return Err(Refusal::NotNow(format!(
                        // l10n: CLI reply to `arakun action`, printed in a terminal.
                        "{} is not someone else's pull request",
                        item.label()
                    )));
                }
            }
            Act::CommentPull(item) => {
                self.reveal_pull(&item, window, cx);
                self.views
                    .github
                    .update(cx, |v, cx| v.start_comment(window, cx));
            }
            Act::ReviewPull(item) => {
                self.reveal_pull(&item, window, cx);
                self.views
                    .github
                    .update(cx, |v, cx| v.review_with_agent(cx));
            }
            Act::CatchUp(item) => {
                self.reveal_pull(&item, window, cx);
                self.views.github.update(cx, |v, cx| v.catch_up(cx));
            }
            Act::Summarize(item) => {
                self.reveal_pull(&item, window, cx);
                self.views.github.update(cx, |v, cx| v.summarize(cx));
            }
            Act::CloudTask => {
                self.open_palette(window, cx);
                if let Some((Modal::Palette(p), _)) = &self.modal {
                    p.clone().update(cx, |p, cx| p.start_cloud(cx));
                }
            }
            Act::PilotConnect => self.open_pilot_connect(window, cx),
            Act::ToggleSetting(s) => self.flip_setting(s, window, cx),
            Act::ToggleRedacted => self.toggle_redacted(cx),
            Act::Customize => self.open_customize(CustomizeTab::Colors, window, cx),
            Act::CustomizeSidebar => self.start_arranging(window, cx),
            Act::ShowIsland => self.reveal_island(),
            Act::ZoomIn => self.zoom_to(crate::ui_zoom::next(crate::ui_zoom::pct(), 1), window, cx),
            Act::ZoomOut => {
                self.zoom_to(crate::ui_zoom::next(crate::ui_zoom::pct(), -1), window, cx)
            }
            Act::ZoomReset => self.zoom_to(100, window, cx),
            Act::SendFeedback => self.send_feedback(window, cx),
            Act::MinimizeWindow | Act::MaximizeWindow | Act::FullScreen => {
                actions::run_window_act(&act, window)
            }
            Act::Hide | Act::HideOthers | Act::Quit => actions::run_app_act(&act, cx),
        }
        Ok(())
    }

    /// The GitHub tab, at `item`.
    fn reveal_pull(
        &mut self,
        item: &crate::github::pr::ItemRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.float_github_item(item, window, cx);
    }

    fn shows_env(&self, env: &Path) -> bool {
        self.has_projects() && self.env().path == env
    }

    /// Where environment `env` is in the window's lists.
    pub(super) fn env_position(&self, env: &Path) -> Option<(usize, usize)> {
        self.projects
            .iter()
            .enumerate()
            .find_map(|(pi, p)| Some((pi, p.env_index(env)?)))
    }

    /// Whether the tab in front is a session with its turn still open.
    fn active_turn_open(&self) -> bool {
        let Some(tab) = self.strip.tabs.get(self.strip.active_tab) else {
            return false;
        };
        let (TabKind::Session { id, .. }, Some(env)) = (&tab.kind, &tab.env) else {
            return false;
        };
        self.find_env(env)
            .and_then(|e| e.sessions.iter().find(|s| s.id == *id))
            .is_some_and(|s| matches!(s.status, Status::Working | Status::NeedsInput))
    }

    /// The object an action names, for its reply.
    fn act_detail(&self, act: &Act) -> Option<String> {
        Some(match act {
            Act::Pinned(n) | Act::ProjectSessions(n) | Act::SelectTab(n) => n.to_string(),
            Act::HistoryUndo(n) | Act::HistoryRestore(n) => n.to_string(),
            Act::SelectProject { path } => path.display().to_string(),
            Act::SelectEnv { env } => self.env_label(env),
            Act::OpenSession { id, .. } => id.to_string(),
            Act::SignIn(kind) => kind.label().to_string(),
            Act::RunInTerminal(command) | Act::LandBranch(command) => command.clone(),
            Act::OpenFile { path, line } => match line {
                Some(l) => format!("{}:{l}", path.display()),
                None => path.display().to_string(),
            },
            Act::OpenUrl(url) => url.clone(),
            Act::OpenView(v) => v.id().to_string(),
            Act::OpenRuns { id: Some(id) }
            | Act::RerunCi { id, .. }
            | Act::FixRun { id, .. }
            | Act::ToggleTodo(id)
            | Act::OpenAutomation(id) => id.to_string(),
            Act::RunAutomation(id) | Act::ToggleAutomation(id) | Act::RemoveAutomation(id) => {
                match self.automation(*id) {
                    Some(e) => format!("{id} {}", e.automation.name),
                    None => id.to_string(),
                }
            }
            Act::RevealBranch(name) => name.clone(),
            #[cfg(feature = "bots")]
            Act::OpenBot(who) => who.clone(),
            #[cfg(feature = "canvas")]
            Act::OpenCanvas(Some(at)) => [Some(&at.canvas), at.page.as_ref(), at.frame.as_ref()]
                .into_iter()
                .flatten()
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
            Act::OpenPull(item)
            | Act::MergePull { pull: item, .. }
            | Act::ApprovePull(item)
            | Act::CommentPull(item)
            | Act::ReviewPull(item)
            | Act::CatchUp(item)
            | Act::Summarize(item) => item.label(),
            _ => return None,
        })
    }

    /// "split right in arakun / keen-coral", with the environment shown first
    /// when the action had to switch to it.
    fn action_reply(&self, def: &actions::Def, detail: Option<String>, switched: bool) -> String {
        let mut out = def.name.replace('-', " ");
        if let Some(detail) = detail {
            out.push(' ');
            out.push_str(&detail);
        }
        if def.scope != Scope::Window && self.has_projects() {
            let label = self.env_label(&self.env().path);
            out.push_str(&if switched {
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                format!(" (switched to {label})")
            } else {
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                format!(" in {label}")
            });
        }
        out
    }
}

fn not_found_env(env: &Path) -> Refusal {
    // l10n: CLI reply to `arakun action`, printed in a terminal.
    Refusal::NotFound(format!("no environment at {}", env.display()))
}

pub(super) fn no_project() -> Refusal {
    // l10n: CLI reply to `arakun action`, printed in a terminal.
    Refusal::NotNow("no project is open in arakun".into())
}
