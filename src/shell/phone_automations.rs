//! The automations on paired phones: the list and one history, sent when a
//! phone asks and again on every change, and what a phone may do with them:
//! turn one on or off and run it now. The messages are in
//! `crate::phone::automations`.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::path::Path;

use gpui::{App, Context, Subscription, Window};

use super::Shell;
use crate::automation::{Entry, News, Run, RunState, TellMe};
use crate::phone::automations as frames;
use crate::phone::notify::{Candidate, Kind};
use crate::phone::{self, ClientId, ClientMsg, push};

/// What paired phones watch of the automations.
pub(super) struct PhoneAutomations {
    watched: Watched,
    _changed: [Subscription; 2],
}

impl PhoneAutomations {
    pub(super) fn new(shell: &Shell, cx: &mut Context<Shell>) -> Self {
        PhoneAutomations {
            watched: Watched::default(),
            _changed: [
                cx.observe(shell.automations_changed(), |this, _, cx| {
                    this.phone_automations_changed(cx)
                }),
                // A sign-in there ends what a row says it waits for.
                cx.observe(&shell.github, |this, _, cx| {
                    this.phone_automations_changed(cx)
                }),
            ],
        }
    }
}

/// Who watches what, and what each phone got last.
#[derive(Default)]
struct Watched {
    list: HashSet<ClientId>,
    /// The automation whose history a phone has open.
    open: HashMap<ClientId, u64>,
    /// Hashes of the list and the history a phone got last.
    sent_list: HashMap<ClientId, u64>,
    sent_history: HashMap<ClientId, u64>,
}

impl Watched {
    fn forget(&mut self, client: ClientId) {
        self.list.remove(&client);
        self.open.remove(&client);
        self.sent_list.remove(&client);
        self.sent_history.remove(&client);
    }

    /// What to send now: each phone's list and history, unless it reads the
    /// same as the one it got last.
    fn due(
        &mut self,
        list: impl FnOnce() -> String,
        history: impl Fn(u64) -> String,
    ) -> Vec<(ClientId, String)> {
        let mut out = Vec::new();
        if !self.list.is_empty() {
            let frame = list();
            for &client in &self.list {
                if self.sent_list.insert(client, hash(&frame)) != Some(hash(&frame)) {
                    out.push((client, frame.clone()));
                }
            }
        }
        for (&client, &id) in &self.open {
            let frame = history(id);
            if self.sent_history.insert(client, hash(&frame)) != Some(hash(&frame)) {
                out.push((client, frame));
            }
        }
        out
    }
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Shell {
    /// A phone's message about automations.
    pub(super) fn phone_automations(
        &mut self,
        client: ClientId,
        msg: ClientMsg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.phone else {
            return;
        };
        let watched = &mut link.automations.watched;
        match msg {
            ClientMsg::Automations => {
                watched.list.insert(client);
                watched.sent_list.remove(&client);
            }
            ClientMsg::Automation { id } => {
                watched.open.insert(client, id);
                watched.sent_history.remove(&client);
            }
            ClientMsg::AutomationsClose => watched.forget(client),
            ClientMsg::AutomationOn { id, on } => {
                // The phone turned its switch already: it gets the list even
                // when nothing changed, so a switch that did not take goes back.
                watched.list.insert(client);
                watched.sent_list.remove(&client);
                self.set_automation_on(id, on, window, cx);
            }
            ClientMsg::AutomationRun { id } => {
                let ran = self.run_from_afar(id, window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let ran = ran.await;
                    let _ = this.update(cx, |this, _| {
                        let run = ran.as_ref().map_err(String::as_str).map(|run| {
                            let run = this.automation_run((*run)?)?;
                            Some((this.automation(id)?, run))
                        });
                        this.phone_send(client, frames::ran(id, run));
                    });
                })
                .detach();
                return;
            }
            _ => return,
        }
        self.phone_automations_changed(cx);
    }

    /// A phone left.
    pub(super) fn phone_automations_forget(&mut self, client: ClientId) {
        if let Some(link) = &mut self.phone {
            link.automations.watched.forget(client);
        }
    }

    /// Sends each watching phone its list and history again, if they read
    /// otherwise than what it got last.
    fn phone_automations_changed(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &mut self.phone else {
            return;
        };
        let mut watched = std::mem::take(&mut link.automations.watched);
        let due = watched.due(
            || self.phone_automation_list(cx),
            |id| self.phone_automation_history(id),
        );
        if let Some(link) = &mut self.phone {
            link.automations.watched = watched;
        }
        for (client, frame) in due {
            self.phone_send(client, frame);
        }
    }

    fn phone_automation_list(&self, cx: &App) -> String {
        let project = |path: &Path| {
            let known = self.projects.iter().find(|p| p.path == path);
            known
                .map(|p| p.name.to_string())
                .or_else(|| Some(path.file_name()?.to_string_lossy().into_owned()))
        };
        let entries: Vec<(&Entry, Option<String>)> = self
            .automations()
            .map(|e| (e, e.automation.project.as_deref().and_then(project)))
            .collect();
        let rows: Vec<frames::Row> = entries
            .iter()
            .map(|(entry, project)| {
                let runs: Vec<&Run> = self.automation_history(entry.automation.id).collect();
                frames::Row {
                    entry,
                    needs_github: self.automation_needs_github(entry.automation.id, cx),
                    project: project.as_deref(),
                    last: frames::shown(runs.into_iter()).map(|r| (r, self.phone_run_session(r))),
                }
            })
            .collect();
        frames::list(&phone::host_name(), &rows)
    }

    fn phone_automation_history(&self, id: u64) -> String {
        let Some(entry) = self.automation(id) else {
            return frames::gone(id);
        };
        let runs: Vec<_> = self
            .automation_history(id)
            .map(|run| (run, self.phone_run_session(run)))
            .collect();
        frames::history(entry, &runs)
    }

    /// What phones call the session `run` started, while there is one to open.
    fn phone_run_session(&self, run: &Run) -> Option<String> {
        let id = frames::session(run)?;
        let mut environments = self.projects.iter().flat_map(|p| &p.environments);
        let env = environments.find(|e| e.session_index(id).is_some())?;
        Some(self.phone_id(&env.path, id).to_string())
    }

    // ---- notices ----

    /// Tells phones that a run failed, where its session does not say so.
    pub(super) fn phone_automation_news(
        &mut self,
        news: &News,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let News::Ended { automation, run } = news else {
            return;
        };
        if automation.tell_me == TellMe::Never || !frames::needs_notice(run) {
            return;
        }
        let Some(why) = frames::failure(&automation.steps, run) else {
            return;
        };
        let computer = phone::Settings::load().relay_label().unwrap_or_default();
        let candidate = Candidate {
            session: frames::notice_key(automation.id),
            kind: Kind::Error,
            turn_secs: None,
            payload: push::automation_notice(automation.id, &computer, &automation.name, &why),
        };
        let looking = self.phones_on_automation(automation.id);
        self.offer_notice(candidate, &looking, window, cx);
    }

    /// Whether what a waiting notice about automation `id` says still holds.
    /// One whose history a phone has on screen is seen.
    pub(super) fn phone_automation_failed(&self, id: u64) -> bool {
        let failed = |run: &Run| matches!(run.state, RunState::Failed(_));
        self.phones_on_automation(id).is_empty() && self.automation_last_run(id).is_some_and(failed)
    }

    /// The phones with the history of automation `id` open.
    fn phones_on_automation(&self, id: u64) -> Vec<ClientId> {
        let open = self.phone.iter().flat_map(|l| &l.automations.watched.open);
        open.filter(|(client, on)| **on == id && !self.phone_hidden(**client))
            .map(|(client, _)| *client)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_gets_only_what_it_watches_and_only_when_it_changed() {
        let mut w = Watched::default();
        let due = |w: &mut Watched, list: &str| {
            let mut out = w.due(|| list.to_string(), |id| format!("history {id}"));
            out.sort();
            out
        };
        // An older phone never asks, so it never hears.
        assert!(due(&mut w, "a").is_empty());
        w.list.insert(1);
        w.list.insert(2);
        w.open.insert(2, 7);
        let at = |client: ClientId, frame: &str| (client, frame.to_string());
        assert_eq!(
            due(&mut w, "a"),
            [at(1, "a"), at(2, "a"), at(2, "history 7")]
        );
        assert!(due(&mut w, "a").is_empty());
        assert_eq!(due(&mut w, "b"), [at(1, "b"), at(2, "b")]);
        w.open.insert(2, 8);
        assert_eq!(due(&mut w, "b"), [at(2, "history 8")]);
        w.forget(2);
        assert_eq!(due(&mut w, "c"), [at(1, "c")]);
        assert!(w.open.is_empty() && w.sent_history.is_empty());
    }
}
