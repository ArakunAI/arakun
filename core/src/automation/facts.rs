//! What a host knows right now, as plain data. The app and the server fill
//! it in from what they already read; the engine reads nothing itself.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Everything the triggers are checked against.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// GitHub can't be used: signed out, or read-only as in a test Arakun.
    pub no_github: bool,
    /// The login GitHub is signed in with; empty while it is not known.
    pub me: String,
    pub pulls: Vec<PullFacts>,
    pub failed_runs: Vec<FailedRun>,
    pub heads: Vec<BranchHead>,
    pub sessions: Vec<SessionFacts>,
}

impl Facts {
    pub(super) fn pull(&self, repo: &str, number: u64) -> Option<&PullFacts> {
        self.pulls
            .iter()
            .find(|p| p.number == number && p.repo.eq_ignore_ascii_case(repo))
    }

    pub(super) fn pulls_of<'a>(&'a self, repo: &'a str) -> impl Iterator<Item = &'a PullFacts> {
        self.pulls
            .iter()
            .filter(move |p| p.repo.eq_ignore_ascii_case(repo))
    }

    pub(super) fn is_me(&self, login: &str) -> bool {
        self.me.eq_ignore_ascii_case(login)
    }
}

/// The run of an automation that made a session, a pull request or a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByRun {
    pub run: u64,
    pub automation: u64,
}

/// How the checks of a pull request stand, all of them together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checks {
    /// Not read, or it has none.
    #[default]
    Unknown,
    Running,
    Passed,
    Failed,
}

/// A pull request as GitHub last showed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullFacts {
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub branch: String,
    /// Its web address.
    pub url: String,
    /// The head commit.
    pub head: String,
    /// The login that opened it.
    pub author: String,
    /// Unix seconds; 0 when not known, which never fires.
    pub opened_at: u64,
    pub open: bool,
    pub merged: bool,
    pub checks: Checks,
    /// What `checks` was before it last changed, and when that was seen, in
    /// unix seconds. [`PullFacts::after`] keeps both.
    pub checks_were: Checks,
    pub checks_at: u64,
    /// GitHub's `mergeable`: MERGEABLE, CONFLICTING, UNKNOWN.
    pub mergeable: String,
    /// GitHub's `reviewDecision`: APPROVED, REVIEW_REQUIRED, CHANGES_REQUESTED, "".
    pub review: String,
    /// Who it waits on for a review, to say so.
    pub reviewers: Vec<String>,
    /// The run that opened it.
    pub by: Option<ByRun>,
    /// The run that made the head commit.
    pub head_by: Option<ByRun>,
}

impl PullFacts {
    /// This reading, with how its checks changed since the one `before`. The
    /// first reading of a pull request changes nothing: how its checks got
    /// there is not known.
    pub fn after(mut self, before: Option<&PullFacts>, now: u64) -> Self {
        let Some(before) = before else {
            return self;
        };
        let new_commit = before.head != self.head;
        (self.checks_were, self.checks_at) = if !new_commit && before.checks == self.checks {
            (before.checks_were, before.checks_at)
        } else if new_commit || before.checks == Checks::Unknown {
            // Whatever they are now, they ran since then.
            (Checks::Running, now)
        } else {
            (before.checks, now)
        };
        self
    }
}

/// A failed CI run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FailedRun {
    /// The project whose CI ran it.
    pub project: PathBuf,
    pub branch: String,
    pub id: u64,
    /// Unix seconds it finished; 0 when not known, which never fires.
    pub at: u64,
    /// Its web address.
    pub url: String,
    pub sha: String,
    /// The run that made the commit.
    pub by: Option<ByRun>,
}

/// The newest commit of a branch on GitHub.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BranchHead {
    /// `owner/name`.
    pub repo: String,
    pub branch: String,
    /// Whether it is the repository's default branch.
    pub is_default: bool,
    pub sha: String,
    /// Unix seconds it was seen to change to this commit; 0 for the first one
    /// read, which never fires.
    pub moved_at: u64,
    /// The run that made the commit.
    pub by: Option<ByRun>,
}

impl BranchHead {
    /// Whether it is `branch` of `repo`; None is the default branch.
    pub(super) fn is_on(&self, repo: &str, branch: Option<&str>) -> bool {
        self.repo.eq_ignore_ascii_case(repo)
            && branch.map_or(self.is_default, |branch| self.branch == branch)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionFacts {
    pub id: String,
    pub working: bool,
    /// The run that started it.
    pub by: Option<ByRun>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(head: &str, checks: Checks) -> PullFacts {
        PullFacts {
            head: head.into(),
            checks,
            ..Default::default()
        }
    }

    /// The change the last of `readings` ends with, read at 10, 20, 30…
    fn change(readings: &[(&str, Checks)]) -> (Checks, u64) {
        let mut last: Option<PullFacts> = None;
        for (i, (head, checks)) in readings.iter().enumerate() {
            let now = (i as u64 + 1) * 10;
            last = Some(read(head, *checks).after(last.as_ref(), now));
        }
        let last = last.unwrap();
        (last.checks_were, last.checks_at)
    }

    #[test]
    fn a_change_of_checks_is_kept_until_the_next() {
        use Checks::*;
        assert_eq!(change(&[("a", Failed)]), (Unknown, 0));
        assert_eq!(change(&[("a", Running), ("a", Failed)]), (Running, 20));
        assert_eq!(
            change(&[("a", Passed), ("a", Failed), ("a", Failed)]),
            (Passed, 20)
        );
    }

    #[test]
    fn checks_that_ran_between_two_readings_count_as_seen_running() {
        use Checks::*;
        // A new commit, whose checks failed before the next reading.
        assert_eq!(change(&[("a", Failed), ("b", Failed)]), (Running, 20));
        // One that had no checks yet.
        assert_eq!(change(&[("a", Unknown), ("a", Failed)]), (Running, 20));
    }
}
