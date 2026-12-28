//! What automations wait for on GitHub, read together with the inbox: one
//! call for all of them, and none while no automation needs it. What it means
//! is in `automation::github`; the shell keeps the readings.

use gpui::{AppContext as _, Context};
use serde_json::Value;

use super::pr::ItemRef;
use super::{Error, GitHub, GitHubEvent, polls, read_only};
use crate::automation::worktree::{PullBranch, Source};
use crate::automation::{Cause, NoFolder, Reading, Wanted, github_args};
use crate::t;

/// The reads for automations.
#[derive(Default)]
pub(super) struct Reads {
    wanted: Vec<Wanted>,
    busy: bool,
    /// Something new was asked for while a read was going.
    again: bool,
    /// Why the last read failed.
    problem: Option<Error>,
}

impl GitHub {
    /// What to read from now on with every read of the inbox. What was not
    /// asked for before is read now.
    pub fn watch_repos(&mut self, wanted: Vec<Wanted>, cx: &mut Context<Self>) {
        let more = wanted.iter().any(|w| !self.reads.wanted.contains(w));
        self.reads.wanted = wanted;
        if more && self.polls() {
            self.read_watched(cx);
        }
    }

    /// Whether automations can wait on GitHub: it is signed in and not
    /// read-only.
    pub fn usable(&self) -> bool {
        !Self::disabled() && !read_only() && self.polls() && polls(self.reads.problem.as_ref())
    }

    pub(super) fn read_watched(&mut self, cx: &mut Context<Self>) {
        // A test Arakun shares the person's sign-in: it must not start work
        // on what happens to their pull requests.
        if self.reads.wanted.is_empty() || Self::disabled() || read_only() {
            return;
        }
        if self.reads.busy {
            self.reads.again = true;
            return;
        }
        self.reads.busy = true;
        let wanted = self.reads.wanted.clone();
        cx.spawn(async move |this, cx| {
            let asked = wanted.clone();
            let read = cx
                .background_spawn(crate::guard::task(async move { read(&asked) }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reads.busy = false;
                match read {
                    Ok(reading) => {
                        this.reads.problem = None;
                        cx.emit(GitHubEvent::Read(wanted, reading));
                    }
                    Err(e) => {
                        eprintln!("arakun: automations could not read GitHub: {}", e.text());
                        this.reads.problem = Some(e);
                    }
                }
                cx.notify();
                if std::mem::take(&mut this.reads.again) {
                    this.read_watched(cx);
                }
            });
        })
        .detach();
    }
}

/// Asks GitHub about `wanted`. Runs `gh`: not for the UI thread.
pub fn read(wanted: &[Wanted]) -> Result<Reading, Error> {
    let out = super::gh_answer(
        &std::env::temp_dir(),
        &github_args(wanted),
        None,
        crate::platform::GIT_REMOTE,
    )?;
    // `gh` fails over one repository it can't find, with the answer about the
    // others on its stdout.
    match Reading::parse(&out.stdout, wanted) {
        Some(reading) => Ok(reading),
        None if out.status.success() => Err(Error::Other(
            t!("github-gh-unexpected", error = "no data").to_string(),
        )),
        None => Err(super::gh_failed(&out.stderr, out.status)),
    }
}

fn is_me(login: &str) -> bool {
    super::pr::me().is_ok_and(|me| me.eq_ignore_ascii_case(login))
}

fn api(path: &str) -> Result<Value, String> {
    let limit = crate::platform::GIT_REMOTE;
    super::gh_json(&std::env::temp_dir(), &["api", path], limit).map_err(|e| e.text())
}

/// Reads where the code of pull request `item` is, and for a run with `cause`
/// whether its author is trusted. Runs `gh`: not for the UI thread.
pub fn unattended(item: &ItemRef, cause: &Cause) -> Result<PullBranch, String> {
    PullBranch::read(&item.repo, item.number, cause, is_me, api)
}

/// Whether a run with `cause` may start for `source`, or why not. Runs `gh`:
/// not for the UI thread.
pub fn vet(source: &Source, cause: &Cause) -> Result<(), NoFolder> {
    source.vet(cause, is_me, api)
}
