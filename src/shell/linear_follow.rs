//! A reply or a stop from Linear for a session it started. The relay only
//! says that a reply exists: its text is read from Linear with the person's
//! own key, never taken from the relay, and only while the switch is on. The
//! text is data: it goes to the session as a message and never into a log.
//!
//! Like a new delivery, each one is recorded as handled in the same save as
//! its outcome, and accepted after that save.

use std::path::PathBuf;

use gpui::{AppContext as _, Context, Window};

use super::Shell;
use super::linear_run::{busy_line, computer};
use crate::linear::delegation::Delegation;
use crate::linear::ready;
use crate::linear::runs::{ReportKind, RunState};
use crate::linear::start::HIT_AN_ERROR;
use crate::linear::task::{self, Prepared, Target, Task};
use crate::linear::{Session, issues};
use crate::phone::linear::Delivery;

pub(super) use crate::linear::follow::*;

impl Shell {
    /// A reply from Linear: passed to the run's session as a new message,
    /// never as the answer to a permission. Its text is read from Linear.
    pub(super) fn linear_prompt(
        &mut self,
        d: Delivery,
        sign_in: Option<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = Delegation::load().enabled;
        let activity = match reply_source(&d, on, sign_in.is_some()) {
            Source::Off => {
                return self.linear_turn_away(&d, reply_off_line(&computer()), cx);
            }
            Source::NoSignIn => {
                self.linear_turn_away(&d, reply_no_sign_in_line(&computer()), cx);
                // The server must stop sending this workspace's replies here.
                return self.sync_linear(window, cx);
            }
            Source::Unreadable => None,
            Source::Read(activity) => Some(activity.to_string()),
        };
        // Without its text yet: is there a session to read it for?
        let decided = self.linear_follow_up(&d, None);
        if decided == FollowUp::NotStarted
            && let Some(activity) = &activity
            && self
                .linear_runs
                .keep_reply(&d.agent_session, &d.organization, activity)
        {
            // Saved with the report. Its text is read when the session starts.
            self.linear_runs.mark_seen(&d.id);
            let line = kept_line(&computer());
            self.linear_report(&d.agent_session, ReportKind::Thought, line, None, cx);
            return self.linear_accept(&d.id, cx);
        }
        let read = reads_text(decided, self.linear_has_run(&d));
        let (Some(activity), Some(sign_in), true) = (activity, sign_in, read) else {
            return self.linear_answer(&d.id, &d.agent_session, decided, None, None, window, cx);
        };
        let flight = d.agent_session.clone();
        self.linear_in_flight.insert(d.id.clone(), flight);
        let agent_session = d.agent_session.clone();
        cx.spawn_in(window, async move |this, cx| {
            // Any error, a panic too, means the text could not be read.
            let text = cx
                .background_spawn(crate::guard::task_or(
                    async move { issues::prompt_text(&sign_in, &activity, &agent_session).ok() },
                    |_| None,
                ))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.linear_prompt_read(d, text, window, cx)
            });
        })
        .detach();
    }

    /// The replies kept while the run waited for a slot: read from Linear
    /// now, in order, and sent to its session, which queues them behind the
    /// first prompt.
    pub(super) fn linear_send_kept(
        &mut self,
        agent_session: &str,
        organization: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = self.linear_runs.take_kept(agent_session);
        if kept.is_empty() {
            return;
        }
        self.linear_save();
        let sessions = crate::linear::sessions();
        let Some(sign_in) = crate::linear::session_for(&sessions, organization).cloned() else {
            let line = reply_no_sign_in_line(&computer());
            return self.linear_report(agent_session, ReportKind::Thought, line, None, cx);
        };
        let target = self.linear_task_target(agent_session);
        let agent_session = agent_session.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let of = agent_session.clone();
            // Any error, a panic too, means a text could not be read.
            let texts = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        kept.iter()
                            .map(|a| {
                                let text = issues::prompt_text(&sign_in, a, &of).ok();
                                // A task's pull request is read here, off the UI thread.
                                let prepared = kept_message(text.as_deref())
                                    .and_then(|m| task::prepare(m, target.as_ref()));
                                (text, prepared)
                            })
                            .collect::<Vec<_>>()
                    },
                    |_| vec![(None, None)],
                ))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                for (text, prepared) in texts {
                    let asked = kept_message(text.as_deref()).map(|m| task::task(m).0);
                    if let Some(t) = asked.filter(|t| t.direct()) {
                        this.linear_direct(&agent_session, t, cx);
                        continue;
                    }
                    let mut head = None;
                    let message = match prepared {
                        Some(Err(line)) => {
                            this.linear_report(&agent_session, ReportKind::Error, line, None, cx);
                            continue;
                        }
                        Some(Ok(p)) => {
                            head = p.head;
                            Some(p.prompt)
                        }
                        None => kept_message(text.as_deref()).map(str::to_string),
                    };
                    let sent = message.is_some_and(|m| {
                        this.linear_pass_on(&agent_session, m, false, window, cx)
                            .is_some()
                    });
                    if sent && head.is_some() {
                        this.linear_reviewing(&agent_session, head);
                    }
                    if !sent {
                        let line = kept_unread_line(&computer());
                        this.linear_report(&agent_session, ReportKind::Thought, line, None, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// A reply that is refused whatever its run: the issue hears why.
    fn linear_turn_away(&mut self, d: &Delivery, line: String, cx: &mut Context<Self>) {
        // Saved with the report.
        self.linear_runs.mark_seen(&d.id);
        self.linear_report(&d.agent_session, ReportKind::Error, line, None, cx);
        self.linear_accept(&d.id, cx);
    }

    fn linear_prompt_read(
        &mut self,
        d: Delivery,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.linear_in_flight.remove(&d.id);
        if self.linear_gate(cx).is_none() {
            // Signed out of Arakun meanwhile: not handled. It is kept, or the
            // relay sends it again, for when there is an account to accept
            // it with. The text is read again then.
            self.linear_keep_first(d.clone(), cx);
        } else if !Delegation::load().enabled {
            // Turned off while the text was read.
            self.linear_turn_away(&d, reply_off_line(&computer()), cx);
        } else if let Some(direct) = text
            .as_deref()
            .map(|t| task::task(message(t)).0)
            .filter(|t| t.direct())
            && self.linear_has_run(&d)
        {
            // Saved with the report.
            self.linear_runs.mark_seen(&d.id);
            self.linear_direct(&d.agent_session, direct, cx);
            self.linear_accept(&d.id, cx);
        } else {
            // The run may have changed during the read.
            let decided = self.linear_follow_up(&d, text.as_deref());
            if matches!(decided, FollowUp::Send | FollowUp::Interrupt)
                && let Some(t) = text.as_deref()
                && task::task(message(t)).0 != Task::Issue
            {
                // Its stops wait for the pull request to be read too.
                return self.linear_prepare_task(d, text, window, cx);
            }
            self.linear_answer(&d.id, &d.agent_session, decided, text, None, window, cx);
        }
        // A stop sent after this reply goes after it too.
        self.linear_release_stops(&d.agent_session, window, cx);
    }

    /// Where a run's task reads its pull request: in its environment, the
    /// pull request Linear was sent, or else the run's branch.
    fn linear_task_target(&mut self, agent_session: &str) -> Option<Target> {
        let run = self.linear_runs.by_agent_session(agent_session)?;
        let pr = match &run.linked {
            Some(url) if !url.is_empty() => url.clone(),
            _ if !run.branch.is_empty() => run.branch.clone(),
            _ => return None,
        };
        Some(Target {
            dir: run.environment.clone()?,
            pr,
            identifier: run.identifier.clone(),
        })
    }

    /// A reply that asks for a task: its pull request is read from GitHub,
    /// off the UI thread, before the task's prompt goes to the session.
    fn linear_prepare_task(
        &mut self,
        d: Delivery,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.linear_task_target(&d.agent_session);
        let flight = d.agent_session.clone();
        self.linear_in_flight.insert(d.id.clone(), flight);
        let said = message(text.as_deref().unwrap_or_default()).to_string();
        cx.spawn_in(window, async move |this, cx| {
            let prepared = cx
                .background_spawn(crate::guard::task_or(
                    async move { task::prepare(&said, target.as_ref()) },
                    |_| Some(Err(HIT_AN_ERROR.to_string())),
                ))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.linear_in_flight.remove(&d.id);
                if this.linear_gate(cx).is_none() {
                    // Signed out of Arakun meanwhile: kept, and read again later.
                    this.linear_keep_first(d.clone(), cx);
                } else if !Delegation::load().enabled {
                    this.linear_turn_away(&d, reply_off_line(&computer()), cx);
                } else {
                    let decided = this.linear_follow_up(&d, text.as_deref());
                    let (id, of) = (d.id.clone(), d.agent_session.clone());
                    this.linear_answer(&id, &of, decided, text, prepared, window, cx);
                }
                this.linear_release_stops(&d.agent_session, window, cx);
            });
        })
        .detach();
    }

    /// Whether `d` names a run of its workspace, whatever its session.
    fn linear_has_run(&mut self, d: &Delivery) -> bool {
        let run = self.linear_runs.by_agent_session(&d.agent_session);
        run_state(run.as_deref(), &d.organization).is_some()
    }

    /// `ready` for the run's pull request: its required checks are waited
    /// for off the UI thread, with no session and no slot, then it is marked
    /// ready for review. Linear hears now that it waits, and the outcome
    /// later. A wait cut short by quitting is not resumed: `ready` again
    /// starts over.
    pub(super) fn linear_ready(&mut self, agent_session: &str, cx: &mut Context<Self>) {
        let Some(target) = self.linear_task_target(agent_session) else {
            let line = ready::no_pr_line();
            return self.linear_report(agent_session, ReportKind::Error, line, None, cx);
        };
        let line = ready::waiting_line();
        self.linear_report(agent_session, ReportKind::Thought, line, None, cx);
        let agent_session = agent_session.to_string();
        let timer = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let marked = cx
                .background_spawn(crate::guard::task_or(
                    async move { ready::mark_ready(&target, ready::WAIT, |d| timer.timer(d)).await },
                    |_| Err(HIT_AN_ERROR.to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                let at_work = this
                    .linear_runs
                    .by_agent_session(&agent_session)
                    .is_some_and(|r| matches!(r.state, RunState::Running | RunState::Asked));
                let (kind, line) = ready::report(marked, at_work);
                this.linear_report(&agent_session, kind, line, None, cx);
            });
        })
        .detach();
    }

    fn linear_follow_up(&mut self, d: &Delivery, text: Option<&str>) -> FollowUp {
        let run = self.linear_runs.by_agent_session(&d.agent_session);
        let state = run_state(run.as_deref(), &d.organization);
        // The run's own issue, not the one the relay names.
        let issue = run.map(|r| r.issue.clone());
        let exists = self.linear_session_of(&d.agent_session).is_some();
        let busy = issue.is_some_and(|i| self.linear_runs.active_for_issue(&d.organization, &i));
        follow_up(state, exists, busy, text)
    }

    /// Runs the stops held for `agent_session`, once nothing else for it is
    /// in flight. Signed out of Arakun meanwhile, they are not recorded: they
    /// are kept, or the relay sends them again.
    pub(super) fn linear_release_stops(
        &mut self,
        agent_session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stops = release_stops(
            &mut self.linear_held_stops,
            &mut self.linear_in_flight,
            agent_session,
        );
        let open = self.linear_gate(cx).is_some();
        for d in stops {
            if open {
                self.linear_stop(&d, window, cx);
            } else {
                self.linear_keep(d, cx);
            }
        }
    }

    /// `prepared` is the task the reply asked for, read from GitHub.
    #[allow(clippy::too_many_arguments)]
    fn linear_answer(
        &mut self,
        id: &str,
        agent_session: &str,
        decided: FollowUp,
        text: Option<String>,
        prepared: Option<Result<Prepared, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Saved with the outcome, below.
        self.linear_runs.mark_seen(id);
        let report = match decided {
            FollowUp::NoRun => Some((ReportKind::Error, no_session_line(&computer()))),
            FollowUp::NotStarted => Some((ReportKind::Thought, not_started_line(&computer()))),
            FollowUp::Busy => Some((ReportKind::Thought, busy_line(&computer()))),
            FollowUp::Unreadable => Some((ReportKind::Thought, unread_line(&computer()))),
            FollowUp::NoDirections => Some((ReportKind::Thought, no_directions_line(&computer()))),
            FollowUp::Send | FollowUp::Interrupt
                if let Some(line) =
                    self.linear_remember_reply(agent_session, text.as_deref(), cx) =>
            {
                Some((ReportKind::Thought, line))
            }
            FollowUp::Send | FollowUp::Interrupt if let Some(Err(line)) = prepared => {
                Some((ReportKind::Error, line))
            }
            FollowUp::Send | FollowUp::Interrupt => {
                let interrupt = decided == FollowUp::Interrupt;
                let (text, asked, head) = match prepared {
                    Some(Ok(p)) => (p.prompt, Some(task::asked_line(p.task, p.number)), p.head),
                    _ => (
                        message(text.as_deref().unwrap_or_default()).to_string(),
                        None,
                        None,
                    ),
                };
                let passed = self.linear_pass_on(agent_session, text, interrupt, window, cx);
                if passed.is_some() && head.is_some() {
                    self.linear_reviewing(agent_session, head);
                }
                let (kind, line) = match passed {
                    Some((_, true)) if interrupt => {
                        (ReportKind::Thought, interrupted_line(&computer()))
                    }
                    Some((pending, busy)) => {
                        (ReportKind::Thought, passed_line(&computer(), pending, busy))
                    }
                    None => (ReportKind::Error, no_session_line(&computer())),
                };
                Some(match asked {
                    Some(asked) if kind == ReportKind::Thought => (kind, format!("{asked} {line}")),
                    _ => (kind, line),
                })
            }
        };
        match report {
            Some((kind, line)) => self.linear_report(agent_session, kind, line, None, cx),
            None => self.linear_save(),
        }
        self.linear_accept(id, cx);
    }

    /// The answer to the question a picked run asked: "Always" maps the team
    /// to the run's project on this computer. Gives the line for Linear, or
    /// None when the reply is not an answer and goes to the session. Any
    /// reply ends the question: it is asked once.
    fn linear_remember_reply(
        &mut self,
        agent_session: &str,
        text: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let run = self.linear_runs.by_agent_session(agent_session)?;
        let asked = run.remember.take()?;
        let (organization, project) = (run.organization.clone(), run.project.clone());
        let always = remember_answer(text, &asked.team_name)?;
        if !always {
            return Some(this_issue_only_line().to_string());
        }
        let name = self
            .projects
            .iter()
            .find(|p| p.path == project)
            .map_or_else(|| project.display().to_string(), |p| p.name.to_string());
        // The Linear tab saves it and tells the shell, which sends the routes.
        let saved = self.views.linear.update(cx, |v, cx| {
            v.remember_team(&organization, &asked.team, &asked.team_name, &project, cx)
        });
        Some(match saved {
            Ok(true) => remembered_line(&asked.team_name, &name, &computer()),
            Ok(false) => already_mapped_line(&asked.team_name, &computer()),
            Err(e) => e,
        })
    }

    /// Sends `text` to the run's session as the composer would: one that is
    /// busy queues it. No tab opens and focus stays where it is. Gives what
    /// the message waits behind, or None when there was no session to take it.
    fn linear_pass_on(
        &mut self,
        agent_session: &str,
        text: String,
        interrupt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Pending, bool)> {
        let (env, sid) = self.linear_session_of(agent_session)?;
        // Another process runs it: the app only shows it, and a message to
        // that view would be dropped.
        if crate::headless::shown(&sid) {
            return None;
        }
        // A session is retired after its turn when no tab shows it.
        self.ensure_live(&env, &sid, window, cx);
        let thread = self.phone_thread(&env, &sid)?;
        let waits = thread.update(cx, |t, cx| {
            // A question that waits is answered by this reply: it is skipped,
            // and the reply goes to the agent as the next message.
            for _ in 0..SKIPS {
                if !skips_question(pending_in(t)) {
                    break;
                }
                t.skip_question(cx);
            }
            // What the message waits behind, before it starts a turn itself.
            let waits = (pending_in(t), t.is_busy());
            // Already stopping, `interrupt_with` cancels nothing more: the
            // reply goes as soon as the turn stopped.
            let first =
                interrupt || jumps_paused_queue(t.is_busy(), t.is_cancelling(), t.queue_paused());
            if first {
                t.interrupt_with(text, cx);
            } else {
                t.send(text, cx);
            }
            // The cancelled turn still winds down: its end is not the run's.
            (waits, first && waits.1 && t.is_busy() && t.is_cancelling())
        });
        let (waits, winding_down) = waits;
        if let Some(s) = self.session_mut(&env, &sid) {
            s.updated = crate::model::unix_now();
        }
        // The person asked for more after it ended. An explicit reply is
        // not queued or refused, so a run that ended can pass the limit of
        // three here; new work then waits until the running sessions drop
        // below it.
        let mut revived = false;
        if let Some(run) = self.linear_runs.by_agent_session(agent_session) {
            run.stopped = stopped_after_reply(run.stopped, run.state, winding_down);
            if let Some(to) = after_reply(run.state) {
                run.state = to;
                run.asked = None;
                revived = true;
            }
        }
        if revived {
            self.linear_watch(cx);
        }
        cx.notify();
        Some(waits)
    }

    fn linear_mark_stopped(&mut self, agent_session: &str, stopped: bool) {
        if let Some(run) = self.linear_runs.by_agent_session(agent_session) {
            run.stopped = stopped;
        }
    }

    /// The environment and id of the run's session, while both are still in
    /// Arakun: the person may have deleted either.
    fn linear_session_of(&mut self, agent_session: &str) -> Option<(PathBuf, String)> {
        let run = self.linear_runs.by_agent_session(agent_session)?;
        let (env, sid) = (run.environment.clone()?, run.session.clone()?);
        self.find_env(&env)?.session_index(&sid)?;
        Some((env, sid))
    }

    /// A stop from Linear: the session's turn is cancelled and the run ends.
    pub(super) fn linear_stop(
        &mut self,
        d: &Delivery,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if hold_stop(&self.linear_in_flight, &d.agent_session) {
            // In flight too, so a frame sent again is ignored, not accepted.
            let flight = d.agent_session.clone();
            self.linear_in_flight.insert(d.id.clone(), flight);
            self.linear_held_stops.push(d.clone());
            return;
        }
        let run = self.linear_runs.by_agent_session(&d.agent_session);
        let decided = stop(run_state(run.as_deref(), &d.organization), d.reason);
        // Saved with the outcome, below.
        self.linear_runs.mark_seen(&d.id);
        if matches!(decided, Stop::Dequeue | Stop::Cancel)
            && let Some(run) = self.linear_runs.by_agent_session(&d.agent_session)
        {
            // Done before the cancel, so the turn's end is not taken for a
            // finish. A run still being made sees it and does not start.
            run.state = RunState::Done;
        }
        if decided == Stop::Cancel
            && let Some((env, sid)) = self.linear_session_of(&d.agent_session)
            && let Some(thread) = self.phone_thread(&env, &sid)
        {
            // While the cancel's turn winds down its events (back to work,
            // then the turn's end) must not move the run again.
            let busy = thread.read(cx).is_busy();
            self.linear_mark_stopped(&d.agent_session, busy);
            thread.update(cx, |t, cx| t.cancel(cx));
            // No turn end is coming: nothing to wait for.
            if busy && !thread.read(cx).is_cancelling() {
                self.linear_mark_stopped(&d.agent_session, false);
            }
        }
        match decided {
            Stop::Nothing => self.linear_save(),
            Stop::Report | Stop::Dequeue | Stop::Cancel => {
                let line = stopped_line(d.reason).to_string();
                self.linear_report(&d.agent_session, ReportKind::Response, line, None, cx);
            }
        }
        self.linear_accept(&d.id, cx);
        if decided == Stop::Cancel {
            self.linear_start_waiting(window, cx);
        }
    }
}
