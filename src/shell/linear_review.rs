//! What is left of a review asked for in Linear once its session wrote the
//! draft: `post` sends the draft to GitHub as a comment review and `discard`
//! drops it, with no session. The draft is the one the GitHub tab keeps, so
//! it shows there too. Only the person who delegated reaches this: Arakun's
//! server passes on no one else's replies. And after each turn of a review,
//! a check that the session left its branch where it was.
//!
//! Writing to GitHub on someone's behalf is never automatic: a draft goes
//! out only on their `post`, and never as an approval or a request for
//! changes.

use gpui::{AppContext as _, Context};

use super::Shell;
use super::linear_run::computer;
use crate::github::pr::{self as gh, ItemKind, ItemRef, LineComment};
use crate::linear::attribution;
use crate::linear::delegation::Delegation;
use crate::linear::pr::parse_url;
use crate::linear::review;
use crate::linear::runs::{ReportKind, RunState};
use crate::linear::task::Task;

impl Shell {
    /// A reply that asks for a task done with no session: `ready`, `post`
    /// or `discard`.
    pub(super) fn linear_direct(
        &mut self,
        agent_session: &str,
        task: Task,
        cx: &mut Context<Self>,
    ) {
        match task {
            Task::Post => self.linear_post(agent_session, cx),
            Task::Discard => self.linear_discard(agent_session, cx),
            _ => self.linear_ready(agent_session, cx),
        }
    }

    /// The pull request of the run, as GitHub names it, and whether its
    /// session is at work. Linear hears why when there is none.
    fn linear_review_item(
        &mut self,
        agent_session: &str,
        cx: &mut Context<Self>,
    ) -> Option<(ItemRef, bool)> {
        let run = self.linear_runs.by_agent_session(agent_session);
        let at_work = run
            .as_ref()
            .is_some_and(|r| matches!(r.state, RunState::Running | RunState::Asked));
        let item = run
            .and_then(|r| r.linked.clone())
            .and_then(|url| parse_url(&url))
            .map(|(repo, number)| ItemRef {
                repo,
                number,
                kind: ItemKind::Pull,
            });
        if item.is_none() {
            let line = review::no_pr_line();
            self.linear_report(agent_session, ReportKind::Thought, line, None, cx);
        }
        item.map(|i| (i, at_work))
    }

    /// Posts the draft as a comment review, off the UI thread, with its
    /// findings on their lines. Linear hears how it went.
    fn linear_post(&mut self, agent_session: &str, cx: &mut Context<Self>) {
        let Some((item, at_work)) = self.linear_review_item(agent_session, cx) else {
            return;
        };
        // A draft being written would go out half done, or come back.
        if at_work {
            let line = review::still_working_line();
            return self.linear_report(agent_session, ReportKind::Thought, line, None, cx);
        }
        let Some(draft) = gh::load_draft(&item) else {
            let line = review::no_draft_line(&computer(), item.number);
            return self.linear_report(agent_session, ReportKind::Thought, line, None, cx);
        };
        let (lines, found) = review::on_lines(&draft.body);
        let comments: Vec<LineComment> = lines
            .into_iter()
            .map(|f| LineComment {
                path: f.path,
                line: f.line,
                left: false,
                body: f.text,
            })
            .collect();
        // Linear Reviews shows the review as the agent's.
        let block = self.linear_block(agent_session, cx);
        let body = match block.as_deref() {
            Some(b) => attribution::with_block(&draft.body, b).unwrap_or(draft.body.clone()),
            None => draft.body.clone(),
        };
        let (of, number) = (agent_session.to_string(), item.number);
        cx.spawn(async move |this, cx| {
            let posted = cx
                .background_spawn(crate::guard::task(async move {
                    let posted = gh::post_as_comment(&item, &body, &draft.head_sha, &comments);
                    if posted.is_ok() {
                        // A draft written meanwhile stays.
                        let _ = gh::delete_draft_if(&draft);
                    }
                    posted
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                let (kind, line) = match posted {
                    Ok(inline) => (
                        ReportKind::Response,
                        review::posted_line(number, inline, found),
                    ),
                    Err(e) => (ReportKind::Error, review::post_failed_line(&e.text())),
                };
                this.linear_report(&of, kind, line, None, cx);
            });
        })
        .detach();
    }

    /// Drops the draft. Nothing goes to GitHub.
    fn linear_discard(&mut self, agent_session: &str, cx: &mut Context<Self>) {
        let Some((item, at_work)) = self.linear_review_item(agent_session, cx) else {
            return;
        };
        let number = item.number;
        let (kind, line) = if at_work {
            (ReportKind::Thought, review::still_working_line())
        } else if gh::load_draft(&item).is_none() {
            (
                ReportKind::Thought,
                review::no_draft_line(&computer(), number),
            )
        } else {
            match gh::delete_draft(&item) {
                Ok(()) => (ReportKind::Response, review::discarded_line(number)),
                Err(e) => (
                    ReportKind::Error,
                    review::discard_failed_line(&e.to_string()),
                ),
            }
        };
        self.linear_report(agent_session, kind, line, None, cx);
    }

    /// The "on behalf of" block for the run's session, unless the person
    /// turned it off.
    fn linear_block(&mut self, agent_session: &str, cx: &Context<Self>) -> Option<String> {
        if !Delegation::load().attribute {
            return None;
        }
        let id = self
            .linear_runs
            .by_agent_session(agent_session)?
            .session
            .clone()?;
        let session = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .find(|s| s.id.as_ref() == id)?;
        let model = session
            .live
            .as_ref()
            .and_then(|l| l.thread.read(cx).usage().model.clone());
        attribution::block(session.agent, model.as_deref())
    }

    /// A review went to the run's session: `head` is the commit its branch
    /// is on, which the session must leave it on.
    pub(super) fn linear_reviewing(&mut self, agent_session: &str, head: Option<String>) {
        if let Some(run) = self.linear_runs.by_agent_session(agent_session) {
            run.reviewed_head = head;
        }
        self.linear_save();
    }

    /// A turn ended: if it was a review's, its branch must still be on the
    /// commit it began on, read off the UI thread. Linear hears it once if
    /// it moved. `review_waits` says the review is still in the session's
    /// queue: the turn that ended was another, so the review begins from
    /// where that one left the branch.
    pub(super) fn linear_check_head(
        &mut self,
        session: &str,
        review_waits: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.linear_runs.by_session(session) else {
            return;
        };
        let (Some(head), Some(env)) = (run.reviewed_head.clone(), run.environment.clone()) else {
            return;
        };
        let (of, branch) = (run.agent_session.clone(), run.branch.clone());
        cx.spawn(async move |this, cx| {
            let b = branch.clone();
            let tip = cx
                .background_spawn(crate::guard::task_or(
                    async move { crate::git::branch_tip(&env, &b) },
                    |_| None,
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(run) = this.linear_runs.by_agent_session(&of) else {
                    return;
                };
                // A newer review was asked for meanwhile.
                if run.reviewed_head.as_deref() != Some(head.as_str()) {
                    return;
                }
                if review_waits {
                    // An unread branch leaves no baseline: one from before
                    // this turn would blame its changes on the review.
                    run.reviewed_head = tip;
                    this.linear_save();
                    return;
                }
                // The review is one turn: a reply after it may change the
                // branch.
                run.reviewed_head = None;
                this.linear_save();
                // Unchanged, or unread: a failed read is no proof it moved.
                if tip.is_none() || tip.as_deref() == Some(head.as_str()) {
                    return;
                }
                let line = review::moved_line(&branch);
                this.linear_report(&of, ReportKind::Error, line, None, cx);
            });
        })
        .detach();
    }
}
