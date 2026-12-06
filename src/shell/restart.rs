//! `arakun restart`: waits for the other sessions' turns to finish first, for up
//! to [`WAIT`], so a restart one session asks for does not cut off the work of
//! the others. `--now` skips the wait. The Restart buttons in the app do not
//! come here: a person who clicks one wants it now.

use std::time::{Duration, Instant};

use gpui::{App, Context, SharedString, Task};

use super::Shell;
use crate::agent::{Thread, ThreadStatus};
use crate::control::Reply;

/// The longest `arakun restart` waits for the other sessions' turns.
const WAIT: Duration = Duration::from_secs(10 * 60);
/// How often a waiting restart looks again.
const EVERY: Duration = Duration::from_secs(1);

/// What a session `arakun restart --now` cut off is told.
const NOW: &str =
    // l10n: a prompt to the agent.
    "It was asked to restart at once, without waiting for turns to finish.";

/// Why a restart cut off turns that were still running, for the sessions it
/// resumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cut {
    /// `arakun restart --now`.
    Now,
    /// The wait ran out.
    Limit,
}

impl Cut {
    /// What a resumed session is told about it.
    pub(super) fn line(self) -> String {
        let minutes = WAIT.as_secs() / 60;
        match self {
            Cut::Now => NOW.to_string(),
            Cut::Limit => format!(
                "It waited {minutes} minutes for running turns to finish, then restarted anyway." // l10n: a prompt to the agent.
            ),
        }
    }
}

/// A restart waiting for the other sessions.
pub(super) struct Pending {
    deadline: Instant,
    /// The sessions that asked, which do not wait for themselves. Found when
    /// each asks: the `arakun` process that asked is gone by the next look.
    callers: Vec<SharedString>,
    _poll: Task<()>,
}

/// What to do with a restart request.
#[derive(Debug, PartialEq)]
enum Step {
    /// Restart now; `Some` when that cuts off turns still running.
    Now(Option<Cut>),
    /// Wait for these sessions.
    Wait(Vec<String>),
}

/// `now` is `--now`; `working` the other sessions with a turn running;
/// `late` whether a wait already started has run out.
fn step(now: bool, working: Vec<String>, late: bool) -> Step {
    if working.is_empty() {
        Step::Now(None)
    } else if now {
        Step::Now(Some(Cut::Now))
    } else if late {
        Step::Now(Some(Cut::Limit))
    } else {
        Step::Wait(working)
    }
}

/// Whether a session is in a turn that a restart would cut off, and not
/// waiting on the person. Commands it left in the background don't count:
/// a dev server or a watcher runs for good. The resumed session hears of them.
fn working(t: &Thread) -> bool {
    match t.status() {
        ThreadStatus::NeedsInput => false,
        ThreadStatus::Working => true,
        _ => t.left_work_running(),
    }
}

/// The sessions that asked so far, with `asking` once.
fn join(earlier: &[SharedString], asking: Option<SharedString>) -> Vec<SharedString> {
    let mut callers = earlier.to_vec();
    callers.extend(asking.filter(|s| !earlier.contains(s)));
    callers
}

/// `arakun restart` sends `[now|wait, pid]`; an older one sends nothing.
fn parse(args: &[String]) -> (bool, Option<u32>) {
    let now = args.first().is_some_and(|a| a == "now");
    (now, args.get(1).and_then(|p| p.parse().ok()))
}

impl Shell {
    /// Answers `arakun restart`.
    pub(super) fn restart_command(&mut self, args: &[String], cx: &mut Context<Self>) -> Reply {
        // Already on its way out: why it restarts was decided, and stands.
        if self.restarting {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::ok("restarting arakun; turns running now go on after it is back");
        }
        let (now, pid) = parse(args);
        let asking = pid.and_then(|pid| self.session_running(pid, cx));
        // A later request joins the first one: its deadline stands, and the
        // session that asked does not wait for itself either.
        let earlier = self.pending_restart.as_ref().map(|p| p.callers.as_slice());
        let callers = join(earlier.unwrap_or_default(), asking);
        let late = self
            .pending_restart
            .as_ref()
            .is_some_and(|p| Instant::now() >= p.deadline);
        match step(now, self.working_sessions(&callers, cx), late) {
            Step::Now(cut) => {
                self.restart_now(cut, cx);
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                Reply::ok("restarting arakun; turns running now go on after it is back")
            }
            Step::Wait(names) => {
                match &mut self.pending_restart {
                    Some(p) => p.callers = callers,
                    None => {
                        self.pending_restart = Some(Pending {
                            deadline: Instant::now() + WAIT,
                            callers,
                            _poll: self.poll_restart(cx),
                        })
                    }
                }
                let left = self.pending_restart.as_ref().map_or(WAIT, |p| {
                    p.deadline.saturating_duration_since(Instant::now())
                });
                let minutes = left.as_secs().div_ceil(60).max(1);
                Reply::ok(format!(
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    "waiting for {} to finish its turn before restarting: {}; restarting when \
                     they are done, or in {minutes} min at the latest (arakun restart --now \
                     restarts at once)",
                    if names.len() == 1 {
                        "1 session".to_string()
                    } else {
                        format!("{} sessions", names.len())
                    },
                    names.join(", "),
                ))
            }
        }
    }

    /// Looks again every [`EVERY`] until the restart can go.
    fn poll_restart(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let Ok(done) = this.update(cx, |this, cx| {
                    let Some(p) = this.pending_restart.as_ref().filter(|_| !this.restarting) else {
                        return true;
                    };
                    let late = Instant::now() >= p.deadline;
                    match step(false, this.working_sessions(&p.callers, cx), late) {
                        Step::Now(cut) => {
                            this.restart_now(cut, cx);
                            true
                        }
                        Step::Wait(_) => false,
                    }
                }) else {
                    return;
                };
                if done {
                    return;
                }
            }
        })
    }

    /// Quits, saving for the next arakun, a moment later so a reply can go out.
    fn restart_now(&mut self, cut: Option<Cut>, cx: &mut Context<Self>) {
        self.restarting = true;
        self.restart_cut = cut;
        Self::quit_soon(cx);
    }

    /// The local session whose agent runs process `pid`.
    fn session_running(&self, pid: u32, cx: &App) -> Option<SharedString> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| e.remote.is_none())
            .flat_map(|e| &e.sessions)
            .find(|s| {
                s.live
                    .as_ref()
                    .is_some_and(|live| live.thread.read(cx).runs_process(pid))
            })
            .map(|s| s.id.clone())
    }

    /// The local sessions with a turn running, but `callers`, named as the
    /// sidebar shows them.
    fn working_sessions(&self, callers: &[SharedString], cx: &App) -> Vec<String> {
        let mut names = Vec::new();
        for p in &self.projects {
            for e in &p.environments {
                // A server keeps its own sessions' agents running.
                if e.remote.is_some() {
                    continue;
                }
                for s in &e.sessions {
                    let Some(live) = &s.live else { continue };
                    let t = live.thread.read(cx);
                    if !working(t) || callers.contains(&s.id) {
                        continue;
                    }
                    names.push(if e.name == p.name {
                        format!("{} ({})", s.title, p.name)
                    } else {
                        format!("{} ({} / {})", s.title, p.name, e.name)
                    });
                }
            }
        }
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn nothing_working_restarts_now() {
        assert_eq!(step(false, vec![], false), Step::Now(None));
        assert_eq!(step(true, vec![], false), Step::Now(None));
    }

    #[test]
    fn working_sessions_are_waited_for() {
        assert_eq!(
            step(false, names(&["a", "b"]), false),
            Step::Wait(names(&["a", "b"]))
        );
    }

    #[test]
    fn now_cuts_off_what_runs() {
        assert_eq!(
            step(true, names(&["a", "b", "c"]), false),
            Step::Now(Some(Cut::Now))
        );
    }

    #[test]
    fn a_wait_that_ran_out_restarts_anyway() {
        assert_eq!(
            step(false, names(&["a"]), true),
            Step::Now(Some(Cut::Limit))
        );
    }

    #[test]
    fn the_request_says_now_and_who_asked() {
        assert_eq!(parse(&names(&["now", "42"])), (true, Some(42)));
        assert_eq!(parse(&names(&["wait", "42"])), (false, Some(42)));
        // An older `arakun restart` sends no arguments.
        assert_eq!(parse(&[]), (false, None));
    }

    #[test]
    fn every_session_that_asks_is_left_out_of_the_wait() {
        let a = SharedString::from("a");
        let b = SharedString::from("b");
        assert_eq!(join(&[], Some(a.clone())), vec![a.clone()]);
        // A second asker joins the first; asking twice counts once.
        assert_eq!(
            join(std::slice::from_ref(&a), Some(b.clone())),
            vec![a.clone(), b]
        );
        assert_eq!(
            join(std::slice::from_ref(&a), Some(a.clone())),
            vec![a.clone()]
        );
        // A request from outside any session leaves the list as it was.
        assert_eq!(join(std::slice::from_ref(&a), None), vec![a]);
    }

    #[test]
    fn the_limit_is_said_in_minutes() {
        assert!(Cut::Limit.line().contains("10 minutes"));
    }
}
