//! `arakun automation` for what is on a paired server, or goes there. The
//! server answers later, so the reply waits for it. A session's agent that
//! changes one waits for the person first, as with one of this computer.

use std::path::PathBuf;

use futures::channel::oneshot;
use gpui::{AsyncWindowContext, Context, Task, WeakEntity, Window};

use super::Shell;
use super::automation_cli::{Wanted, gone, not_allowed, refused, run_reply};
use crate::agent::secret::Why;
use crate::automation::approval::Change;
use crate::automation::cli::{self, HERE};
use crate::automation::remote::{Asker, Listed};
use crate::automation::{Automation, Entry, Place, RunsIn, cli_text};
use crate::control::Reply;
use crate::model::unix_now;

impl Shell {
    /// `e` as the command prints it: a server by its name, not by the id the
    /// app keeps it under.
    pub(super) fn listed(&self, e: &Entry) -> Listed {
        let id = e.automation.id;
        let mut entry = e.clone();
        let mut stale = None;
        let next = match &e.automation.place {
            Place::ThisComputer => e.next(),
            Place::Server(server) => {
                let name = self.automation_server_name(server);
                stale = self.automations.servers.stale_since(server);
                entry.automation.place = Place::Server(name);
                self.automation_next(id)
            }
        };
        Listed { entry, next, stale }
    }

    /// The computer `--on` names.
    pub(super) fn computer_named(&self, name: &str) -> Result<Place, String> {
        let servers = self.server_targets().into_iter();
        let servers: Vec<_> = servers.map(|s| (s.id, s.name.to_string())).collect();
        place_named(name, &servers)
    }

    /// Runs `a` on the server that has it, and replies once it started there.
    pub(super) fn run_there(
        &mut self,
        a: &Automation,
        pull: Option<u64>,
        session: Option<String>,
        done: oneshot::Sender<Reply>,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = cli::run_about(&a.trigger, pull) {
            let _ = done.send(Reply::err(why));
            return;
        }
        let asker = Some(Asker { session });
        let Some(ran) = self.run_on_server(a.id, pull, asker, cx) else {
            let _ = done.send(gone());
            return;
        };
        cx.spawn(async move |this, cx| {
            let ran = ran.await;
            let reply = this.update(cx, |this, _| match ran {
                // The server sends how the run stands right after its answer.
                Ok(run) => match this.automation_run(run) {
                    Some(run) => run_reply(Some(run)),
                    None => started(run),
                },
                Err(why) => Reply::err(format!("nothing ran: {why}")),
            });
            let _ = done.send(reply.unwrap_or_else(|_| Reply::err("the window is gone")));
        })
        .detach();
    }

    /// The folder of its server that `a` works in, once that is there.
    fn folder_on_server(&self, a: &Automation) -> Option<PathBuf> {
        let Place::Server(id) = &a.place else {
            return None;
        };
        match &a.runs_in {
            RunsIn::Environment(path) => Some(path.clone()),
            RunsIn::Main => {
                let mut projects = self.projects.iter();
                let project = projects.find(|p| Some(&p.path) == a.project.as_ref())?;
                let mut envs = project.environments.iter();
                let there = envs.find(|e| {
                    let remote = e.remote.as_ref();
                    e.is_checkout && remote.is_some_and(|r| r.server == *id)
                });
                there.map(|e| e.path.clone())
            }
            // Made when it runs, so not known yet.
            RunsIn::NewEachTime | RunsIn::PullRequest => None,
        }
    }

    /// Whether a change is about a server's automation, or brings one there.
    pub(super) fn is_on_a_server(wanted: &Wanted) -> bool {
        let there = |a: &Automation| a.place != Place::ThisComputer;
        there(&wanted.after) || wanted.before.as_ref().is_some_and(there)
    }

    /// Makes a change that a server has a part in: at once for a person's own
    /// command, and once they allowed it in the session for an agent's.
    pub(super) fn change_there(
        &mut self,
        wanted: Wanted,
        session: Option<String>,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = match session {
            None => None,
            Some(session) => {
                let Some(thread) = self.thread_of(&session) else {
                    let _ = done.send(refused(
                        "not-now",
                        format!(
                            "a person has to allow this in session {session}, which is not open \
                             in this Arakun; nothing was changed"
                        ),
                    ));
                    return;
                };
                let agent = thread.read(cx).kind().label().to_string();
                let mut ask = self.automation_approval(&wanted, agent);
                let a = &wanted.after;
                if a.place != Place::ThisComputer {
                    // Agents start there as that computer's folder says.
                    let folder = self.folder_on_server(a);
                    ask.permissions = folder.and_then(|f| self.step_permissions(a, &f));
                }
                // The person must see which computer gets it.
                let on = self.computer_name(&wanted.after.place);
                ask.runs_in = match ask.runs_in.is_empty() {
                    true => on,
                    false => format!("{} · {on}", ask.runs_in),
                };
                Some(thread.update(cx, |t, cx| t.ask_automation(ask, cx)))
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Some(answer) = answer {
                let answer = answer.await.unwrap_or(Err(Why::Closed));
                if let Some(reply) = not_allowed(answer) {
                    let _ = done.send(reply);
                    return;
                }
            }
            let reply = make_there(&this, wanted, cx).await;
            let _ = done.send(reply);
        })
        .detach();
    }

    /// Starts the change, as it was allowed.
    fn begin_there(
        &mut self,
        wanted: Wanted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<Result<Reply, String>>, Reply> {
        let Wanted {
            change,
            before,
            after,
        } = wanted;
        // The card waited: what the person read must still be what changes.
        if let Some(before) = &before {
            match self.automation(before.id) {
                None => return Err(gone()),
                Some(e) if e.automation != *before => {
                    return Err(Reply::err(
                        "it changed in the meantime; nothing was changed",
                    ));
                }
                Some(_) => {}
            }
        }
        let id = after.id;
        let on = self.computer_name(&before.as_ref().unwrap_or(&after).place);
        let verb = match change {
            Change::Add => "added",
            Change::Edit if before.is_some_and(|b| b.place != after.place) => "moved",
            Change::Edit => "changed",
            Change::TurnOn => "turned on",
            _ => "turned off",
        };
        Ok(match change {
            Change::Add | Change::Edit => {
                let kept = self.keep_automation(after, window, cx);
                cx.spawn(async move |this, cx| {
                    let kept = kept.await?;
                    let said = this.update(cx, |this, _| this.said(verb, kept.id));
                    let mut reply = said.unwrap_or_else(|_| gone());
                    if let Some(note) = kept.note {
                        reply.message = format!("{}\n{note}", reply.message);
                    }
                    Ok(reply)
                })
            }
            Change::TurnOn | Change::TurnOff => {
                let done = self.switch_automation(id, change == Change::TurnOn, window, cx);
                cx.spawn(async move |this, cx| {
                    done.await.map_err(|why| why.describe(&on))?;
                    let said = this.update(cx, |this, _| this.said(verb, id));
                    Ok(said.unwrap_or_else(|_| gone()))
                })
            }
            Change::Remove => {
                let removed = format!("removed {}  {}", self.typed_id(id), after.name);
                let done = self.delete_automation(id, window, cx);
                cx.spawn(async move |_, _| {
                    done.await.map_err(|why| why.describe(&on))?;
                    Ok(Reply::ok(removed))
                })
            }
        })
    }

    fn typed_id(&self, id: u64) -> String {
        let found = self.automation(id).map(|e| cli_text::id(&self.listed(e)));
        found.unwrap_or_else(|| id.to_string())
    }

    /// The line after a change to automation `id`.
    fn said(&self, verb: &str, id: u64) -> Reply {
        let Some(e) = self.automation(id) else {
            return gone();
        };
        let e = self.listed(e);
        Reply {
            data: Some(Box::new(cli_text::entry_json(&e, None))),
            ..Reply::ok(cli_text::saved(verb, &e, unix_now()))
        }
    }
}

async fn make_there(
    shell: &WeakEntity<Shell>,
    wanted: Wanted,
    cx: &mut AsyncWindowContext,
) -> Reply {
    let begun = shell.update_in(cx, |s, window, cx| s.begin_there(wanted, window, cx));
    match begun {
        Ok(Ok(done)) => done
            .await
            .unwrap_or_else(|why| refused("bad-argument", why)),
        Ok(Err(reply)) => reply,
        Err(_) => Reply::err("the window is gone"),
    }
}

/// Of a run whose server has not said yet how it stands: `run --wait` asks on.
fn started(run: u64) -> Reply {
    Reply {
        data: Some(Box::new(serde_json::json!({ "id": run }))),
        ..Reply::ok(format!(
            "run {}: started",
            crate::automation::remote::own_id(run)
        ))
    }
}

/// The computer called `name`, among the paired servers' ids and names. Two
/// can have one name, which is the machine's own: then their ids tell them
/// apart.
fn place_named(name: &str, servers: &[(String, String)]) -> Result<Place, String> {
    if name == HERE {
        return Ok(Place::ThisComputer);
    }
    if servers.iter().any(|(id, _)| id == name) {
        return Ok(Place::Server(name.into()));
    }
    let named = servers.iter().filter(|(_, n)| n == name);
    let ids: Vec<&str> = named.map(|(id, _)| id.as_str()).collect();
    match ids.as_slice() {
        [id] => Ok(Place::Server(id.to_string())),
        [] => {
            let known = servers.iter().map(|(_, n)| n.as_str());
            let known: Vec<&str> = std::iter::once(HERE).chain(known).collect();
            Err(format!(
                "no paired server is called `{name}`; --on takes {}",
                known.join(", ")
            ))
        }
        _ => Err(format!(
            "{} paired servers are called `{name}`; --on takes their ids too: {}",
            ids.len(),
            ids.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_named_by_its_name_or_by_its_id_when_two_share_one() {
        let of = |id: &str, name: &str| (id.to_string(), name.to_string());
        let servers = [
            of("a1", "build-box"),
            of("b2", "studio"),
            of("c3", "studio"),
        ];
        let on = |name| place_named(name, &servers);
        assert_eq!(on("this-computer"), Ok(Place::ThisComputer));
        assert_eq!(on("build-box"), Ok(Place::Server("a1".into())));
        assert_eq!(on("c3"), Ok(Place::Server("c3".into())));
        assert!(on("studio").unwrap_err().ends_with("ids too: b2, c3"));
        assert!(on("nope").unwrap_err().contains("this-computer, build-box"));
    }
}
