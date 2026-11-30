//! Watching a pull request a session opened: what each read of it hands the
//! session. New review threads go back as the "address comments" prompt and
//! new failed checks as the "fix checks" prompt, both set to push, since the
//! session is on the pull request's branch. The shell (`shell/pr_watch.rs`)
//! reads the pull request, keeps a [`Watch`] per session and sends the prompt.

use arakun_core::github::prompts::Finish;
use serde::{Deserialize, Serialize};

use super::*;

/// Rounds of failed checks in a row an agent gets before they are left to
/// the person, as the project's check does.
pub const CHECK_ROUNDS: u8 = 3;
/// Failed checks whose log is read for the prompt; the agent reads the rest.
pub const LOGS_READ: usize = 2;

/// What a session watches, kept with the session so it outlives a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    /// The pull request's web address, as the session linked it.
    pub url: String,
    /// The last comment of each review thread handed over: a thread goes
    /// again only when someone writes in it after that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<u64>,
    /// The failed checks handed over, as `<head commit>:<workflow>/<name>`:
    /// the same check failing on a new commit goes again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    /// Rounds of failed checks handed over in a row: back to 0 once the
    /// checks pass or the person writes. Past [`CHECK_ROUNDS`] the failures
    /// were left to the person, and further ones are only noted.
    #[serde(default)]
    pub rounds: u8,
}

impl Watch {
    pub fn new(url: String) -> Self {
        Self {
            url,
            ..Default::default()
        }
    }
}

/// What one read of the pull request calls for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Merged or closed: the watch ends.
    Done { merged: bool },
    /// Hand `prompt` to the session; `notice` says why in its transcript.
    Send { prompt: String, notice: String },
    /// Checks failed again after [`CHECK_ROUNDS`] rounds: say so, send nothing.
    GiveUp { notice: String },
    /// Nothing new.
    Wait,
}

/// A check as `<workflow>/<name>`: two workflows may both have a `Tests`.
pub fn check_name(c: &CheckRun) -> String {
    format!("{}/{}", c.workflow, c.name)
}

/// The key a failed check is handed over under.
fn check_key(head: &str, c: &CheckRun) -> String {
    format!("{head}:{}", check_name(c))
}

/// The failed checks of the head commit not handed over yet.
pub fn new_failures(w: &Watch, pull: &Pull) -> Vec<CheckRun> {
    checks_summary(pull)
        .checks
        .into_iter()
        .filter(|c| c.state == CheckState::Failed)
        .filter(|c| !w.checks.contains(&check_key(&pull.head_ref_oid, c)))
        .collect()
}

/// The open review threads someone other than the author wrote in last,
/// since they were handed over. The author's own last word (the agent
/// answering on GitHub) is no new finding.
fn new_threads(w: &Watch, pull: &Pull) -> Vec<Thread> {
    let author = &pull.author.login;
    open_threads(pull)
        .into_iter()
        .filter(|t| {
            t.comments.last().is_some_and(|c| {
                !c.user.login.eq_ignore_ascii_case(author) && !w.threads.contains(&c.id)
            })
        })
        .collect()
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// What to do after reading `pull`, and the watch as it is after it.
/// `logs` are the ends of failed checks' logs, by [`check_name`], when read.
/// Review threads go first: the push that answers them runs the checks again.
pub fn step(
    w: &mut Watch,
    item: &ItemRef,
    pull: &Pull,
    logs: &[(String, Vec<crate::ci::LogLine>)],
) -> Step {
    match pull.state.as_str() {
        "MERGED" => return Step::Done { merged: true },
        "CLOSED" => return Step::Done { merged: false },
        _ => {}
    }
    let sum = checks_summary(pull);
    if sum.failed == 0 && sum.running == 0 && sum.passed > 0 {
        w.rounds = 0;
    }
    let label = format!("#{}", item.number);
    let threads = new_threads(w, pull);
    if !threads.is_empty() {
        w.threads.extend(
            threads
                .iter()
                .filter_map(|t| t.comments.last().map(|c| c.id)),
        );
        return Step::Send {
            prompt: comments_prompt_for(item, &pull.title, pull, &threads, Finish::Push),
            notice: format!(
                "Watching {label} · {} to address",
                count(threads.len(), "review comment", "review comments")
            ),
        };
    }
    let failed = new_failures(w, pull);
    if failed.is_empty() {
        return Step::Wait;
    }
    w.checks
        .extend(failed.iter().map(|c| check_key(&pull.head_ref_oid, c)));
    // Said once; later failures are only noted until the checks pass.
    if w.rounds > CHECK_ROUNDS {
        return Step::Wait;
    }
    if w.rounds == CHECK_ROUNDS {
        w.rounds += 1;
        return Step::GiveUp {
            notice: format!(
                "Watching {label} · checks still fail after {CHECK_ROUNDS} tries, left to you"
            ),
        };
    }
    w.rounds += 1;
    let with_logs: Vec<(&CheckRun, Option<&[crate::ci::LogLine]>)> = failed
        .iter()
        .map(|c| {
            let name = check_name(c);
            let log = logs.iter().find(|(n, _)| *n == name).map(|(_, l)| &l[..]);
            (c, log)
        })
        .collect();
    Step::Send {
        prompt: fix_checks_prompt_for(item, &pull.title, pull, &with_logs, Finish::Push),
        notice: format!(
            "Watching {label} · {} to fix",
            count(failed.len(), "failed check", "failed checks")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    const URL: &str = "https://github.com/ArakunHQ/arakun/pull/41";

    fn send(step: Step) -> (String, String) {
        match step {
            Step::Send { prompt, notice } => (prompt, notice),
            other => panic!("expected a prompt, got {other:?}"),
        }
    }

    #[test]
    fn hands_over_threads_once_then_checks() {
        let (item, pull) = (item(ItemKind::Pull), pull());
        let mut w = Watch::new(URL.into());
        // Karlo's thread ends with the author's answer: only the lone one goes.
        let (prompt, notice) = send(step(&mut w, &item, &pull, &[]));
        assert_eq!(notice, "Watching #41 · 1 review comment to address");
        assert!(
            prompt.contains("Name the test after what it checks."),
            "{prompt}"
        );
        assert!(
            !prompt.contains("This reads the name too early."),
            "{prompt}"
        );
        assert!(prompt.contains("push to `fix/tab-name`"), "{prompt}");
        assert_eq!(w.threads, [103]);

        // Next read: the Nightly tests failed on the head commit.
        let line = crate::ci::LogLine {
            kind: crate::ci::LineKind::Error,
            text: "error: the nightly log".into(),
        };
        let logs = [
            ("CI/Tests".to_string(), vec![]),
            ("Nightly/Tests".to_string(), vec![line]),
        ];
        let (prompt, notice) = send(step(&mut w, &item, &pull, &logs));
        assert_eq!(notice, "Watching #41 · 1 failed check to fix");
        assert!(prompt.contains("Tests (Nightly)"), "{prompt}");
        // Its own workflow's log, not another `Tests`.
        assert!(prompt.contains("error: the nightly log"), "{prompt}");
        assert_eq!(w.rounds, 1);

        // Nothing new after that.
        assert_eq!(step(&mut w, &item, &pull, &[]), Step::Wait);
    }

    #[test]
    fn someone_writing_again_sends_the_thread_again() {
        let (item, mut pull) = (item(ItemKind::Pull), pull());
        let mut w = Watch::new(URL.into());
        send(step(&mut w, &item, &pull, &[]));
        let mut again = pull.inline[0].clone();
        again.id = 104;
        again.in_reply_to_id = Some(101);
        again.user.login = "Karlo".into();
        again.body = "Still too early.".into();
        again.created_at = "2026-11-14T13:00:00Z".into();
        pull.inline.push(again);
        let (prompt, _) = send(step(&mut w, &item, &pull, &[]));
        assert!(prompt.contains("Still too early."), "{prompt}");
        assert!(!prompt.contains("Name the test after"), "{prompt}");
    }

    #[test]
    fn a_new_commit_failing_again_counts_a_round_until_it_gives_up() {
        let (item, mut pull) = (item(ItemKind::Pull), pull());
        pull.inline.clear();
        let mut w = Watch::new(URL.into());
        for round in 1..=CHECK_ROUNDS {
            pull.head_ref_oid = format!("head{round}");
            send(step(&mut w, &item, &pull, &[]));
            assert_eq!(w.rounds, round);
        }
        pull.head_ref_oid = "head-last".into();
        assert!(matches!(
            step(&mut w, &item, &pull, &[]),
            Step::GiveUp { .. }
        ));
        // Said once, not again for each later failing commit.
        pull.head_ref_oid = "head-later".into();
        assert_eq!(step(&mut w, &item, &pull, &[]), Step::Wait);
    }

    #[test]
    fn passing_checks_start_the_rounds_again() {
        let (item, pull) = (item(ItemKind::Pull), ready());
        let mut w = Watch {
            rounds: CHECK_ROUNDS + 1,
            ..Watch::new(URL.into())
        };
        assert_eq!(step(&mut w, &item, &pull, &[]), Step::Wait);
        assert_eq!(w.rounds, 0);
    }

    #[test]
    fn merged_or_closed_ends_the_watch() {
        let (item, mut pull) = (item(ItemKind::Pull), pull());
        let mut w = Watch::new(URL.into());
        pull.state = "MERGED".into();
        assert_eq!(step(&mut w, &item, &pull, &[]), Step::Done { merged: true });
        pull.state = "CLOSED".into();
        assert_eq!(
            step(&mut w, &item, &pull, &[]),
            Step::Done { merged: false }
        );
    }

    #[test]
    fn a_ready_pull_request_has_nothing_to_send() {
        let mut w = Watch::new(URL.into());
        assert_eq!(
            step(&mut w, &item(ItemKind::Pull), &ready(), &[]),
            Step::Wait
        );
    }

    #[test]
    fn the_watch_survives_a_restart() {
        let w = Watch {
            url: URL.into(),
            threads: vec![103],
            checks: vec!["abc:CI/Tests".into()],
            rounds: 2,
        };
        let back: Watch = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(back, w);
        let bare: Watch = serde_json::from_str(&format!(r#"{{"url":"{URL}"}}"#)).unwrap();
        assert_eq!(bare, Watch::new(URL.into()));
    }
}
