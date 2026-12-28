//! The window's side of `arakun automation`: it reads and runs the
//! automations, and changes them. What a session's agent wants to change
//! first goes to the person, as a card in that session.

use std::path::{Path, PathBuf};

use futures::channel::oneshot;
use gpui::{AppContext as _, Context, Task, Window};

use super::Shell;
use super::automations::{main_env, needs_folder};
use crate::agent::secret::Why;
use crate::agent::{AgentKind, Setting, acp_label};
use crate::automation::approval::{self, Approval, Change};
use crate::automation::cli::{self, Cmd, Flags, Place, Wrong};
use crate::automation::remote::Listed;
use crate::automation::sentence::Clock;
use crate::automation::{
    Automation, Cause, Entry, MadeBy, Place as On, Run, RunsIn, Step, cli_text,
};
use crate::control::{Reply, Request};
use crate::model::{Project, unix_now};

/// A change to the list, and the automation as it was when it was asked.
pub(super) struct Wanted {
    pub(super) change: Change,
    pub(super) before: Option<Automation>,
    pub(super) after: Automation,
}

pub(super) fn refused(code: &str, message: impl Into<String>) -> Reply {
    Reply {
        code: Some(code.into()),
        ..Reply::err(message)
    }
}

pub(super) fn run_reply(run: Option<&Run>) -> Reply {
    match run {
        Some(run) => Reply {
            data: Some(Box::new(cli_text::run_json(run))),
            ..Reply::ok(cli_text::run(run))
        },
        None => Reply::err("no such run"),
    }
}

pub(super) fn gone() -> Reply {
    Reply::err("that automation is gone")
}

/// Why nothing changed, once the card is answered; None when it was allowed.
pub(super) fn not_allowed(answer: Result<bool, Why>) -> Option<Reply> {
    match answer {
        Ok(true) => None,
        Ok(false) => Some(refused(
            "declined",
            "the person did not allow it; nothing was changed",
        )),
        Err(Why::TimedOut) => Some(refused(
            "timed-out",
            "nobody answered in 10 minutes; nothing was changed",
        )),
        Err(why) => Some(refused(
            "declined",
            format!("nobody answered: {}; nothing was changed", why.as_str()),
        )),
    }
}

impl Shell {
    /// `args` are the subcommand, the session it ran in or nothing, and the
    /// rest as typed.
    pub(super) fn automation_command(
        &mut self,
        req: Request,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let [sub, session, rest @ ..] = req.args.as_slice() else {
            let _ = done.send(refused("bad-argument", "usage: arakun automation list"));
            return;
        };
        let words: Vec<String> = std::iter::once(sub).chain(rest).cloned().collect();
        let session = Some(session.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let now = unix_now();
        let cmd = cli::parse(&words);
        if let Ok(Cmd::Run { which, pull, .. }) = &cmd
            && let Ok(a) = self.automation_named(which)
            && a.place != On::ThisComputer
        {
            return self.run_there(&a, *pull, session, done, cx);
        }
        let reply = match cmd {
            Ok(Cmd::List { project, json }) => {
                self.list_automations(&req.cwd, project.as_deref(), json, now)
            }
            Ok(Cmd::Show { which, json }) => self.one_automation(&which, |e| {
                let last = self.automation_last_run(e.entry.automation.id);
                Reply::ok(if json {
                    pretty(&cli_text::entry_json(e, last))
                } else {
                    cli_text::show(e, last, now)
                })
            }),
            Ok(Cmd::History { which, count, json }) => self.one_automation(&which, |e| {
                let runs: Vec<&Run> = self
                    .automation_history(e.entry.automation.id)
                    .take(count)
                    .collect();
                Reply::ok(if json {
                    let runs: Vec<_> = runs.into_iter().map(cli_text::run_json).collect();
                    pretty(&runs.into())
                } else {
                    cli_text::history(&runs, now)
                })
            }),
            Ok(Cmd::Run { which, pull, .. }) => {
                let ran = self
                    .automation_named(&which)
                    .and_then(|a| self.run_by_command(a.id, pull, session, window, cx));
                match ran {
                    Ok(ran) => {
                        cx.spawn(async move |this, cx| {
                            let ran = ran.await;
                            let reply = this.update(cx, |this, _| match ran {
                                Ok(Some(run)) => run_reply(this.automation_run(run)),
                                Ok(None) => gone(),
                                Err(why) => Reply::err(format!("nothing ran: {why}")),
                            });
                            let _ = done
                                .send(reply.unwrap_or_else(|_| Reply::err("the window is gone")));
                        })
                        .detach();
                        return;
                    }
                    Err(why) => Reply::err(why),
                }
            }
            Ok(Cmd::RunState(run)) => run_reply(self.automation_run(run)),
            Ok(Cmd::Switch { which, on }) => match self.automation_named(&which) {
                Ok(a) if a.on == on => {
                    let state = if on { "on" } else { "off" };
                    Reply::ok(format!("{}  {} is {state} already", a.id, a.name))
                }
                Ok(a) => {
                    let wanted = Wanted {
                        change: if on { Change::TurnOn } else { Change::TurnOff },
                        before: Some(a.clone()),
                        after: Automation { on, ..a },
                    };
                    return self.want_change(wanted, session, done, window, cx);
                }
                Err(why) => Reply::err(why),
            },
            Ok(Cmd::Remove { which }) => match self.automation_named(&which) {
                Ok(a) => {
                    let wanted = Wanted {
                        change: Change::Remove,
                        before: Some(a.clone()),
                        after: a,
                    };
                    return self.want_change(wanted, session, done, window, cx);
                }
                Err(why) => Reply::err(why),
            },
            Ok(Cmd::Edit { which, flags }) => match self.automation_named(&which) {
                Ok(a) => {
                    let project = a.project.clone();
                    return self.read_flags(Some(a), project, flags, session, done, window, cx);
                }
                Err(why) => Reply::err(why),
            },
            Ok(Cmd::Add { project, flags }) => {
                match self.project_at(&req.cwd, project.as_deref()) {
                    Ok(project) => {
                        return self.read_flags(None, project, flags, session, done, window, cx);
                    }
                    Err(why) => refused("bad-argument", why),
                }
            }
            // The command checked its words before it sent them.
            Err(Wrong::Says(why)) => refused("bad-argument", why),
            Err(Wrong::Flag(flag)) => refused("bad-argument", format!("unknown flag {flag}")),
            Err(Wrong::Help | Wrong::Usage) => {
                refused("bad-argument", "arakun automation --help shows how it goes")
            }
        };
        let _ = done.send(reply);
    }

    /// Runs automation `id` for a command, on pull request `pull` or on what
    /// its trigger names: a branch trigger on the branch's current head. The
    /// event may have to be read from GitHub first, so the run's id, or why
    /// nothing ran, comes later. None: the automation went meanwhile.
    pub(super) fn run_by_command(
        &mut self,
        id: u64,
        pull: Option<u64>,
        session: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<Result<Option<u64>, String>>, String> {
        if let Some(e) = self.automation(id) {
            cli::run_about(&e.automation.trigger, pull)?;
        }
        let event = self.event_for_run(id, pull, cx);
        Ok(cx.spawn_in(window, async move |this, cx| {
            let event = event.await?;
            this.update_in(cx, |this, window, cx| {
                this.run_now(id, Cause::Command { session }, event, window, cx)
                    .map_err(|why| format!("it could not be saved: {why}"))
            })
            .unwrap_or_else(|_| Err("the window is gone".into()))
        }))
    }

    /// The project whose folder or environment `project`, else `cwd`, is in.
    /// None when `cwd` is in none of them.
    fn project_at(&self, cwd: &Path, project: Option<&str>) -> Result<Option<PathBuf>, String> {
        let dir = project.map_or_else(|| cwd.to_path_buf(), |p| cwd.join(p));
        let real = crate::platform::canonicalize(&dir).unwrap_or(dir);
        let found = self
            .env_for(&real)
            .and_then(|env| self.project_of_env(&env))
            .map(|p| p.path.clone());
        match (found, project) {
            (None, Some(given)) => Err(format!("no project of Arakun is at {given}")),
            (found, _) => Ok(found),
        }
    }

    fn list_automations(&self, cwd: &Path, project: Option<&str>, json: bool, now: u64) -> Reply {
        let project = match self.project_at(cwd, project) {
            Ok(project) => project,
            Err(why) => return refused("bad-argument", why),
        };
        // One without a project shows notices, wherever the person is.
        let here = |e: &&Entry| {
            let its = &e.automation.project;
            project.is_none() || its.is_none() || *its == project
        };
        let (shown, others): (Vec<&Entry>, Vec<&Entry>) = self.all_automations().partition(here);
        let rows: Vec<(Listed, Option<&Run>)> = shown
            .into_iter()
            .map(|e| (self.listed(e), self.automation_last_run(e.automation.id)))
            .collect();
        if json {
            let rows: Vec<_> = rows
                .iter()
                .map(|(e, run)| cli_text::entry_json(e, *run))
                .collect();
            return Reply::ok(pretty(&rows.into()));
        }
        Reply::ok(cli_text::list(
            &rows,
            project.is_some().then_some(others.len()),
            now,
        ))
    }

    fn one_automation(&self, which: &str, say: impl FnOnce(&Listed) -> Reply) -> Reply {
        match cli_text::only(which, &self.listed_as(which)) {
            Ok(e) => say(e),
            Err(why) => Reply::err(why),
        }
    }

    fn listed_as(&self, which: &str) -> Vec<Listed> {
        let found = self.find_automations(which).into_iter();
        found.map(|e| self.listed(e)).collect()
    }

    fn automation_named(&self, which: &str) -> Result<Automation, String> {
        let found = self.listed_as(which);
        let id = cli_text::only(which, &found)?.entry.automation.id;
        let found = self.automation(id);
        let found = found.map(|e| e.automation.clone());
        found.ok_or_else(|| "that automation is gone".into())
    }

    /// Makes what the flags say of `old`, or a new one, and goes on with it.
    #[allow(clippy::too_many_arguments)] // what one command line comes with
    fn read_flags(
        &mut self,
        old: Option<Automation>,
        project: Option<PathBuf>,
        flags: Flags,
        session: Option<String>,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self
            .projects
            .iter()
            .find(|p| Some(&p.path) == project.as_ref());
        let on = match flags.on().map(|name| self.computer_named(name)).transpose() {
            Ok(on) => on,
            Err(why) => {
                let _ = done.send(refused("bad-argument", why));
                return;
            }
        };
        let goes_on = on.as_ref().or(old.as_ref().map(|a| &a.place));
        let mut place = Place {
            environments: known.map(|p| environments(p, goes_on)).unwrap_or_default(),
            project,
            repo: None,
            on,
        };
        let folder = known.and_then(main_env).filter(|_| flags.needs_repo());
        cx.spawn_in(window, async move |this, cx| {
            if let Some(folder) = folder {
                // It runs `git`.
                place.repo = cx
                    .background_spawn(async move { super::palette::repo_slug(&folder) })
                    .await;
            }
            let clock = Clock::system(unix_now());
            let read = match &old {
                Some(old) => flags.edit(old.clone(), &place, &clock),
                None => flags.add(&place, &clock),
            };
            let mut after = match read {
                Ok(after) => after,
                Err(why) => {
                    let _ = done.send(refused("bad-argument", why));
                    return;
                }
            };
            if old.as_ref() == Some(&after) {
                let _ = done.send(Reply::ok("it is like that already"));
                return;
            }
            if let (None, Some(id)) = (&old, &session) {
                after.made_by = MadeBy::Session(id.clone());
            }
            let wanted = Wanted {
                change: if old.is_some() {
                    Change::Edit
                } else {
                    Change::Add
                },
                before: old,
                after,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.want_change(wanted, session, done, window, cx);
            });
        })
        .detach();
    }

    fn want_change(
        &mut self,
        wanted: Wanted,
        session: Option<String>,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Self::is_on_a_server(&wanted) {
            true => self.change_there(wanted, session, done, window, cx),
            false => self.want_automation(wanted, session, done, window, cx),
        }
    }

    /// Makes the change: at once for a person's own command, and once they
    /// allowed it in the session for an agent's.
    fn want_automation(
        &mut self,
        wanted: Wanted,
        session: Option<String>,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = session else {
            let _ = done.send(self.make_change(wanted, window, cx));
            return;
        };
        let Some(thread) = self.thread_of(&session) else {
            let _ = done.send(refused(
                "not-now",
                format!(
                    "a person has to allow this in session {session}, which is not open in this \
                     Arakun; nothing was changed"
                ),
            ));
            return;
        };
        let agent = thread.read(cx).kind().label().to_string();
        let ask = self.automation_approval(&wanted, agent);
        let answer = thread.update(cx, |t, cx| t.ask_automation(ask, cx));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await.unwrap_or(Err(Why::Closed));
            let reply = match not_allowed(answer) {
                Some(reply) => Ok(reply),
                None => this.update_in(cx, |this, window, cx| this.make_change(wanted, window, cx)),
            };
            let _ = done.send(reply.unwrap_or_else(|_| Reply::err("the window is gone")));
        })
        .detach();
    }

    fn make_change(
        &mut self,
        wanted: Wanted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let Wanted {
            change,
            before,
            after,
        } = wanted;
        // The card waited: what the person read must still be what changes.
        if let Some(before) = &before {
            match self.automation(before.id) {
                None => return gone(),
                Some(e) if e.automation != *before => {
                    return Reply::err("it changed in the meantime; nothing was changed");
                }
                Some(_) => {}
            }
        }
        let (id, name) = (after.id, after.name.clone());
        let changed = match change {
            Change::Add => self.add_automation(after, window, cx),
            Change::Edit => self.change_automation(after, window, cx).map(|_| id),
            Change::TurnOn | Change::TurnOff => {
                self.set_automation_on(id, change == Change::TurnOn, window, cx);
                Ok(id)
            }
            Change::Remove => {
                self.remove_automation(id, window, cx);
                return Reply::ok(format!("removed {id}  {name}"));
            }
        };
        let verb = match change {
            Change::Add => "added",
            Change::Edit => "changed",
            Change::TurnOn => "turned on",
            _ => "turned off",
        };
        match changed.map(|id| self.automation(id)) {
            Ok(Some(e)) => Reply {
                data: Some(Box::new(cli_text::entry_json(&self.listed(e), None))),
                ..Reply::ok(cli_text::saved(verb, &self.listed(e), unix_now()))
            },
            Ok(None) => gone(),
            Err(why) => refused("bad-argument", why.describe()),
        }
    }

    pub(super) fn automation_approval(&self, wanted: &Wanted, agent: String) -> Approval {
        let a = &wanted.after;
        let was_called = wanted
            .before
            .as_ref()
            .map(|b| b.name.clone())
            .filter(|name| *name != a.name);
        let project = self
            .projects
            .iter()
            .find(|p| Some(&p.path) == a.project.as_ref())
            .filter(|_| needs_folder(a));
        let folder = match &a.runs_in {
            RunsIn::Main => project.and_then(main_env),
            RunsIn::Environment(path) => Some(path.clone()),
            // Made when it runs, so not known yet.
            RunsIn::NewEachTime | RunsIn::PullRequest => None,
        };
        let environment = folder.as_deref().and_then(|f| self.find_env(f));
        Approval {
            agent,
            change: wanted.change,
            automation: a.clone(),
            was_called,
            runs_in: project.map_or_else(String::new, |p| {
                approval::runs_in(&a.runs_in, &p.name, environment.map(|e| e.name.as_ref()))
            }),
            permissions: folder.and_then(|f| self.step_permissions(a, &f)),
        }
    }

    /// The permission level each agent of `a` starts with in `folder`, by
    /// name when they differ.
    pub(super) fn step_permissions(&self, a: &Automation, folder: &Path) -> Option<String> {
        let mut levels: Vec<(AgentKind, String)> = Vec::new();
        for step in &a.steps {
            let Step::Agent { agent, .. } = step else {
                continue;
            };
            let kind = self.step_agent(agent.as_deref(), Some(folder))?;
            if levels.iter().any(|(k, _)| *k == kind) {
                continue;
            }
            let (current, options) = self.draft_choices(folder, kind, Setting::Mode)?;
            levels.push((kind, acp_label(Setting::Mode, &current, &options)));
        }
        permission_line(&levels)
    }
}

fn permission_line(levels: &[(AgentKind, String)]) -> Option<String> {
    let (_, first) = levels.first()?;
    if levels.iter().all(|(_, level)| level == first) {
        return Some(first.clone()).filter(|l| !l.is_empty());
    }
    let named: Vec<String> = levels
        .iter()
        .map(|(kind, level)| format!("{}: {level}", kind.label()))
        .collect();
    Some(named.join(", "))
}

/// Its environments by folder, name and branch, but the main checkout, which
/// goes by `main`: those on the server `on` is, if it is one.
fn environments(project: &Project, on: Option<&On>) -> Vec<(PathBuf, String, String)> {
    let main = main_env(project);
    project
        .environments
        .iter()
        .filter(|e| match on {
            Some(On::Server(id)) => {
                !e.is_checkout && e.remote.as_ref().is_some_and(|r| r.server == *id)
            }
            _ => Some(&e.path) != main.as_ref(),
        })
        .map(|e| (e.path.clone(), e.name.to_string(), e.branch.to_string()))
        .collect()
}

fn pretty(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unanswered_card_says_nothing_changed() {
        assert!(not_allowed(Ok(true)).is_none());
        for (answer, code) in [
            (Ok(false), "declined"),
            (Err(Why::TimedOut), "timed-out"),
            (Err(Why::Stopped), "declined"),
            (Err(Why::Closed), "declined"),
        ] {
            let reply = not_allowed(answer).unwrap();
            assert!(!reply.ok);
            assert!(reply.message.contains("nothing was changed"));
            assert_eq!(reply.code.as_deref(), Some(code));
            assert_eq!(crate::actions::exit_code(code), 3);
        }
    }

    #[test]
    fn agents_on_one_level_name_it_once() {
        let edits = || "Accept edits".to_string();
        let (claude, codex) = (AgentKind::Claude, AgentKind::Codex);
        assert_eq!(permission_line(&[]), None);
        assert_eq!(permission_line(&[(claude, edits())]), Some(edits()));
        assert_eq!(
            permission_line(&[(claude, edits()), (codex, edits())]),
            Some(edits())
        );
        assert_eq!(
            permission_line(&[(claude, edits()), (codex, "Full access".into())]),
            Some(format!(
                "{}: Accept edits, {}: Full access",
                claude.label(),
                codex.label()
            ))
        );
    }
}
