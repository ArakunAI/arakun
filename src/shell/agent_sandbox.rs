//! A sandboxed agent's `arakun agent`: what the window lets through.
//!
//! The sandbox socket takes the subcommands (`control::sandbox_allows`).
//! Here the window checks who asks and for what, so that nothing a
//! sandboxed agent starts or reaches is outside its own sandbox:
//!
//! - **Who asks** is the session the request's token names
//!   ([`crate::agent::caller`]), and it leads a swarm. `ARAKUN_SESSION` and
//!   the folder a request names are the sender's word, and count for nothing.
//! - **A worker starts** only in an environment of that session's own
//!   project, where its agent runs sandboxed too, and never on Workers AI,
//!   whose tools run inside Arakun.
//! - **The other commands** take only that session's own workers and the
//!   tickets of its own starts, by their whole id, and a worker only while
//!   it is inside too: Sandbox agents may have been turned on after it
//!   started.

use std::path::{Path, PathBuf};

use gpui::App;

use super::Shell;
use crate::agent::swarm::{self, Link};
use crate::agent::{caller, sandbox, workers_ai};
use crate::control::{self, Request};

/// A folder a sandboxed captain names for a worker, as the window knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// In this environment of the captain's own project, sandboxed.
    Inside(PathBuf),
    /// In no environment of the captain's project.
    Outside,
    /// In one, but a session there would run outside the sandbox now.
    Open(String),
}

impl Shell {
    /// A request from the sandbox socket, as the rest of the window may
    /// trust it: its caller, folder and target are the checked ones. `Err`
    /// is the refusal the agent reads.
    pub(super) fn sandboxed_agent(&self, mut req: Request, cx: &App) -> Result<Request, String> {
        let named = caller::take(&mut req.args).and_then(|token| caller::session_of(&token));
        let sessions = || {
            (self.projects.iter().enumerate()).flat_map(|(pi, p)| {
                let sessions = p.environments.iter().flat_map(|e| &e.sessions);
                sessions.map(move |s| (pi, s))
            })
        };
        let captain = (named.as_deref())
            .and_then(|id| sessions().find(|(_, s)| s.id.as_ref() == id && s.captain));
        let links: Vec<Link> = sessions()
            .map(|(_, s)| Link {
                id: &s.id,
                opened_by: s.opened_by.as_deref(),
            })
            .collect();
        let facts = Facts {
            captain: captain.map(|(_, s)| s.id.as_ref()),
            links: &links,
        };
        checked(
            req,
            &facts,
            |ticket| self.start_queue.opener(ticket).map(str::to_string),
            |dir| match captain {
                Some((project, _)) => self.place_in(project, dir),
                None => Place::Outside,
            },
            |id| captain.is_some_and(|(project, _)| self.runs_inside(project, id, cx)),
        )
    }

    /// Whether session `id` is in project `project` and inside its sandbox:
    /// its environment's sessions run sandboxed, and its agent, when it runs
    /// already, does.
    fn runs_inside(&self, project: usize, id: &str, cx: &App) -> bool {
        self.projects[project].environments.iter().any(|e| {
            let found = e.sessions.iter().find(|s| s.id.as_ref() == id);
            found.is_some_and(|s| {
                let live = s.live.as_ref().map(|l| l.thread.read(cx));
                !live.is_some_and(|t| t.runs_unsandboxed()) && stays_inside(&e.path).is_ok()
            })
        })
    }

    /// Where `dir` is for a worker of a sandboxed session of project
    /// `project`. Only an environment the window lists already counts: a
    /// sandboxed agent never makes it register a project.
    fn place_in(&self, project: usize, dir: &Path) -> Place {
        let real = crate::platform::canonicalize(dir).ok();
        let found = [real.as_deref(), Some(dir)]
            .into_iter()
            .flatten()
            .find_map(|dir| self.env_for(dir));
        let own = |env: &Path| {
            let environments = &self.projects[project].environments;
            environments.iter().any(|e| e.path == env)
        };
        match found.filter(|env| own(env)) {
            Some(env) => match stays_inside(&env) {
                Ok(()) => Place::Inside(env),
                Err(why) => Place::Open(why),
            },
            None => Place::Outside,
        }
    }
}

/// Why a sandboxed agent's worker can't start in the environment at `env`: a
/// session there would not run sandboxed. `Ok` when it would.
pub(super) fn stays_inside(env: &Path) -> Result<(), String> {
    match sandbox::wanted(env) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            // l10n: a reply to `arakun agent`, read by the agent that ran it.
            "{} is not sandboxed, so a sandboxed session can't start a worker there",
            env.display()
        )),
        Err(why) => Err(why),
    }
}

// l10n: a reply to `arakun agent`, read by the agent that ran it.
const NOT_A_CAPTAIN: &str = "in a sandboxed project only a session that leads a swarm runs `arakun agent`: the user turns Swarm on in the composer's setup menu";

/// Who asks, as the window found it.
struct Facts<'a> {
    /// The session the request's token names, when that session leads a swarm.
    captain: Option<&'a str>,
    /// Every session with its opener.
    links: &'a [Link<'a>],
}

/// The check itself, on plain values. `ticket_opener` is the session that
/// asked for a queued start, `place` where a folder is for this captain, and
/// `inside` whether a session is in the captain's project and its sandbox.
fn checked(
    mut req: Request,
    facts: &Facts,
    ticket_opener: impl Fn(&str) -> Option<String>,
    place: impl Fn(&Path) -> Place,
    inside: impl Fn(&str) -> bool,
) -> Result<Request, String> {
    let captain = facts.captain.ok_or(NOT_A_CAPTAIN)?;
    let worker = |id: &str| swarm::is_worker_of(facts.links, captain, id);
    let own = |named: &str| {
        // A start that is no session yet is held to the sandbox when it starts.
        if let Some(opener) = ticket_opener(named) {
            if opener == captain || worker(&opener) {
                return Ok(());
            }
        } else if worker(named) {
            return match inside(named) {
                true => Ok(()),
                false => Err(format!(
                    // l10n: a reply to `arakun agent`, read by the agent that ran it.
                    "{named} runs outside this project's sandbox, so a sandboxed session can't reach it"
                )),
            };
        }
        // One answer for every id that is not its own: a session of another
        // swarm, one that does not exist and the start of an id all read alike.
        Err(format!(
            // l10n: a reply to `arakun agent`, read by the agent that ran it.
            "{named} is not a worker of this session, or a start it asked for"
        ))
    };
    let arg = |req: &Request, i: usize| req.args.get(i).cloned().unwrap_or_default();
    match arg(&req, 0).as_str() {
        "new" => {
            // [new, model, dir, title, ask, prompt, effort, mode, worktree, after, opener, …]
            if arg(&req, 1).starts_with(workers_ai::CLI_PREFIX) {
                // l10n: a reply to `arakun agent`, read by the agent that ran it.
                return Err("Workers AI can't run in the sandbox: start the worker with `--agent claude` or `--agent opencode`".into());
            }
            let dir = match arg(&req, 2).as_str() {
                "" => req.cwd.clone(),
                dir => PathBuf::from(dir),
            };
            let env = match place(&dir) {
                Place::Inside(env) => env,
                Place::Open(why) => return Err(why),
                Place::Outside => {
                    return Err(format!(
                        // l10n: a reply to `arakun agent`, read by the agent that ran it.
                        "a sandboxed session starts workers in its own project only, and {} is not in it",
                        dir.display()
                    ));
                }
            };
            let after = arg(&req, 9);
            if !after.is_empty() {
                own(&after)?;
            }
            if req.args.len() <= control::OPENER_ARG {
                req.args.resize(control::OPENER_ARG + 1, String::new());
            }
            // The environment, not the folder in it: a session starts at its
            // environment's root, and git is asked about that folder only.
            req.args[2] = env.display().to_string();
            req.args[control::OPENER_ARG] = captain.to_string();
            req.cwd = env;
        }
        sub @ ("send" | "stop" | "log" | "status") => {
            own(&arg(&req, 1))?;
            if sub == "stop" {
                // Who stopped it is the caller, whatever the request says.
                req.args.truncate(2);
                req.args.push(captain.to_string());
            }
        }
        // The socket's listener refuses these already.
        other => {
            return Err(format!(
                // l10n: a reply to `arakun agent`, read by the agent that ran it.
                "`arakun agent {other}` is not available to a sandboxed agent"
            ));
        }
    }
    Ok(req)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `early` is a worker from before the project was sandboxed: its agent
    /// still runs outside.
    const LINKS: [Link; 6] = [
        link("captain", None),
        link("w1", Some("captain")),
        link("w2", Some("w1")),
        link("early", Some("captain")),
        link("other", None),
        link("theirs", Some("other")),
    ];

    const fn link(id: &'static str, opened_by: Option<&'static str>) -> Link<'static> {
        Link { id, opened_by }
    }

    fn request(args: &[&str]) -> Request {
        Request {
            cwd: PathBuf::from("/proj/env-a/src"),
            cmd: "agent".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            side: false,
            action: None,
            sandboxed: true,
            held: Vec::new(),
        }
    }

    /// `agent new` as the command line sends it, with what a test changes.
    fn start(model: &str, dir: &str, after: &str, opener: &str) -> Request {
        request(&[
            "new", model, dir, "Fix it", "", "the task", "", "", "", after, opener,
        ])
    }

    /// The captain's project has two environments; `/elsewhere` is another
    /// project's, and `/proj/env-open` one whose sandbox was turned off.
    fn place(dir: &Path) -> Place {
        if dir.starts_with("/proj/env-open") {
            return Place::Open("/proj/env-open is not sandboxed".into());
        }
        match ["/proj/env-a", "/proj/env-b"]
            .iter()
            .find(|env| dir.starts_with(env))
        {
            Some(env) => Place::Inside(PathBuf::from(env)),
            None => Place::Outside,
        }
    }

    fn tickets(ticket: &str) -> Option<String> {
        match ticket {
            "q1" => Some("captain".into()),
            "q2" => Some("w1".into()),
            "q3" => Some("other".into()),
            _ => None,
        }
    }

    fn check(req: Request, captain: Option<&str>) -> Result<Request, String> {
        let facts = Facts {
            captain,
            links: &LINKS,
        };
        checked(req, &facts, tickets, place, |id| id != "early")
    }

    #[test]
    fn only_a_session_that_leads_a_swarm_is_heard() {
        // No token, a made-up one, or a session that leads nothing: the
        // window found no captain for the request.
        for req in [
            start("claude/", "", "", "captain"),
            request(&["status", "w1"]),
            request(&["log", "w1", "40"]),
            request(&["send", "w1", "go on"]),
            request(&["stop", "w1", "captain"]),
        ] {
            assert_eq!(check(req, None), Err(NOT_A_CAPTAIN.to_string()));
        }
    }

    #[test]
    fn a_worker_is_opened_by_the_caller_whatever_the_request_says() {
        // The opener it sent is another session's id.
        let req = check(start("claude/", "", "", "other"), Some("captain")).unwrap();
        assert_eq!(req.args[control::OPENER_ARG], "captain");
        // An older, shorter request gets the slot too.
        let short = request(&["new", "", "", "", "", "the task"]);
        let req = check(short, Some("captain")).unwrap();
        assert_eq!(req.args[control::OPENER_ARG], "captain");
        assert_eq!(req.args.len(), control::OPENER_ARG + 1);
    }

    #[test]
    fn a_worker_starts_in_the_captains_own_project_only() {
        // The folder the command ran in, when it names none: its environment.
        let req = check(start("claude/", "", "", ""), Some("captain")).unwrap();
        assert_eq!(req.args[2], "/proj/env-a");
        assert_eq!(req.cwd, PathBuf::from("/proj/env-a"));
        // Another environment of the project.
        let req = check(start("", "/proj/env-b/docs", "", ""), Some("captain")).unwrap();
        assert_eq!(req.args[2], "/proj/env-b");
        // Another project, by `--dir` or by the folder the request claims.
        let outside = check(start("", "/elsewhere", "", ""), Some("captain")).unwrap_err();
        assert!(outside.contains("/elsewhere is not in it"), "{outside}");
        let mut claims = start("", "", "", "");
        claims.cwd = PathBuf::from("/elsewhere/src");
        assert!(check(claims, Some("captain")).is_err());
        // Its own project with the sandbox turned off since.
        let open = check(start("", "/proj/env-open", "", ""), Some("captain"));
        assert_eq!(open, Err("/proj/env-open is not sandboxed".into()));
    }

    #[test]
    fn a_worker_never_runs_on_workers_ai() {
        let model = format!("{}llama", workers_ai::CLI_PREFIX);
        let refused = check(start(&model, "", "", ""), Some("captain")).unwrap_err();
        assert!(refused.starts_with("Workers AI can't run in the sandbox"));
    }

    #[test]
    fn the_other_commands_take_the_callers_own_workers_only() {
        for own in ["w1", "w2", "q1", "q2"] {
            for sub in ["status", "log", "send", "stop"] {
                let req = check(request(&[sub, own, "x"]), Some("captain"));
                assert!(req.is_ok(), "{sub} {own}");
            }
        }
        // Another swarm's session and ticket, itself, no session at all, and
        // the start of an id: one answer for all of them.
        for not_own in ["theirs", "other", "q3", "captain", "nobody", "w", ""] {
            for sub in ["status", "log", "send", "stop"] {
                let refused = check(request(&[sub, not_own, "x"]), Some("captain"));
                let why =
                    format!("{not_own} is not a worker of this session, or a start it asked for");
                assert_eq!(refused, Err(why), "{sub} {not_own}");
            }
        }
        // A worker that leads a swarm of its own reaches its workers, not
        // the ones beside or above it.
        assert!(check(request(&["log", "w2", "40"]), Some("w1")).is_ok());
        assert!(check(request(&["log", "captain", "40"]), Some("w1")).is_err());
        // `--after` hands a session's last message on: an own worker's only.
        assert!(check(start("", "", "w1", ""), Some("captain")).is_ok());
        assert!(check(start("", "", "theirs", ""), Some("captain")).is_err());
    }

    #[test]
    fn a_worker_outside_the_sandbox_is_out_of_reach() {
        // Its own, so it may know: but a prompt sent there would act outside,
        // and its log may hold what the sandbox hides.
        for sub in ["status", "log", "send", "stop"] {
            let refused = check(request(&[sub, "early", "x"]), Some("captain")).unwrap_err();
            assert!(
                refused.starts_with("early runs outside this project's sandbox"),
                "{sub}"
            );
        }
        assert!(check(start("", "", "early", ""), Some("captain")).is_err());
    }

    #[test]
    fn a_stop_says_the_caller_stopped_it() {
        let req = check(request(&["stop", "w1", "other"]), Some("captain")).unwrap();
        assert_eq!(req.args, ["stop", "w1", "captain"]);
        let req = check(request(&["stop", "w1"]), Some("captain")).unwrap();
        assert_eq!(req.args, ["stop", "w1", "captain"]);
    }

    #[test]
    fn nothing_else_gets_through() {
        for sub in ["approve", "deny", "ls", "pending", "run", ""] {
            assert!(
                check(request(&[sub, "w1", "r1"]), Some("captain")).is_err(),
                "{sub}"
            );
        }
    }
}
