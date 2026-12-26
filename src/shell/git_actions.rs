//! The git workflow of the Changes panel: commit, push, pull, pull requests, merging
//! a worktree into the main checkout, and per-file stage / unstage / discard.

use crate::ui::{Type, Typography as _};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use super::{ChangeSide, ContextMenu, MenuTarget, Modal, PanelTab, Shell, panel_empty};
use crate::agent::AgentKind;
use crate::git::{self, ChangeKind};
use crate::git_dialogs::{
    CommitDialog, ConfirmDialog, GitDialogEvent, PullRequestDialog, PullRequestEvent,
};
use crate::model::{GitOp, TabKind, pretty_path};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, icon};

/// `gh pr view` goes over the network; look again at most this often.
const PR_RECHECK: Duration = Duration::from_secs(60);

/// Background git reads of one environment that the window repeats on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum GitRead {
    Status,
    PullRequest,
}

/// The [`GitRead`]s running, so none of them overlaps itself. Polls ask for them every
/// few seconds; while one is slow, starting more would only take more of the few
/// background threads, which everything else (saves, diffs, file lists) waits on.
#[derive(Debug, Default)]
pub(super) struct GitReads {
    running: HashSet<(PathBuf, GitRead)>,
    /// Environments whose status was asked for while one was running. That one may
    /// have read the files before the change that asked, so status runs once more.
    status_again: HashSet<PathBuf>,
    /// Environments whose last status ran past its limit, and when it timed out. A
    /// status that always takes longer would otherwise be killed and start again at
    /// once, keeping a core busy for nothing.
    status_timed_out: HashMap<PathBuf, Instant>,
}

/// How long status rests after it ran past its limit.
pub(super) const STATUS_PAUSE: Duration = Duration::from_secs(5 * 60);

impl GitReads {
    /// Marks `read` of `path` as running; false when it already is.
    pub(super) fn start(&mut self, path: &Path, read: GitRead) -> bool {
        if read == GitRead::Status
            && self
                .status_timed_out
                .get(path)
                .is_some_and(|at| at.elapsed() < STATUS_PAUSE)
        {
            return false;
        }
        let started = self.running.insert((path.to_path_buf(), read));
        if !started && read == GitRead::Status {
            self.status_again.insert(path.to_path_buf());
        }
        started
    }

    /// Marks `read` of `path` as ended; true when status must run again.
    pub(super) fn end(&mut self, path: &Path, read: GitRead) -> bool {
        self.running.remove(&(path.to_path_buf(), read));
        read == GitRead::Status && self.status_again.remove(path)
    }

    /// Notes how the status of `path` that just ended went: one that timed out does not
    /// run again for [`STATUS_PAUSE`]. True when it worked after one that timed out.
    pub(super) fn status_ended(&mut self, path: &Path, timed_out: bool) -> bool {
        if timed_out {
            self.status_again.remove(path);
            self.status_timed_out
                .insert(path.to_path_buf(), Instant::now());
            false
        } else {
            self.status_timed_out.remove(path).is_some()
        }
    }
}

impl Shell {
    /// Looks up the pull request of the visible environment's branch while the
    /// Changes or Session tab is open.
    pub(super) fn maybe_lookup_pr(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.has_projects()
            || !matches!(self.panel.tab, PanelTab::Changes | PanelTab::Session)
            || self.env().path != path
        {
            return;
        }
        let env = self.env_mut();
        let branch = env
            .sync
            .branch
            .clone()
            .filter(|_| env.sync.github && env.sync.gh);
        let Some(branch) = branch else {
            if env.pr.take().is_some() {
                cx.notify();
            }
            return;
        };
        match &env.pr_checked {
            Some((b, at)) if b.as_ref() == branch && at.elapsed() < PR_RECHECK => return,
            Some((b, _)) if b.as_ref() != branch => env.pr = None,
            _ => {}
        }
        if !self.git_reads.start(path, GitRead::PullRequest) {
            return;
        }
        self.env_mut().pr_checked = Some((branch.clone().into(), Instant::now()));
        let path = path.to_path_buf();
        let at = self.git_at(&path);
        cx.spawn(async move |this, cx| {
            let pr = cx
                .background_spawn(crate::guard::task(async move { at.pr_view() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.git_reads.end(&path, GitRead::PullRequest);
                let Some(env) = this.find_env_mut(&path) else {
                    return;
                };
                // A server that could not be asked says nothing about the
                // pull request: the one known stays, and the next look asks.
                let Ok(pr) = pr else {
                    env.pr_checked = None;
                    return;
                };
                if env.sync.branch.as_deref() == Some(branch.as_str()) && env.pr != pr {
                    env.pr = pr;
                    this.branch_pr_read(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Runs a push, pull or PR job for one environment, one at a time, and keeps
    /// its error on the panel.
    fn run_git_op(
        &mut self,
        path: PathBuf,
        op: GitOp,
        job: impl FnOnce() -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.find_env_mut(&path) else {
            return;
        };
        if env.git_busy.is_some() {
            return;
        }
        env.git_busy = Some(op);
        env.git_error = None;
        env.git_problem = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move { job() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(env) = this.find_env_mut(&path) {
                    env.git_busy = None;
                    // The index is not on the server: no need to ask about the
                    // pull request again.
                    if op != GitOp::Stage {
                        env.pr_checked = None;
                    }
                    if let Err(e) = result {
                        env.git_problem = git::problem_of(&e).cloned();
                        env.git_error = Some(e.to_string().into());
                    }
                }
                this.refresh_status(&path, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs the fix of a push or pull that failed: a command in a terminal
    /// of the environment, or a page in the browser.
    fn run_git_fix(
        &mut self,
        fix: &crate::connection::SignIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::connection::SignIn;
        match fix {
            SignIn::Terminal { program, args } => {
                let words: Vec<String> = std::iter::once(program).chain(args).cloned().collect();
                let line = crate::agent::shell_line(&words);
                let path = self.env().path.clone();
                self.run_in_terminal(&path, &line, true, window, cx);
            }
            SignIn::Browser { url } => cx.open_url(url),
            SignIn::Form(_) | SignIn::Acp { .. } | SignIn::Account => {}
        }
    }

    fn git_push(&mut self, cx: &mut Context<Self>) {
        let env = self.env();
        let (Some(remote), Some(branch)) = (env.sync.remote.clone(), env.sync.branch.clone())
        else {
            return;
        };
        let path = env.path.clone();
        let at = self.git_at(&path);
        self.run_git_op(path, GitOp::Push, move || at.push(&remote, &branch), cx);
    }

    fn git_pull(&mut self, cx: &mut Context<Self>) {
        if self.env().sync.upstream.is_none() {
            return;
        }
        let path = self.env().path.clone();
        let at = self.git_at(&path);
        self.run_git_op(path, GitOp::Pull, move || at.pull(), cx);
    }

    /// Opens the branch's pull request, or the dialog that creates one. What
    /// the dialog starts with is read from the clone first.
    pub(super) fn git_pull_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env();
        if let Some(pr) = env.pr.as_ref() {
            let url = pr.url.clone();
            self.open_url(url, window, cx);
            return;
        }
        let s = env.sync.clone();
        let (Some(remote), Some(branch), true) = (s.remote, s.branch, s.gh) else {
            return;
        };
        if env.git_busy.is_some() || self.modal.is_some() {
            return;
        }
        let needs_push = !s.published || s.ahead > 0;
        let path = env.path.clone();
        let agent = crate::pr_writer::session_agent(
            env.sessions.iter().map(|s| (s.agent, s.updated)),
            env.agent,
        );
        // Busy while the clone is read, so a second click opens nothing.
        if let Some(env) = self.find_env_mut(&path) {
            env.git_busy = Some(GitOp::PullRequest);
        }
        cx.notify();
        let at = self.git_at(&path);
        cx.spawn_in(window, async move |this, cx| {
            let (r, b) = (remote.clone(), branch.clone());
            let plan = cx
                .background_spawn(crate::guard::task(async move {
                    // Finding an agent's CLI reads the disk too.
                    let writer = crate::pr_writer::writer(agent, crate::env_name::installed);
                    at.pr_plan(&r, &b).map(|plan| (plan, agent, writer))
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| match plan {
                Ok(plan) => {
                    this.show_pull_request(path, remote, branch, needs_push, plan, window, cx)
                }
                // A server that could not be asked: a dialog would start
                // from a plan it never read.
                Err(e) => {
                    if let Some(env) = this.find_env_mut(&path) {
                        env.git_busy = None;
                        env.git_problem = None;
                        env.git_error = Some(e.to_string().into());
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn show_pull_request(
        &mut self,
        path: PathBuf,
        remote: String,
        branch: String,
        needs_push: bool,
        (plan, session, writer): (git::PrPlan, AgentKind, Option<AgentKind>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(env) = self.find_env_mut(&path) {
            env.git_busy = None;
        }
        cx.notify();
        if self.modal.is_some() {
            return;
        }
        let at = self.git_at(&path);
        let dialog = cx.new(|cx| {
            PullRequestDialog::new(
                at, remote, branch, needs_push, plan, session, writer, window, cx,
            )
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &PullRequestEvent, window, cx| {
                // Either way the branch may have been pushed.
                if let Some(env) = this.find_env_mut(&path) {
                    env.pr_checked = None;
                    env.git_error = None;
                    env.git_problem = None;
                }
                this.refresh_status(&path, cx);
                this.close_modal(window, cx);
                let PullRequestEvent::Created(url) = ev else {
                    return;
                };
                // The new pull request shows in its sheet; one on a host
                // `gh` doesn't read opens its page.
                match crate::github::pr::ItemRef::from_url(url) {
                    Some(item) => this.float_github_item(&item, window, cx),
                    None if !url.is_empty() => cx.open_url(url),
                    None => {}
                }
            },
        );
        self.menu = None;
        self.modal = Some((Modal::PullRequest(dialog), sub));
        cx.notify();
    }

    /// Stages or unstages `files` of the visible environment, one after the
    /// other as a git job, so nothing else starts until it ends. One call per
    /// file keeps this working on servers that only know the one-file calls.
    pub(super) fn set_staged(&mut self, files: Vec<String>, stage: bool, cx: &mut Context<Self>) {
        let path = self.env().path.clone();
        let at = self.git_at(&path);
        let job = move || {
            files
                .iter()
                .try_for_each(|f| if stage { at.stage(f) } else { at.unstage(f) })
        };
        if self.env().git_busy.is_some() {
            return;
        }
        self.run_git_op(path, GitOp::Stage, job, cx);
    }

    fn open_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env();
        if env.changes.is_empty() {
            return;
        }
        let path = env.path.clone();
        let branch = env.branch.clone();
        let files = env.changes.len();
        let staged = env.changes.iter().filter(|c| c.staged).count();
        let agent = crate::pr_writer::session_agent(
            env.sessions.iter().map(|s| (s.agent, s.updated)),
            env.agent,
        );
        let at = self.git_at(&path);
        let dialog = cx.new(|cx| CommitDialog::new(at, branch, files, staged, agent, window, cx));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &GitDialogEvent, window, cx| {
                if let GitDialogEvent::Done = ev {
                    if let Some(env) = this.find_env_mut(&path) {
                        env.git_error = None;
                        env.git_problem = None;
                    }
                    this.refresh_status(&path, cx);
                }
                this.close_modal(window, cx);
            },
        );
        self.menu = None;
        self.modal = Some((Modal::Commit(dialog), sub));
        cx.notify();
    }

    pub(super) fn confirm_discard(
        &mut self,
        change: git::Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.env().path.clone();
        let body = match change.kind {
            ChangeKind::Untracked => t!("git-discard-untracked-body"),
            ChangeKind::Added => t!("git-discard-added-body"),
            _ => t!("git-discard-body"),
        };
        let at = self.git_at(&path);
        let file = change.path.clone();
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(
                t!("git-discard-title"),
                body,
                t!("git-discard"),
                true,
                move || at.discard(&change),
                window,
                cx,
            )
            .detail("file01", theme::mix(0.45), file)
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, _: &GitDialogEvent, window, cx| {
                this.refresh_status(&path, cx);
                this.close_modal(window, cx);
            },
        );
        self.menu = None;
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }

    /// Asks before throwing away every change to `changes`, the files of the
    /// Changes section, staged or not, as the one-file discard does.
    fn confirm_discard_all(
        &mut self,
        changes: Vec<git::Change>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changes.is_empty() || self.env().git_busy.is_some() {
            return;
        }
        let path = self.env().path.clone();
        let new = changes
            .iter()
            .filter(|c| matches!(c.kind, ChangeKind::Untracked | ChangeKind::Added))
            .count();
        let body = discard_all_body(changes.len(), new);
        let at = self.git_at(&path);
        let files = t!("git-files", count = changes.len());
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(
                t!("git-discard-all-title"),
                body,
                t!("git-discard-all"),
                true,
                move || changes.iter().try_for_each(|c| at.discard(c)),
                window,
                cx,
            )
            .detail("file01", theme::mix(0.45), files)
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, _: &GitDialogEvent, window, cx| {
                this.refresh_status(&path, cx);
                this.close_modal(window, cx);
            },
        );
        self.menu = None;
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }

    /// Merging a worktree's branch into the main checkout; the plan is read first so
    /// the dialog can say what happens, or why it can't.
    fn open_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pi = self.active_project;
        let env = self.env();
        // The main checkout is on the server: the server has no merge yet.
        if env.is_checkout || env.remote.is_some() {
            return;
        }
        let Some(branch) = env.sync.branch.clone() else {
            return;
        };
        let Some(main) = self
            .project()
            .environments
            .iter()
            .find(|e| e.is_checkout)
            .map(|e| e.path.clone())
        else {
            return;
        };
        let dirty_here = env.changes.len();
        cx.spawn_in(window, async move |this, cx| {
            let (m, b) = (main.clone(), branch.clone());
            let plan = cx
                .background_spawn(crate::guard::task(async move { git::merge_plan(&m, &b) }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.show_merge(pi, main, branch, plan, dirty_here, window, cx)
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn show_merge(
        &mut self,
        pi: usize,
        main: PathBuf,
        branch: String,
        plan: anyhow::Result<git::MergePlan>,
        dirty_here: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() {
            return;
        }
        let (blocked, base, commits) = match &plan {
            Ok(p) => (p.blocker(&branch), p.base.clone(), p.commits),
            Err(e) => (Some(e.to_string()), None, 0),
        };
        let base = base.unwrap_or_else(|| t!("git-merge-base-default").into());
        let warn: Hsla = theme::warn().into();
        let muted = theme::mix(0.45);
        let body = t!(
            "git-merge-body",
            branch = branch.as_str(),
            base = base.as_str()
        );
        let dialog = cx.new(|cx| {
            let (m, b) = (main.clone(), branch.clone());
            let mut d = ConfirmDialog::new(
                t!("git-merge-title", base = base.as_str()),
                body,
                t!("git-merge"),
                false,
                move || git::merge_into_main(&m, &b),
                window,
                cx,
            );
            if commits > 0 {
                d = d.detail(
                    "git-commit",
                    muted,
                    t!("git-merge-commits", count = commits),
                );
            }
            d = d.detail("folder01", muted, pretty_path(&main));
            if dirty_here > 0 {
                d = d.detail(
                    "file-diff",
                    warn,
                    t!("git-merge-uncommitted", count = dirty_here),
                );
            }
            d.blocked(blocked)
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &GitDialogEvent, window, cx| {
                if let GitDialogEvent::Done = ev {
                    this.refresh_project(pi, cx);
                }
                this.close_modal(window, cx);
            },
        );
        self.menu = None;
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }

    // -----------------------------------------------------------------------

    pub(super) fn render_changes(&self, cx: &mut Context<Self>) -> AnyElement {
        let env = self.env();
        let s = &env.sync;
        let busy = env.git_busy;
        let idle = busy.is_none();

        let mut chips = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(2.));
        if s.upstream.is_some() {
            let label = (s.behind > 0).then(|| format!("{}", s.behind));
            chips = chips.child(
                sync_chip(
                    "git-pull",
                    "circle-arrow-down01",
                    None,
                    label,
                    busy == Some(GitOp::Pull),
                    idle,
                )
                .on_click(cx.listener(|this, _, _, cx| this.git_pull(cx))),
            );
        }
        if s.remote.is_some() && s.branch.is_some() {
            let label = if !s.published {
                Some(t!("git-publish").to_string())
            } else {
                (s.ahead > 0).then(|| format!("{}", s.ahead))
            };
            let enabled = idle && (!s.published || s.ahead > 0);
            chips = chips.child(
                sync_chip(
                    "git-push",
                    "cloud-upload",
                    None,
                    label,
                    busy == Some(GitOp::Push),
                    enabled,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if enabled {
                        this.git_push(cx)
                    }
                })),
            );
        }
        if s.github && s.branch.is_some() {
            let pr = env.pr.as_ref();
            let (icon_name, tint) = match pr {
                Some(p) if p.state == "MERGED" => ("git-merge", Some(theme::pr_merged())),
                Some(p) if p.state == "CLOSED" => {
                    ("git-pull-request-closed", Some(theme::pr_closed()))
                }
                Some(p) if p.is_draft => ("git-pull-request-draft", Some(theme::pr_draft())),
                Some(_) => ("git-pull-request", Some(theme::pr_open())),
                None => ("git-pull-request", None),
            };
            let label = pr.map_or_else(|| t!("git-pr").to_string(), |p| format!("#{}", p.number));
            let enabled = pr.is_some() || (idle && s.gh);
            chips = chips.child(
                sync_chip(
                    "git-pr",
                    icon_name,
                    tint,
                    Some(label),
                    busy == Some(GitOp::PullRequest),
                    enabled,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if enabled {
                        this.git_pull_request(window, cx)
                    }
                })),
            );
        }

        let branch_row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(36.))
            .pl(crate::ui::sp(14.))
            .pr(crate::ui::sp(8.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(icon("git-branch", 13.).text_color(theme::text_subtle()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Mono)
                    .font_family(theme::FONT_MONO)
                    .text_color(theme::text_muted())
                    .child(env.branch.clone()),
            )
            .child(chips);

        let problem = env.git_problem.clone();
        let error = env.git_error.clone().map(|e| {
            use crate::connection::{SignIn, Status};
            let hint = problem.as_ref().and_then(|p| match &p.status {
                Status::NeedsSetup { what } => Some(what.clone()),
                _ => None,
            });
            // A form needs the Connections page; until then the hint says
            // what to do.
            let fix = problem.and_then(|p| p.fix).and_then(|fix| match fix {
                SignIn::Terminal { .. } => Some((t!("git-fix"), fix)),
                SignIn::Browser { .. } => Some((t!("git-fix-page"), fix)),
                SignIn::Form(_) | SignIn::Acp { .. } | SignIn::Account => None,
            });
            div()
                .flex()
                .flex_none()
                .items_start()
                .gap(crate::ui::sp(6.))
                .mx(px(8.))
                .mt(px(8.))
                .p(crate::ui::sp(8.))
                .rounded(crate::ui::rad(8.))
                .bg(gpui::rgba(0xef44441a))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(crate::ui::sp(6.))
                        .child(
                            div()
                                .id("git-error")
                                .min_w_0()
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .ty(Type::Caption)
                                .line_height(px(16.))
                                .font_family(theme::FONT_MONO)
                                .text_color(theme::error())
                                .child(e),
                        )
                        .when_some(hint, |d, hint| {
                            d.child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_muted())
                                    .child(hint),
                            )
                        })
                        .when_some(fix, |d, (label, fix)| {
                            d.child(div().flex().child(
                                // action: none, runs the fix of the error shown above it.
                                ui::button("git-fix", label, ButtonKind::Outline, true).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.run_git_fix(&fix, window, cx)
                                    }),
                                ),
                            ))
                        }),
                )
                .child(
                    div()
                        .id("git-error-close")
                        .flex_none()
                        .cursor_pointer()
                        .child(icon("cancel01", 12.).text_color(theme::error()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.env_mut().git_error = None;
                            this.env_mut().git_problem = None;
                            cx.notify();
                        })),
                )
        });

        let can_merge = !env.is_checkout && env.remote.is_none() && s.branch.is_some();
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .p(crate::ui::sp(8.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                ui::button(
                    "git-commit",
                    if env.changes.is_empty() {
                        t!("git-commit")
                    } else {
                        t!("git-commit-files", count = env.changes.len())
                    },
                    ButtonKind::Primary,
                    !env.changes.is_empty(),
                )
                .flex_1()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| this.open_commit(window, cx))),
            )
            .when(can_merge, |d| {
                d.child(
                    ui::button("git-merge", t!("git-merge"), ButtonKind::Ghost, true)
                        .border_1()
                        .border_color(theme::border())
                        .on_click(cx.listener(|this, _, window, cx| this.open_merge(window, cx))),
                )
            });

        let body: AnyElement = match &env.status_error {
            Some(e) if env.changes.is_empty() => div()
                .flex_1()
                .min_h_0()
                .child(panel_empty(&t!(
                    "git-changes-read-failed",
                    error = e.to_string()
                )))
                .into_any_element(),
            _ if env.changes.is_empty() => div()
                .flex_1()
                .min_h_0()
                .child(panel_empty(&t!("git-changes-empty")))
                .into_any_element(),
            Some(e) => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(panel_empty(&t!("git-changes-stale", error = e.to_string())))
                .child(self.render_change_list(cx))
                .into_any_element(),
            None => self.render_change_list(cx).into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(branch_row)
            .children(error)
            .children(self.render_commands(cx))
            .child(body)
            .children(self.render_conflicts(cx))
            .children(self.render_history(cx))
            .child(footer)
            .into_any_element()
    }

    fn render_change_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let env = self.env();
        let (added, removed) = env.diff_totals();
        let summary = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .pl(crate::ui::sp(14.))
            .pr(crate::ui::sp(8.))
            .pt(crate::ui::sp(6.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .child(
                div()
                    .flex_1()
                    .child(t!("git-files", count = env.changes.len())),
            )
            .child(
                div()
                    .text_color(theme::diff_add())
                    .child(format!("+{added}")),
            )
            .child(
                div()
                    .text_color(theme::diff_del())
                    .child(format!("-{removed}")),
            )
            .child({
                let tree = self.panel.changes_tree;
                ui::icon_button(
                    "changes-tree",
                    if tree {
                        "left-to-right-list-bullet"
                    } else {
                        "folder-tree"
                    },
                    13.,
                    if tree {
                        t!("git-show-list")
                    } else {
                        t!("git-show-tree")
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.panel.changes_tree = !this.panel.changes_tree;
                    this.save(cx);
                    cx.notify();
                }))
            });
        let current = self.current_change();
        let mut list = div()
            .id("changes")
            .track_focus(&self.panel.changes_focus)
            .on_key_down(cx.listener(Self::on_changes_key))
            .track_scroll(&self.panel.changes_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pb(crate::ui::sp(6.))
            .overflow_y_scroll()
            .child(summary);
        // Rows are children of the list itself, so the arrow keys can scroll to
        // one by its place in `list_items`.
        for item in self.change_items() {
            list = list.child(match item {
                ListItem::Header { side, rows, open } => {
                    self.render_change_section_header(side, &rows, open, cx)
                }
                ListItem::Folder {
                    side,
                    path,
                    name,
                    depth,
                    rows,
                    open,
                } => self.render_change_folder(side, path, &name, depth, &rows, open, cx),
                ListItem::Row { side, i, depth } => self.render_change_row(
                    i,
                    &env.changes[i],
                    side,
                    depth,
                    current == Some((side, i)),
                    cx,
                ),
            });
        }
        list
    }

    /// The lines of the visible environment's Changes list, as they show.
    fn change_items(&self) -> Vec<ListItem> {
        let p = &self.panel;
        list_items(
            &self.env().changes,
            &p.changes_folded,
            p.changes_tree.then_some(&p.changes_folded_dirs),
        )
    }

    /// The row of the Changes list whose diff is the active tab. A file in both
    /// sections marks the row it was opened from, else its first one.
    fn current_change(&self) -> Option<(ChangeSide, usize)> {
        let env = self.env();
        let open = match &self.strip.active()?.kind {
            TabKind::Diff { path, .. } if self.strip.active()?.is_in(&env.path) => path,
            _ => return None,
        };
        let matching: Vec<(ChangeSide, usize)> = self
            .change_items()
            .into_iter()
            .filter_map(|item| match item {
                ListItem::Row { side, i, .. } if env.changes[i].path == *open => Some((side, i)),
                _ => None,
            })
            .collect();
        let cursor = self
            .panel
            .changes_cursor
            .as_ref()
            .filter(|(_, path)| path == open)
            .map(|(side, _)| *side);
        matching
            .iter()
            .find(|(side, _)| Some(*side) == cursor)
            .or(matching.first())
            .copied()
    }

    /// Opens the diff of row `i` of `side` and remembers it as the row the
    /// arrow keys move from. A `preview` diff takes the place of the preview
    /// diff on screen, so stepping through files leaves one tab, not one per
    /// file; a click inside it, or a double click on its title, keeps it.
    fn open_change(
        &mut self,
        side: ChangeSide,
        i: usize,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env = self.env();
        let Some(c) = env.changes.get(i) else {
            return;
        };
        let path = c.path.clone();
        let kind = TabKind::Diff {
            path: path.clone(),
            untracked: c.kind == ChangeKind::Untracked,
        };
        let here = env.path.clone();
        let is_diff =
            |t: &crate::model::Tab| matches!(&t.kind, TabKind::Diff { path: p, .. } if *p == path);
        let had_tab = self.strip.find_in(&here, is_diff).is_some();
        let old_preview = self
            .strip
            .active()
            .filter(|t| t.preview && t.is_in(&here) && matches!(t.kind, TabKind::Diff { .. }))
            .map(|t| t.id);
        self.panel.changes_cursor = Some((side, path));
        self.open_doc_tab(kind, window, cx);
        let Some(new) = self.strip.active().map(|t| t.id) else {
            return;
        };
        if !preview {
            return;
        }
        if !had_tab && let Some(tab) = self.strip.tabs.iter_mut().find(|t| t.id == new) {
            tab.preview = true;
        }
        if let Some(old) = old_preview.filter(|&old| old != new) {
            self.strip.remove_where(|t| t.id == old);
        }
    }

    /// Up and Down open the diff of the file above or below the current one,
    /// Home and End the first and last; Enter keeps the current one open.
    fn on_changes_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        if k.modifiers.modified() || !self.panel.changes_focus.is_focused(window) {
            return;
        }
        let items = self.change_items();
        let rows: Vec<(usize, ChangeSide, usize)> = items
            .iter()
            .enumerate()
            .filter_map(|(at, item)| match item {
                ListItem::Row { side, i, .. } => Some((at, *side, *i)),
                _ => None,
            })
            .collect();
        let current = self
            .current_change()
            .and_then(|c| rows.iter().position(|&(_, s, i)| (s, i) == c));
        let Some(to) = step(rows.len(), current, &k.key) else {
            return;
        };
        cx.stop_propagation();
        let (at, side, i) = rows[to];
        // The summary line comes before the items.
        self.panel.changes_scroll.scroll_to_item(at + 1);
        self.open_change(side, i, true, window, cx);
        if k.key == "enter" {
            self.pin_preview(cx);
        }
    }

    /// A section's title, which folds it, and what it can do to all its files.
    fn render_change_section_header(
        &self,
        side: ChangeSide,
        rows: &[usize],
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let idle = self.env().git_busy.is_none();
        let n = rows.len();
        let files: Vec<String> = rows
            .iter()
            .map(|&i| self.env().changes[i].path.clone())
            .collect();
        let title = match side {
            ChangeSide::Staged => t!("git-section-staged"),
            ChangeSide::Unstaged => t!("git-section-changes"),
        };
        let (fold_id, actions_id) = match side {
            ChangeSide::Staged => ("changes-fold-staged", "changes-actions-staged"),
            ChangeSide::Unstaged => ("changes-fold-unstaged", "changes-actions-unstaged"),
        };
        let fold = div()
            .id(fold_id)
            .map(|d| ui::labelled(d, gpui::Role::Button, format!("{title}, {n}")))
            .aria_expanded(open)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h_full()
            .cursor_pointer()
            .child(
                icon(
                    if open {
                        "arrow-down01"
                    } else {
                        "arrow-right01"
                    },
                    12.,
                )
                .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child(title),
            )
            .child(
                div()
                    .px(crate::ui::sp(6.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .bg(theme::fill_selected())
                    .child(n.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let folded = &mut this.panel.changes_folded;
                if !folded.remove(&side) {
                    folded.insert(side);
                }
                cx.notify();
            }));
        let mut actions = div()
            .id(actions_id)
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(2.))
            .when(!idle, |d| d.opacity(0.4));
        match side {
            ChangeSide::Staged => {
                actions =
                    actions.child(
                        ui::icon_button(
                            "changes-unstage-all",
                            "minus-sign",
                            13.,
                            t!("git-unstage-all"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_staged(files.clone(), false, cx)
                        })),
                    );
            }
            ChangeSide::Unstaged => {
                let changes: Vec<git::Change> = rows
                    .iter()
                    .map(|&i| self.env().changes[i].clone())
                    .collect();
                actions = actions
                    .child(
                        ui::icon_button(
                            "changes-discard-all",
                            "undo",
                            13.,
                            t!("git-discard-all-menu"),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.confirm_discard_all(changes.clone(), window, cx)
                            },
                        )),
                    )
                    .child(
                        ui::icon_button("changes-stage-all", "add01", 13., t!("git-stage-all"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_staged(files.clone(), true, cx)
                            })),
                    );
            }
        }
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(30.))
            .mt(crate::ui::sp(4.))
            .pl(crate::ui::sp(14.))
            .pr(crate::ui::sp(8.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .child(fold)
            .child(actions)
            .into_any_element()
    }

    /// A folder of the tree: folds on click, and has the section's actions
    /// for every file under it on hover.
    #[allow(clippy::too_many_arguments)]
    fn render_change_folder(
        &self,
        side: ChangeSide,
        path: String,
        name: &str,
        depth: usize,
        rows: &[usize],
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let env = self.env();
        let idle = env.git_busy.is_none();
        let files: Vec<String> = rows.iter().map(|&i| env.changes[i].path.clone()).collect();
        let changes: Vec<git::Change> = rows.iter().map(|&i| env.changes[i].clone()).collect();
        let n = rows.len();
        let id = SharedString::from(format!("change-dir-{side:?}-{path}"));
        let group = SharedString::from(format!("{id}-group"));
        let action = |what: &'static str, icon_name: &'static str, label: String| {
            div()
                .id(SharedString::from(format!("{id}-{what}")))
                .map(|d| ui::labelled(d, gpui::Role::Button, label))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(crate::ui::rad(4.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_selected()))
                .child(icon(icon_name, 13.).text_color(theme::text_subtle()))
        };
        let mut actions = div()
            .absolute()
            .top_0()
            .right_0()
            .flex()
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .items_center()
            .gap(crate::ui::sp(2.))
            .when(!idle, |d| d.opacity(0.4));
        match side {
            ChangeSide::Staged => {
                actions = actions.child(
                    action(
                        "unstage",
                        "minus-sign",
                        t!("git-unstage-folder", name = name).into(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_staged(files.clone(), false, cx);
                    })),
                );
            }
            ChangeSide::Unstaged => {
                actions = actions
                    .child(
                        action(
                            "discard",
                            "undo",
                            t!("git-discard-folder", name = name).into(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.confirm_discard_all(changes.clone(), window, cx);
                            },
                        )),
                    )
                    .child(
                        action("stage", "add01", t!("git-stage-folder", name = name).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_staged(files.clone(), true, cx);
                            })),
                    );
            }
        }
        div()
            .id(id)
            .map(|d| {
                ui::labelled(
                    d,
                    gpui::Role::Button,
                    format!("{path}, {}", t!("git-files", count = n)),
                )
            })
            .aria_expanded(open)
            .group(group.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(26.))
            .mx(crate::ui::sp(6.))
            .pl(crate::ui::sp(indent(depth)))
            .pr(crate::ui::sp(8.))
            .rounded(crate::ui::rad(4.))
            .ty(Type::Body)
            .text_color(theme::text_muted())
            .cursor_pointer()
            .hover(|s| s.bg(theme::fill_hover()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .ml(px(-2.))
                    .child(
                        icon(
                            if open {
                                "arrow-down01"
                            } else {
                                "arrow-right01"
                            },
                            12.,
                        )
                        .text_color(theme::text_subtle()),
                    ),
            )
            .child(
                icon("folder01", 14.)
                    .flex_none()
                    .text_color(theme::text_subtle()),
            )
            .child(div().flex_1().min_w_0().truncate().child(name.to_string()))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .items_center()
                    .h(px(20.))
                    .min_w(px(44.))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .group_hover(group, |s| s.invisible())
                            .child(n.to_string()),
                    )
                    .child(actions),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let key = (side, path.clone());
                let folded = &mut this.panel.changes_folded_dirs;
                if !folded.remove(&key) {
                    folded.insert(key);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// One file of a section: opens its diff, with the section's actions on hover.
    fn render_change_row(
        &self,
        i: usize,
        c: &git::Change,
        side: ChangeSide,
        depth: Option<usize>,
        current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (dir, file) = c.path.rsplit_once('/').unwrap_or(("", &c.path));
        // In the tree its folder is the row above; the flat list names it.
        let dir = if depth.is_some() { "" } else { dir };
        let (letter, color, kind): (&str, Hsla, SharedString) = match c.kind {
            ChangeKind::Modified => ("M", theme::warn().into(), t!("git-change-modified")),
            ChangeKind::Added => ("A", theme::diff_add().into(), t!("git-change-added")),
            ChangeKind::Untracked => ("U", theme::diff_add().into(), t!("git-change-untracked")),
            ChangeKind::Deleted => ("D", theme::diff_del().into(), t!("git-change-deleted")),
            ChangeKind::Renamed => ("R", theme::accent(), t!("git-change-renamed")),
        };
        let (file_icon, file_color) = super::documents::file_icon(file);
        let ids = RowIds::of(side);
        let group: SharedString = format!("{}-{i}", ids.row).into();
        let action = |id: (&'static str, usize), name: &'static str, label: String| {
            div()
                .id(id)
                .map(|d| ui::labelled(d, gpui::Role::Button, label))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(crate::ui::rad(4.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_selected()))
                .child(icon(name, 13.).text_color(theme::text_subtle()))
        };
        let mut actions = div()
            .absolute()
            .top_0()
            .right_0()
            .flex()
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .items_center()
            .gap(crate::ui::sp(2.));
        match side {
            ChangeSide::Staged => {
                let f = c.path.clone();
                actions = actions.child(
                    action(
                        (ids.stage, i),
                        "minus-sign",
                        t!("git-unstage-file", file = file).into(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_staged(vec![f.clone()], false, cx);
                    })),
                );
            }
            ChangeSide::Unstaged => {
                let (f, discard) = (c.path.clone(), c.clone());
                actions = actions
                    .child(
                        action(
                            ("change-discard", i),
                            "undo",
                            t!("git-discard-file", file = file).into(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.confirm_discard(discard.clone(), window, cx);
                            },
                        )),
                    )
                    .child(
                        action(
                            (ids.stage, i),
                            "add01",
                            t!("git-stage-file", file = file).into(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_staged(vec![f.clone()], true, cx);
                        })),
                    );
            }
        }
        div()
            .id((ids.row, i))
            .map(|d| ui::labelled(d, gpui::Role::Button, format!("{}, {kind}", c.path)))
            .aria_selected(current)
            .group(group.clone())
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(26.))
            .flex_none()
            .mx(crate::ui::sp(6.))
            // In the tree a file's icon lines up with its sibling folders' icons,
            // past the chevron they have.
            .pl(crate::ui::sp(match depth {
                Some(d) => indent(d) + CHEVRON,
                None => indent(0),
            }))
            .pr(crate::ui::sp(8.))
            .rounded(crate::ui::rad(4.))
            .ty(Type::Body)
            .cursor_pointer()
            .when(current, |d| d.bg(theme::fill_selected()))
            .hover(|s| s.bg(theme::fill_hover()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .ml(px(-2.))
                    .child(icon(file_icon, 14.).text_color(file_color)),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(150.))
                    .truncate()
                    .when(c.kind == ChangeKind::Deleted, |d| d.line_through())
                    .child(file.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(dir.to_string()),
            )
            .child(
                // Hover swaps counts for actions by visibility only: changing
                // `display` on hover shifts layout between prepaint and paint.
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .items_center()
                    .h(px(20.))
                    .min_w(px(44.))
                    .child(
                        div()
                            .flex()
                            .gap(crate::ui::sp(4.))
                            .ty(Type::Caption)
                            .font_weight(FontWeight::SEMIBOLD)
                            .group_hover(group, |s| s.invisible())
                            .when(c.added > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(theme::diff_add())
                                        .child(format!("+{}", c.added)),
                                )
                            })
                            .when(c.removed > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(theme::diff_del())
                                        .child(format!("-{}", c.removed)),
                                )
                            }),
                    )
                    .child(actions),
            )
            .child(
                div()
                    .w(px(12.))
                    .ty(Type::Caption)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(letter),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.menu = Some(ContextMenu {
                        target: MenuTarget::Change(i, side),
                        at: ev.position,
                    });
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.panel.changes_focus, cx);
                this.open_change(side, i, false, window, cx);
            }))
            .into_any_element()
    }
}

/// The width of a folder's chevron and the gap after it.
const CHEVRON: f32 = 24.;

/// The left padding of a tree row `depth` deep, before `ui::sp`: one step
/// per level.
fn indent(depth: usize) -> f32 {
    8. + 14. * depth as f32
}

/// The element ids of a row and its stage button, apart for each section,
/// since a file can show in both.
struct RowIds {
    row: &'static str,
    stage: &'static str,
}

impl RowIds {
    fn of(side: ChangeSide) -> Self {
        match side {
            ChangeSide::Staged => Self {
                row: "change-staged",
                stage: "change-unstage",
            },
            ChangeSide::Unstaged => Self {
                row: "change",
                stage: "change-stage",
            },
        }
    }
}

/// One line of the Changes list under its summary, top to bottom.
#[derive(Debug, PartialEq)]
enum ListItem {
    /// A section's title, with the indexes of its files.
    Header {
        side: ChangeSide,
        rows: Vec<usize>,
        open: bool,
    },
    /// A folder of the tree, `depth` deep: `path` from the repository's top,
    /// `name` the part it shows (folders with one folder in them and no files
    /// join theirs, `src/net`), and the indexes of every file under it.
    Folder {
        side: ChangeSide,
        path: String,
        name: String,
        depth: usize,
        rows: Vec<usize>,
        open: bool,
    },
    /// File `i` of the changes, in `side`'s section: `depth` deep in the tree,
    /// or `None` in the flat list, which shows its folder beside it.
    Row {
        side: ChangeSide,
        i: usize,
        depth: Option<usize>,
    },
}

/// The lines of the Changes list: each section with files, its title, then
/// its files unless it is folded. `tree` holds the folded folders when the
/// files show as a tree of folders, and is `None` for a flat list.
fn list_items(
    changes: &[git::Change],
    folded: &HashSet<ChangeSide>,
    tree: Option<&HashSet<(ChangeSide, String)>>,
) -> Vec<ListItem> {
    let mut items = Vec::new();
    for side in [ChangeSide::Staged, ChangeSide::Unstaged] {
        let rows = section(changes, side);
        // An empty section has nothing to show or act on.
        if rows.is_empty() {
            continue;
        }
        let open = !folded.contains(&side);
        let mut files = Vec::new();
        if open {
            match tree {
                Some(folded_dirs) => {
                    let mut root = Dir::default();
                    for &i in &rows {
                        root.add(&changes[i].path, i);
                    }
                    root.emit(side, "", 0, folded_dirs, &mut files);
                }
                None => files.extend(rows.iter().map(|&i| ListItem::Row {
                    side,
                    i,
                    depth: None,
                })),
            }
        }
        items.push(ListItem::Header { side, rows, open });
        items.extend(files);
    }
    items
}

/// A folder of the Changes tree while it is built: its folders by name, and
/// the indexes of the files right in it.
#[derive(Default)]
struct Dir {
    dirs: std::collections::BTreeMap<String, Dir>,
    files: Vec<usize>,
}

impl Dir {
    fn add(&mut self, path: &str, i: usize) {
        match path.split_once('/') {
            Some((dir, rest)) => self.dirs.entry(dir.to_string()).or_default().add(rest, i),
            None => self.files.push(i),
        }
    }

    /// Every file under this folder.
    fn all(&self, out: &mut Vec<usize>) {
        for d in self.dirs.values() {
            d.all(out);
        }
        out.extend(&self.files);
    }

    /// Writes this folder's folders, then its files, `depth` deep.
    fn emit(
        &self,
        side: ChangeSide,
        prefix: &str,
        depth: usize,
        folded: &HashSet<(ChangeSide, String)>,
        out: &mut Vec<ListItem>,
    ) {
        for (name, mut dir) in &self.dirs {
            let mut name = name.clone();
            while dir.files.is_empty()
                && dir.dirs.len() == 1
                && let Some((inner, d)) = dir.dirs.iter().next()
            {
                name = format!("{name}/{inner}");
                dir = d;
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let mut rows = Vec::new();
            dir.all(&mut rows);
            rows.sort_unstable();
            let open = !folded.contains(&(side, path.clone()));
            out.push(ListItem::Folder {
                side,
                path: path.clone(),
                name,
                depth,
                rows,
                open,
            });
            if open {
                dir.emit(side, &path, depth + 1, folded, out);
            }
        }
        out.extend(self.files.iter().map(|&i| ListItem::Row {
            side,
            i,
            depth: Some(depth),
        }));
    }
}

/// Where `key` moves in a list of `len` rows from row `at`, if it moves.
/// With no row yet, Down starts at the top and Up at the bottom.
pub(super) fn step(len: usize, at: Option<usize>, key: &str) -> Option<usize> {
    let last = len.checked_sub(1)?;
    match (key, at) {
        ("down", Some(r)) => Some((r + 1).min(last)),
        ("up", Some(r)) => Some(r.saturating_sub(1)),
        ("down" | "home", _) => Some(0),
        ("up" | "end", _) => Some(last),
        ("enter", r) => r,
        _ => None,
    }
}

/// The indexes of the `changes` that show in `side`'s section.
fn section(changes: &[git::Change], side: ChangeSide) -> Vec<usize> {
    changes
        .iter()
        .enumerate()
        .filter(|(_, c)| match side {
            ChangeSide::Staged => c.staged,
            ChangeSide::Unstaged => c.unstaged,
        })
        .map(|(i, _)| i)
        .collect()
}

/// What "Discard all" says it does to `files` files, `new` of them never committed.
fn discard_all_body(files: usize, new: usize) -> String {
    match new {
        0 => t!("git-discard-all-body", files = files),
        n if n == files => t!("git-discard-all-body-new", files = files),
        n => t!("git-discard-all-body-some-new", count = n),
    }
    .into()
}

/// Pull / push / PR control of the branch row: an icon with an optional count or label.
fn sync_chip(
    id: &'static str,
    icon_name: &'static str,
    tint: Option<gpui::Rgba>,
    label: Option<String>,
    busy: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(4.))
        .h(px(ui::ICON_BUTTON))
        .px(crate::ui::sp(6.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .ty(Type::Label)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_muted())
        .when(enabled && !busy, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::fill_selected()))
        })
        .when(!enabled && !busy, |d| d.opacity(0.4))
        .child(if busy {
            ui::spinner(13., theme::mix(0.65)).into_any_element()
        } else {
            icon(icon_name, 13.)
                .text_color(tint.map_or(theme::text_subtle(), Hsla::from))
                .into_any_element()
        })
        .when_some(label, |d, l| d.child(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, kind: ChangeKind, staged: bool, unstaged: bool) -> git::Change {
        git::Change {
            path: path.into(),
            kind,
            added: 1,
            removed: 0,
            staged,
            unstaged,
        }
    }

    #[test]
    fn a_file_shows_in_each_section_it_has_changes_in() {
        let changes = [
            change("staged.rs", ChangeKind::Modified, true, false),
            change("both.rs", ChangeKind::Modified, true, true),
            change("worktree.rs", ChangeKind::Modified, false, true),
            change("new.rs", ChangeKind::Untracked, false, true),
        ];
        assert_eq!(section(&changes, ChangeSide::Staged), [0, 1]);
        assert_eq!(section(&changes, ChangeSide::Unstaged), [1, 2, 3]);
    }

    #[test]
    fn a_folded_section_keeps_its_title_and_hides_its_files() {
        let changes = [
            change("a.rs", ChangeKind::Modified, true, true),
            change("b.rs", ChangeKind::Modified, false, true),
        ];
        let open = list_items(&changes, &HashSet::new(), None);
        assert_eq!(
            open,
            [
                ListItem::Header {
                    side: ChangeSide::Staged,
                    rows: vec![0],
                    open: true
                },
                ListItem::Row {
                    side: ChangeSide::Staged,
                    i: 0,
                    depth: None
                },
                ListItem::Header {
                    side: ChangeSide::Unstaged,
                    rows: vec![0, 1],
                    open: true
                },
                ListItem::Row {
                    side: ChangeSide::Unstaged,
                    i: 0,
                    depth: None
                },
                ListItem::Row {
                    side: ChangeSide::Unstaged,
                    i: 1,
                    depth: None
                },
            ]
        );
        let folded = list_items(&changes, &HashSet::from([ChangeSide::Staged]), None);
        assert_eq!(folded.len(), 4);
        assert_eq!(
            folded[0],
            ListItem::Header {
                side: ChangeSide::Staged,
                rows: vec![0],
                open: false
            }
        );
        assert!(list_items(&[], &HashSet::new(), None).is_empty());
    }

    /// The tree's lines of the Changes section, as `(depth, text)`: a folder
    /// as `name/` with its file count, a file by its path.
    fn tree(changes: &[git::Change], folded: &[&str]) -> Vec<(usize, String)> {
        let folded: HashSet<(ChangeSide, String)> = folded
            .iter()
            .map(|p| (ChangeSide::Unstaged, p.to_string()))
            .collect();
        list_items(changes, &HashSet::new(), Some(&folded))
            .into_iter()
            .filter_map(|item| match item {
                ListItem::Folder {
                    name, depth, rows, ..
                } => Some((depth, format!("{name}/ {}", rows.len()))),
                ListItem::Row { i, depth, .. } => Some((depth.unwrap(), changes[i].path.clone())),
                ListItem::Header { .. } => None,
            })
            .collect()
    }

    #[test]
    fn the_tree_joins_lone_folders_and_lists_folders_before_files() {
        let changes = [
            change("README.md", ChangeKind::Modified, false, true),
            change("src/net/client.rs", ChangeKind::Modified, false, true),
            change("src/net/retry.rs", ChangeKind::Modified, false, true),
            change("src/main.rs", ChangeKind::Modified, false, true),
            change("docs/guide/intro.md", ChangeKind::Deleted, false, true),
        ];
        let lines = tree(&changes, &[]);
        let want: Vec<(usize, String)> = [
            (0, "docs/guide/ 1"),
            (1, "docs/guide/intro.md"),
            (0, "src/ 3"),
            (1, "net/ 2"),
            (2, "src/net/client.rs"),
            (2, "src/net/retry.rs"),
            (1, "src/main.rs"),
            (0, "README.md"),
        ]
        .into_iter()
        .map(|(d, t)| (d, t.to_string()))
        .collect();
        assert_eq!(lines, want);
    }

    #[test]
    fn a_folded_folder_hides_what_is_under_it() {
        let changes = [
            change("src/net/client.rs", ChangeKind::Modified, false, true),
            change("src/main.rs", ChangeKind::Modified, false, true),
        ];
        let lines = tree(&changes, &["src/net"]);
        let want: Vec<(usize, String)> = [(0, "src/ 2"), (1, "net/ 1"), (1, "src/main.rs")]
            .into_iter()
            .map(|(d, t)| (d, t.to_string()))
            .collect();
        assert_eq!(lines, want);
        assert_eq!(tree(&changes, &["src"]), [(0, "src/ 2".to_string())]);
    }

    #[test]
    fn arrow_keys_stop_at_the_ends_and_start_from_either_end() {
        assert_eq!(step(3, Some(0), "down"), Some(1));
        assert_eq!(step(3, Some(2), "down"), Some(2));
        assert_eq!(step(3, Some(1), "up"), Some(0));
        assert_eq!(step(3, Some(0), "up"), Some(0));
        assert_eq!(step(3, None, "down"), Some(0));
        assert_eq!(step(3, None, "up"), Some(2));
        assert_eq!(step(3, Some(1), "home"), Some(0));
        assert_eq!(step(3, Some(1), "end"), Some(2));
        assert_eq!(step(3, Some(1), "enter"), Some(1));
        assert_eq!(step(3, None, "enter"), None);
        assert_eq!(step(3, Some(1), "x"), None);
        assert_eq!(step(0, None, "down"), None);
    }

    #[test]
    fn discard_all_says_which_files_are_gone_for_good() {
        assert_eq!(
            discard_all_body(1, 0),
            "This throws away every uncommitted change to the file, staged or not. \
             It can't be undone."
        );
        assert_eq!(
            discard_all_body(1, 1),
            "This throws away every uncommitted change to the file, staged or not. \
             It was never committed, so it is deleted for good."
        );
        assert_eq!(
            discard_all_body(3, 3),
            "This throws away every uncommitted change to these files, staged or not. \
             They were never committed, so they are deleted for good."
        );
        assert_eq!(
            discard_all_body(3, 1),
            "This throws away every uncommitted change to these files, staged or not. \
             1 of them was never committed and is deleted for good."
        );
        assert_eq!(
            discard_all_body(3, 2),
            "This throws away every uncommitted change to these files, staged or not. \
             2 of them were never committed and are deleted for good."
        );
    }

    #[test]
    fn a_git_read_does_not_start_while_it_runs() {
        let mut reads = GitReads::default();
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert!(reads.start(a, GitRead::PullRequest));
        assert!(!reads.start(a, GitRead::PullRequest));
        assert!(reads.start(b, GitRead::PullRequest));
        assert!(reads.start(a, GitRead::Status));
        assert!(!reads.end(a, GitRead::PullRequest));
        assert!(reads.start(a, GitRead::PullRequest));
    }

    #[test]
    fn status_asked_for_while_it_runs_runs_once_more() {
        let mut reads = GitReads::default();
        let a = Path::new("/a");
        assert!(reads.start(a, GitRead::Status));
        assert!(!reads.end(a, GitRead::Status));
        assert!(reads.start(a, GitRead::Status));
        assert!(!reads.start(a, GitRead::Status));
        assert!(!reads.start(a, GitRead::Status));
        assert!(reads.end(a, GitRead::Status));
        assert!(reads.start(a, GitRead::Status));
        assert!(!reads.end(a, GitRead::Status));
    }

    #[test]
    fn status_that_timed_out_rests_before_it_runs_again() {
        let mut reads = GitReads::default();
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert!(reads.start(a, GitRead::Status));
        // Asked for again while it ran, then it timed out: no new run at once.
        assert!(!reads.start(a, GitRead::Status));
        assert!(!reads.status_ended(a, true));
        assert!(!reads.end(a, GitRead::Status));
        assert!(!reads.start(a, GitRead::Status));
        assert!(reads.start(b, GitRead::Status));
        assert!(reads.start(a, GitRead::PullRequest));
        // Once the pause is over it runs, and a status that works ends it.
        reads
            .status_timed_out
            .insert(a.to_path_buf(), Instant::now() - STATUS_PAUSE);
        assert!(reads.start(a, GitRead::Status));
        assert!(reads.status_ended(a, false));
        assert!(!reads.status_ended(a, false));
    }
}
