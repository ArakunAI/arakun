//! The Automations tab in the window: what it shows, and what it asks for.

use std::path::Path;

use gpui::{Context, Window};

use super::Shell;
use super::automations::main_env;
use super::island::Open;
use crate::agent::{AgentKind, Setting, acp_label};
use crate::automation::Automation;
use crate::automations_tab::{Around, AutomationsEvent, EnvInfo, Level, ProjectInfo, Row};
use crate::model::{Environment, TabKind};

impl Shell {
    /// Opens (or focuses) the Automations tab.
    pub(super) fn open_automations_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_automations(cx);
        self.views
            .automations
            .update(cx, |v, cx| v.focus(window, cx));
        cx.notify();
    }

    /// The tab on automation `id`: where a notice's View and the palette go.
    pub(super) fn open_automation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_automations(cx);
        self.views.automations.update(cx, |v, cx| {
            v.open(id, cx);
            v.focus(window, cx);
        });
        cx.notify();
    }

    fn show_automations(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        if self.has_projects() {
            self.show_view_tab("Automations", TabKind::Automations, |k| {
                matches!(k, TabKind::Automations)
            });
            self.note_active_tab(cx);
        } else {
            // Reminders need no project: the tab shows in the welcome's place.
            self.show_alone(Some(super::home::Alone::Automations), cx);
        }
        self.read_repo_slugs(cx);
        self.sync_automations_tab(cx);
    }

    /// Hands the tab what it shows. Called as it draws: the list is read
    /// again only when the engine says that it changed.
    pub(super) fn sync_automations_tab(&self, cx: &mut Context<Self>) {
        let view = self.views.automations.clone();
        // Both only go up, so the sum tells every two states apart.
        let changes = self.automations_changed().read(cx).0 + self.automations.servers.changes;
        if !view.read(cx).is_current(changes) {
            let rows: Vec<Row> = self
                .all_automations()
                .map(|e| {
                    let id = e.automation.id;
                    let row = Row::new(e, self.automation_history(id));
                    row.next_there(self.automation_next(id))
                })
                .collect();
            let history = |shell: &Self, picked: Option<u64>| {
                picked
                    .into_iter()
                    .flat_map(|id| shell.automation_history(id))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let was = view.read(cx).picked();
            let runs = history(self, was);
            view.update(cx, |v, _| v.set_rows(changes, rows.clone(), runs));
            // The first list picks its first row.
            let picked = view.read(cx).picked();
            if picked != was {
                let runs = history(self, picked);
                view.update(cx, |v, _| v.set_rows(changes, rows, runs));
            }
            view.update(cx, |_, cx| cx.notify());
        }
        let around = self.around_automations(cx);
        view.update(cx, |v, cx| v.set_around(around, cx));
    }

    fn around_automations(&self, cx: &Context<Self>) -> Around {
        let projects = self
            .projects
            .iter()
            .filter(|p| !super::is_bot_folder(&p.path))
            .map(|p| {
                let main = main_env(p);
                let info = |e: &Environment| EnvInfo {
                    path: e.path.clone(),
                    name: e.name.clone(),
                    main: Some(&e.path) == main.as_ref(),
                    agent: e.agent,
                    server: e.remote.as_ref().map(|r| (r.server.clone(), e.is_checkout)),
                };
                let mut envs: Vec<EnvInfo> = p.environments.iter().map(info).collect();
                envs.sort_by_key(|e| !e.main);
                ProjectInfo {
                    path: p.path.clone(),
                    name: p.name.clone(),
                    repo: self.repo_slugs.get(&p.path).cloned().flatten(),
                    check: p.check.clone(),
                    envs,
                }
            })
            .collect();
        let environments = || self.projects.iter().flat_map(|p| &p.environments);
        let sessions = environments()
            .flat_map(|e| &e.sessions)
            .map(|s| (s.id.to_string(), s.title.to_string()))
            .collect();
        let terminals = self.automation_terminals().collect();
        let wanted = self.views.automations.read(cx).levels_wanted();
        Around {
            projects,
            here: self.has_projects().then(|| self.project().path.clone()),
            sessions,
            github: self.github.read(cx).usable(),
            need_github: self
                .automations()
                .map(|e| e.automation.id)
                .filter(|id| self.automation_needs_github(*id, cx))
                .chain(self.server_automations_need_github())
                .collect(),
            servers: self.automation_servers(),
            unsaved: self.automations_unsaved().map(Into::into),
            at_once: self.automations_at_once(),
            levels: wanted
                .into_iter()
                .map(|(path, agent)| {
                    let level = self.agent_level(&path, agent);
                    ((path, agent), level)
                })
                .collect(),
            terminals,
        }
    }

    /// What a session of `agent` in the environment at `path` starts with.
    fn agent_level(&self, path: &Path, agent: AgentKind) -> Level {
        let label = |s| {
            let (current, options) = self.draft_choices(path, agent, s)?;
            let label = acp_label(s, &current, &options);
            (!label.is_empty()).then_some((current, label))
        };
        let how = match agent {
            AgentKind::Droid => Setting::Autonomy,
            _ => Setting::Mode,
        };
        let permission = label(how);
        Level {
            model: label(Setting::Model).map(|(_, label)| label),
            never_asks: permission
                .as_ref()
                .is_some_and(|(id, _)| super::menus::level_never_asks(agent, how, id)),
            permission: permission.map(|(_, label)| label),
        }
    }

    pub(super) fn on_automations_event(
        &mut self,
        ev: &AutomationsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            AutomationsEvent::Save(a) => self.save_automation((**a).clone(), window, cx),
            AutomationsEvent::Delete(id) => {
                let done = self.delete_automation(*id, window, cx);
                self.tell_when_not_done(*id, done, cx);
            }
            AutomationsEvent::SetOn(id, on) => {
                let done = self.switch_automation(*id, *on, window, cx);
                self.tell_when_not_done(*id, done, cx);
            }
            AutomationsEvent::Run { id, pull } => self.run_automation_on(*id, *pull, window, cx),
            AutomationsEvent::Stop(run) => {
                if !self.stop_server_run(*run, cx) {
                    self.stop_automation_run(*run, window, cx);
                }
            }
            AutomationsEvent::TryAgain(server) => {
                self.server_automations_retry(server, window, cx);
            }
            AutomationsEvent::OpenSession(id) => {
                let open = Open::Session(id.clone().into());
                self.open_from_island(open.key(), window, cx);
            }
            AutomationsEvent::OpenTerminal { run, number } => {
                if let Some(env) = self.automations.github.command_folder(*run) {
                    let (env, number) = (env.to_path_buf(), *number);
                    self.open_from_island(Open::Terminal { env, number }.key(), window, cx);
                }
            }
            AutomationsEvent::AtOnce(n) => self.set_automations_at_once(*n, window, cx),
            AutomationsEvent::SignIn => self.sign_in_to_github(window, cx),
        }
        cx.notify();
    }

    fn save_automation(&mut self, a: Automation, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.keep_automation(a, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let kept = kept.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let view = this.views.automations.clone();
                match kept {
                    Ok(kept) => {
                        // The new row is in the list before the tab goes to it.
                        this.sync_automations_tab(cx);
                        view.update(cx, |v, cx| v.saved(kept.id, window, cx));
                        if let Some(note) = kept.note {
                            this.tell_automation(kept.id, &note, cx);
                        }
                    }
                    Err(why) => view.update(cx, |v, cx| {
                        v.refused(why, cx);
                    }),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Run now ----

    /// Runs automation `id` because the person asked. What it needs to know
    /// first, the tab asks: which pull request, or whether to merge one now.
    pub(super) fn run_automation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let asks = self
            .automation(id)
            .is_some_and(|e| crate::automations_tab::asks_first(&e.automation));
        if !asks {
            return self.run_automation_on(id, None, window, cx);
        }
        self.open_automation(id, window, cx);
        let view = self.views.automations.clone();
        view.update(cx, |v, cx| v.run(id, window, cx));
    }

    /// Says why Run now did nothing: where it was asked, else in a notice.
    pub(super) fn run_refused(&mut self, id: u64, why: &str, cx: &mut Context<Self>) {
        let view = self.views.automations.clone();
        if !view.update(cx, |v, cx| v.not_run(id, why, cx)) {
            self.tell_automation(id, why, cx);
        }
    }

    /// The terminals still open in which command steps ran, by run and number.
    fn automation_terminals(&self) -> impl Iterator<Item = (u64, usize)> {
        let ran = self.automations.github.commands();
        ran.filter_map(|(by, folder)| Some((by.run, self.find_env(folder)?)))
            .flat_map(|(run, env)| env.terminals.iter().map(move |t| (run, t.number)))
    }
}
