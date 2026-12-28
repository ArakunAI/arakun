//! The window's side of `arakun automation`: it reads and runs the
//! automations, and changes them. What a session's agent wants to change
//! first goes to the person, as a card in that session, and so does a run of
//! its that merges.

use std::path::{Path, PathBuf};

use futures::channel::oneshot;
use gpui::{AppContext as _, Context, Task, Window};

use super::Shell;
use super::automation_cli_servers::{make_there, started};
use super::automations::{main_env, needs_folder};
use super::commands::action_reply;
use crate::actions::{self, Act, Caller};
use crate::agent::secret::Why;
use crate::agent::{AgentKind, Setting, acp_label};
use crate::automation::approval::{self, Approval, Change};
use crate::automation::cli::{self, Cmd, Flags, Place, Wrong};
use crate::automation::remote::{Asker, Listed};
use crate::automation::sentence::Clock;
use crate::automation::{
    Automation, Cause, Entry, MadeBy, NotRun, Place as On, Run, RunsIn, Step, cli_text,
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

/// What the person answers on a card, once they do.
type Answer = oneshot::Receiver<Result<bool, Why>>;

pub(super) fn window_gone() -> Reply {
    Reply::err("the window is gone")
}

pub(super) fn gone() -> Reply {
    Reply::err("that automation is gone")
}

/// Why nothing happened, once the card is answered; None when it was allowed.
/// `nothing` says what did not: `nothing was changed`.
fn not_allowed(answer: Result<bool, Why>, nothing: &str) -> Option<Reply> {
    match answer {
        Ok(true) => None,
        Ok(false) => Some(refused(
            "declined",
            format!("the person did not allow it; {nothing}"),
        )),
        Err(Why::TimedOut) => Some(refused(
            "timed-out",
            format!("nobody answered in 10 minutes; {nothing}"),
        )),
        Err(why) => Some(refused(
            "declined",
            format!("nobody answered: {}; {nothing}", why.as_str()),
        )),
    }
}

pub(super) const NOT_CHANGED: &str = "nothing was changed";
const NOT_RUN: &str = "nothing ran";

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
        let reply = match cli::parse(&words) {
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
                                Ok(Some(run)) => match this.automation_run(run) {
                                    Some(run) => run_reply(Some(run)),
                                    // Its server says how it stands right after.
                                    None => started(run),
                                },
                                Ok(None) => gone(),
                                Err(reply) => reply,
                            });
                            let _ = done.send(reply.unwrap_or_else(|_| window_gone()));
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
    /// A session's run that merges waits for the person's answer to a card.
    /// A server runs its own and reads the event itself; it is told whose run
    /// it is, for the same rules. No automation of a server's merges yet
    /// (`Automation::fits_server`), so none of them asks.
    pub(super) fn run_by_command(
        &mut self,
        id: u64,
        pull: Option<u64>,
        session: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<Result<Option<u64>, Reply>>, String> {
        if let Some(e) = self.automation(id) {
            cli::run_about(&e.automation.trigger, pull)?;
        }
        let there = self.automation_server(id).is_some();
        let event = match there {
            true => Task::ready(Ok(None)),
            false => self.event_for_run(id, pull, cx),
        };
        let failed = |why: String| Reply::err(format!("{NOT_RUN}: {why}"));
        Ok(cx.spawn_in(window, async move |this, cx| {
            let cause = Cause::Command { session };
            // Before anyone is asked. A server looks itself.
            let refused = this.update(cx, |this, cx| this.agent_refused(id, &cause, cx));
            if let Some(why) = refused.unwrap_or_default() {
                return Err(failed(why));
            }
            let event = event.await.map_err(failed)?;
            let asked = this
                .update(cx, |this, cx| this.ask_before_run(id, &cause, cx))
                .unwrap_or_else(|_| Err(window_gone()))?;
            let read = match asked {
                Some((a, answer)) => {
                    let answer = answer.await.unwrap_or(Err(Why::Closed));
                    if let Some(reply) = not_allowed(answer, NOT_RUN) {
                        return Err(reply);
                    }
                    Some(a)
                }
                None => None,
            };
            let ran = this
                .update_in(cx, |this, window, cx| {
                    if let Some(read) = &read {
                        this.still_as_read(read, NOT_RUN)?;
                    }
                    if there {
                        return Ok(this.run_on_server(id, pull, Asker::of(&cause), cx));
                    }
                    let ran = this.run_now(id, cause, event, window, cx);
                    let ran = ran.map_err(|e| match e {
                        NotRun::NotSaved(why) => format!("it could not be saved: {why}"),
                        NotRun::Refused(why) => why,
                    });
                    Ok(ran.transpose().map(Task::ready))
                })
                .unwrap_or_else(|_| Err(window_gone()))?;
            match ran {
                Some(ran) => ran.await.map(Some).map_err(failed),
                None => Ok(None),
            }
        }))
    }

    /// The automation `act` runs, also behind a pin, when `caller` may run it.
    /// None goes on to `run_action`, which says why not.
    pub(super) fn automation_to_run(
        &mut self,
        act: &Act,
        caller: Caller,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        actions::gate(act.def(), caller).ok()?;
        let pinned = match act {
            Act::Pinned(n) => Some(self.pinned_act(usize::from(*n).checked_sub(1)?, cx)?),
            _ => None,
        };
        let act = pinned.as_ref().unwrap_or(act);
        actions::gate(act.def(), caller).ok()?;
        match act {
            Act::RunAutomation(id) => self.automation(*id).map(|_| *id),
            _ => None,
        }
    }

    /// Answers `arakun action run run-automation` from a session once the run
    /// started or did not: the agent is told what the person said.
    pub(super) fn reply_once_run(
        &mut self,
        id: u64,
        ran: Result<Task<Result<Option<u64>, Reply>>, String>,
        action: String,
        env: Option<PathBuf>,
        done: oneshot::Sender<Reply>,
        cx: &mut Context<Self>,
    ) {
        let name = self.automation(id).map(|e| e.automation.name.clone());
        let started = format!("run automation {id} {}", name.unwrap_or_default());
        cx.spawn(async move |_, _| {
            let reply = match ran {
                Ok(ran) => match ran.await {
                    Ok(Some(_)) => action_reply(&action, env.as_deref(), Ok(started)),
                    Ok(None) => gone(),
                    Err(reply) => reply,
                },
                Err(why) => refused("bad-argument", why),
            };
            let _ = done.send(reply);
        })
        .detach();
    }

    /// The card a run needs first, and the automation as the person reads it.
    #[allow(clippy::type_complexity)] // read in one place, right above
    fn ask_before_run(
        &self,
        id: u64,
        cause: &Cause,
        cx: &mut Context<Self>,
    ) -> Result<Option<(Automation, Answer)>, Reply> {
        let Some(a) = self.automation(id).map(|e| e.automation.clone()) else {
            return Ok(None);
        };
        let Some(session) = approval::asks_first(&a, cause) else {
            return Ok(None);
        };
        let answer = self.ask_in(session, Change::RunNow, None, &a, NOT_RUN, cx)?;
        Ok(Some((a, answer)))
    }

    /// Shows the card for `change` in `session`. `nothing` says what did not
    /// happen when that session is not open.
    fn ask_in(
        &self,
        session: &str,
        change: Change,
        before: Option<&Automation>,
        after: &Automation,
        nothing: &str,
        cx: &mut Context<Self>,
    ) -> Result<Answer, Reply> {
        let Some(thread) = self.thread_of(session) else {
            return Err(refused(
                "not-now",
                format!(
                    "a person has to allow this in session {session}, which is not open in this \
                     Arakun; {nothing}"
                ),
            ));
        };
        let agent = thread.read(cx).kind().label().to_string();
        let ask = self.automation_approval(change, before, after, agent);
        Ok(thread.update(cx, |t, cx| t.ask_automation(ask, cx)))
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

    /// Makes the change: at once for a person's own command, and once they
    /// allowed it in the session for an agent's.
    fn want_change(
        &mut self,
        wanted: Wanted,
        session: Option<String>,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (change, before, after) = (wanted.change, wanted.before.as_ref(), &wanted.after);
        let asked =
            session.map(|session| self.ask_in(&session, change, before, after, NOT_CHANGED, cx));
        let answer = match asked.transpose() {
            Ok(answer) => answer,
            Err(reply) => {
                let _ = done.send(reply);
                return;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = answer {
                let answer = answer.await.unwrap_or(Err(Why::Closed));
                if let Some(reply) = not_allowed(answer, NOT_CHANGED) {
                    let _ = done.send(reply);
                    return;
                }
            }
            let reply = match on_a_server(wanted.before.as_ref(), &wanted.after) {
                true => make_there(&this, wanted, cx).await,
                false => this
                    .update_in(cx, |this, window, cx| this.make_change(wanted, window, cx))
                    .unwrap_or_else(|_| window_gone()),
            };
            let _ = done.send(reply);
        })
        .detach();
    }

    /// Why nothing happens when the automation is not as the person read it on
    /// the card, which waited. `nothing` says what did not happen.
    pub(super) fn still_as_read(&self, read: &Automation, nothing: &str) -> Result<(), Reply> {
        match self.automation(read.id) {
            None => Err(gone()),
            Some(e) if e.automation != *read => {
                Err(Reply::err(format!("it changed in the meantime; {nothing}")))
            }
            Some(_) => Ok(()),
        }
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
        if let Some(Err(reply)) = before.map(|b| self.still_as_read(&b, NOT_CHANGED)) {
            return reply;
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
            // Not a change to the list: `run_by_command` runs it.
            Change::RunNow => return Reply::err(NOT_CHANGED),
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

    fn automation_approval(
        &self,
        change: Change,
        before: Option<&Automation>,
        a: &Automation,
        agent: String,
    ) -> Approval {
        let was_called = before
            .map(|b| b.name.clone())
            .filter(|name| *name != a.name);
        let project = self
            .projects
            .iter()
            .find(|p| Some(&p.path) == a.project.as_ref())
            .filter(|_| needs_folder(a));
        let folder = match &a.runs_in {
            // Agents start there as that computer's folder says.
            RunsIn::Main if a.place != On::ThisComputer => self.checkout_on_server(a),
            RunsIn::Main => project.and_then(main_env),
            RunsIn::Environment(path) => Some(path.clone()),
            // Made when it runs, so not known yet.
            RunsIn::NewEachTime | RunsIn::PullRequest => None,
        };
        let environment = folder.as_deref().and_then(|f| self.find_env(f));
        let mut runs_in = project.map_or_else(String::new, |p| {
            approval::runs_in(&a.runs_in, &p.name, environment.map(|e| e.name.as_ref()))
        });
        if on_a_server(before, a) {
            // The person must see which computer gets it.
            let on = self.computer_name(&a.place);
            runs_in = match runs_in.is_empty() {
                true => on,
                false => format!("{runs_in} · {on}"),
            };
        }
        Approval {
            agent,
            change,
            automation: a.clone(),
            was_called,
            runs_in,
            permissions: folder.and_then(|f| self.step_permissions(a, &f)),
        }
    }

    /// The permission level each agent of `a` starts with in `folder`, by
    /// name when they differ.
    fn step_permissions(&self, a: &Automation, folder: &Path) -> Option<String> {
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

/// Whether a change is about a server's automation, or brings one there.
fn on_a_server(before: Option<&Automation>, after: &Automation) -> bool {
    let there = |a: &Automation| a.place != On::ThisComputer;
    there(after) || before.is_some_and(there)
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
    fn an_unanswered_card_says_what_did_not_happen() {
        assert!(not_allowed(Ok(true), NOT_CHANGED).is_none());
        for (answer, code) in [
            (Ok(false), "declined"),
            (Err(Why::TimedOut), "timed-out"),
            (Err(Why::Stopped), "declined"),
            (Err(Why::Closed), "declined"),
        ] {
            for nothing in ["nothing was changed", "nothing ran"] {
                let reply = not_allowed(answer, nothing).unwrap();
                assert!(!reply.ok);
                assert!(reply.message.ends_with(nothing));
                assert_eq!(reply.code.as_deref(), Some(code));
            }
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
