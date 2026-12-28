//! What automations wait for on GitHub, read together with the inbox: one
//! call for all of them, and none while no automation needs it. What it means
//! is in `automation::github`; the shell keeps the readings.

use gpui::{AppContext as _, Context};
use serde_json::Value;

use super::pr::{ItemRef, PullTarget};
use super::{Error, GitHub, GitHubEvent, polls, read_only};
use crate::automation::{Reading, Wanted, github_args};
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

/// A pull request to work on without a person looking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unattended {
    pub target: PullTarget,
    /// Its code comes from someone who can push to the repository anyway, or
    /// from the reader.
    pub trusted: bool,
}

/// Reads where the code of pull request `item` is and whose it is. Runs `gh`:
/// not for the UI thread.
pub fn unattended(item: &ItemRef) -> Result<Unattended, Error> {
    let path = format!("repos/{}/pulls/{}", item.repo, item.number);
    let pull: Value = super::gh_json(
        &std::env::temp_dir(),
        &["api", &path],
        crate::platform::GIT_REMOTE,
    )?;
    let login = pull["user"]["login"].as_str().unwrap_or_default();
    // Asked only when it decides something.
    let mine = is_fork(&pull)
        && !trusts(&pull)
        && super::pr::me().is_ok_and(|me| me.eq_ignore_ascii_case(login));
    Ok(target_of(item, &pull, mine))
}

/// A deleted fork has no repository any more.
fn is_fork(pull: &Value) -> bool {
    let repo = |side: &str| pull[side]["repo"]["full_name"].as_str().map(str::to_string);
    repo("head").is_none() || repo("head") != repo("base")
}

fn trusts(pull: &Value) -> bool {
    matches!(
        pull["author_association"].as_str(),
        Some("OWNER" | "MEMBER" | "COLLABORATOR")
    )
}

fn target_of(item: &ItemRef, pull: &Value, mine: bool) -> Unattended {
    let fork = is_fork(pull);
    let branch = if fork {
        // As `Pull::local_branch` names it.
        format!("pr-{}", item.number)
    } else {
        pull["head"]["ref"].as_str().unwrap_or_default().to_string()
    };
    Unattended {
        target: PullTarget {
            repo: item.repo.clone(),
            number: item.number,
            branch,
            track: !fork,
        },
        trusted: !fork || mine || trusts(pull),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::pr::ItemKind;
    use serde_json::json;

    #[test]
    fn a_forks_code_is_trusted_by_who_wrote_it() {
        let item = ItemRef {
            repo: "o/r".into(),
            number: 64,
            kind: ItemKind::Pull,
        };
        let pull = |head: Value, who: &str| {
            json!({
                "head": {"ref": "main", "repo": head},
                "base": {"ref": "main", "repo": {"full_name": "o/r"}},
                "author_association": who,
            })
        };
        let fork = || json!({"full_name": "eve/r"});
        let of = |pull: Value, mine| {
            let u = target_of(&item, &pull, mine);
            (u.target.branch, u.target.track, u.trusted)
        };
        let own = json!({"full_name": "o/r"});
        // Only someone who can push there has a branch in the repository.
        assert_eq!(
            of(pull(own, "CONTRIBUTOR"), false),
            ("main".into(), true, true)
        );
        // A fork's `main` is not this clone's `main`.
        for (who, mine, trusted) in [
            ("NONE", false, false),
            ("CONTRIBUTOR", false, false),
            ("FIRST_TIME_CONTRIBUTOR", false, false),
            ("COLLABORATOR", false, true),
            ("CONTRIBUTOR", true, true),
        ] {
            assert_eq!(
                of(pull(fork(), who), mine),
                ("pr-64".into(), false, trusted),
                "{who}"
            );
        }
        assert!(!of(pull(Value::Null, "NONE"), false).2);
    }
}
