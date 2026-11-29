//! `ready` from Linear: wait for the pull request's required checks, then
//! mark it ready for review. It never merges: that stays with a person.
//!
//! No session does this, so it takes no slot and works after the session
//! ended. A project's own rule, such as "wait for the checks, then ready",
//! is met by waiting for the checks GitHub requires; nothing here knows a
//! project.
//!
//! The required checks are read with `gh api graphql`, not with
//! `gh pr checks --json`, which old `gh` versions don't have. A check is
//! required when GitHub says so of a check on the head commit, or when the
//! base branch's rulesets name it: that second list catches a required
//! check that hasn't started yet. Classic branch protection is only seen
//! once its checks report, since reading it needs admin rights.

use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::pr::parse_url;
use super::runs::ReportKind;
use super::task::{self, Target, Task};
use crate::git;
use crate::platform::GIT_REMOTE;

/// How long `ready` waits for the checks before it gives up.
pub const WAIT: Duration = Duration::from_secs(60 * 60);
/// How often the checks are read while they run.
pub const POLL: Duration = Duration::from_secs(30);
/// Reads in a row that may fail before the wait gives up: GitHub or the
/// network can drop one.
const MISSES: u32 = 3;

/// What Linear hears as soon as a `ready` reply is taken.
pub fn waiting_line() -> String {
    "Waiting for the pull request's required checks before marking it ready for review.".to_string()
}

/// What Linear hears when `ready` comes for a run with no pull request.
pub fn no_pr_line() -> String {
    "This issue has no open pull request to mark ready for review.".to_string()
}

/// How a pull request's checks stand for `ready`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    /// The required checks that failed, by name.
    Failed(Vec<String>),
    /// The required checks still running, or not started yet.
    Pending(Vec<String>),
}

/// What one check on the head commit says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    Pass,
    Fail,
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub required: bool,
    pub bucket: Bucket,
}

/// The pull request as `ready` reads it each time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub open: bool,
    pub draft: bool,
    pub checks: Vec<Check>,
}

/// The verdict on `checks` for the required names: those the base branch's
/// rules list (`ruled`) and those GitHub marks required on the head. A name
/// that reports more than once, as after a rerun, is pending while any
/// report is, and passes once one passed.
pub fn verdict(ruled: &[String], checks: &[Check]) -> Verdict {
    let mut names: Vec<&str> = ruled.iter().map(String::as_str).collect();
    for c in checks.iter().filter(|c| c.required) {
        if !names.contains(&c.name.as_str()) {
            names.push(&c.name);
        }
    }
    let (mut failed, mut pending) = (Vec::new(), Vec::new());
    for name in names {
        let buckets: Vec<Bucket> = checks
            .iter()
            .filter(|c| c.name == name)
            .map(|c| c.bucket)
            .collect();
        if buckets.is_empty() || buckets.contains(&Bucket::Pending) {
            pending.push(name.to_string());
        } else if !buckets.contains(&Bucket::Pass) {
            failed.push(name.to_string());
        }
    }
    if !failed.is_empty() {
        Verdict::Failed(failed)
    } else if !pending.is_empty() {
        Verdict::Pending(pending)
    } else {
        Verdict::Passed
    }
}

const STATE_QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){\
repository(owner:$owner,name:$name){pullRequest(number:$number){state isDraft \
commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{__typename \
... on CheckRun{name status conclusion isRequired(pullRequestNumber:$number)} \
... on StatusContext{context state isRequired(pullRequestNumber:$number)}}}}}}}}}}";

/// The pull request in GitHub's answer to [`STATE_QUERY`].
pub fn parse_state(text: &str) -> Option<State> {
    let v: Value = serde_json::from_str(text).ok()?;
    let pr = v.pointer("/data/repository/pullRequest")?;
    let nodes = pr
        .pointer("/commits/nodes/0/commit/statusCheckRollup/contexts/nodes")
        .and_then(Value::as_array);
    let checks = nodes
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let (name, bucket) = match c["__typename"].as_str()? {
                "CheckRun" => {
                    let bucket = if c["status"].as_str() != Some("COMPLETED") {
                        Bucket::Pending
                    } else if matches!(
                        c["conclusion"].as_str(),
                        Some("SUCCESS" | "NEUTRAL" | "SKIPPED")
                    ) {
                        Bucket::Pass
                    } else {
                        Bucket::Fail
                    };
                    (c["name"].as_str()?, bucket)
                }
                "StatusContext" => {
                    let bucket = match c["state"].as_str() {
                        Some("SUCCESS") => Bucket::Pass,
                        Some("FAILURE" | "ERROR") => Bucket::Fail,
                        _ => Bucket::Pending,
                    };
                    (c["context"].as_str()?, bucket)
                }
                _ => return None,
            };
            Some(Check {
                name: name.to_string(),
                required: c["isRequired"].as_bool() == Some(true),
                bucket,
            })
        })
        .filter(|c| !c.name.is_empty())
        .collect();
    Some(State {
        open: pr["state"].as_str() == Some("OPEN"),
        draft: pr["isDraft"].as_bool() == Some(true),
        checks,
    })
}

/// The status checks the rulesets on `base` require, as GitHub answers
/// `repos/{repo}/rules/branches/{base}`. None when the answer is not a list
/// of rules, such as an error.
pub fn parse_ruled(text: &str) -> Option<Vec<String>> {
    let Ok(Value::Array(rules)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let mut out: Vec<String> = Vec::new();
    for r in rules
        .iter()
        .filter(|r| r["type"] == "required_status_checks")
    {
        let checks = r
            .pointer("/parameters/required_status_checks")
            .and_then(Value::as_array);
        for c in checks.into_iter().flatten() {
            if let Some(name) = c["context"].as_str()
                && !name.is_empty()
                && !out.iter().any(|o| o == name)
            {
                out.push(name.to_string());
            }
        }
    }
    Some(out)
}

fn gh(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git::output(git::gh(dir).args(args), GIT_REMOTE).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn read_state(dir: &Path, repo: &str, number: u64) -> Result<State, String> {
    let (owner, name) = repo.split_once('/').ok_or("no repository")?;
    let text = gh(
        dir,
        &[
            "api",
            "graphql",
            "-f",
            &format!("query={STATE_QUERY}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
            "-F",
            &format!("number={number}"),
        ],
    )?;
    parse_state(&text).ok_or_else(|| "unexpected answer from GitHub".to_string())
}

/// An error when the rules can't be read: a ruled check that hasn't started
/// would then be missed, and the pull request marked ready too early.
fn read_ruled(dir: &Path, repo: &str, base: &str) -> Result<Vec<String>, String> {
    let text = gh(
        dir,
        &["api", &format!("repos/{repo}/rules/branches/{base}")],
    )?;
    parse_ruled(&text).ok_or_else(|| "unexpected answer from GitHub".to_string())
}

fn names(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn checks_word(n: usize) -> &'static str {
    if n == 1 { "check" } else { "checks" }
}

pub fn failed_line(number: u64, failed: &[String]) -> String {
    format!(
        "Pull request #{number} stays a draft: the required {} {} failed. Reply `fix checks` to \
         have them fixed, then `ready` again.",
        checks_word(failed.len()),
        names(failed)
    )
}

pub fn timed_out_line(number: u64, pending: &[String], waited: Duration) -> String {
    format!(
        "Pull request #{number} stays a draft: the required {} {} did not finish within {} \
         minutes. Reply `ready` again later.",
        checks_word(pending.len()),
        names(pending),
        waited.as_secs() / 60
    )
}

pub fn ready_line(number: u64, url: &str) -> String {
    format!("Pull request #{number} passed its required checks and is ready for review: {url}")
}

pub fn already_line(number: u64, url: &str) -> String {
    format!("Pull request #{number} is already ready for review: {url}")
}

fn closed_line(number: u64) -> String {
    format!("Pull request #{number} is no longer open, so it was not marked ready for review.")
}

fn not_marked_line(number: u64, reason: &str) -> String {
    format!(
        "Pull request #{number} passed its required checks, but marking it ready for review \
         failed: {}",
        super::start::reason(reason, std::env::home_dir().as_deref())
    )
}

/// How Linear hears what [`mark_ready`] gave. With a session at work the
/// line is a thought, so the session's own answer still ends it in Linear;
/// otherwise it ends the session as an answer or an error.
pub fn report(marked: Result<String, String>, at_work: bool) -> (ReportKind, String) {
    match marked {
        Ok(line) | Err(line) if at_work => (ReportKind::Thought, line),
        Ok(line) => (ReportKind::Response, line),
        Err(line) => (ReportKind::Error, line),
    }
}

/// Off the UI thread: waits up to `wait` for the required checks of the
/// pull request at `target`, reading them every [`POLL`], then marks it
/// ready for review. Ok is the line Linear hears when it is ready, Err the
/// one when it stays a draft. `sleep` waits without holding a thread, so a
/// wait of an hour costs none.
pub async fn mark_ready<S, F>(target: &Target, wait: Duration, sleep: S) -> Result<String, String>
where
    S: Fn(Duration) -> F,
    F: Future<Output = ()>,
{
    let view = task::read(&target.dir, &target.pr)
        .map_err(|e| task::unread_pr_line(Task::Ready, &e))?
        .ok_or_else(no_pr_line)?;
    let (number, url) = (view.number, view.url.clone());
    let (repo, _) = parse_url(&url).ok_or_else(no_pr_line)?;
    let deadline = Instant::now() + wait;
    let mut ruled: Option<Vec<String>> = None;
    let mut misses = 0;
    loop {
        // The rules are read once; until then a miss counts like one on the
        // state, and the pull request stays a draft if they can't be read.
        let read = match &ruled {
            Some(r) => Ok(Vec::clone(r)),
            None => read_ruled(&target.dir, &repo, &view.base_ref_name),
        }
        .and_then(|r| Ok((r, read_state(&target.dir, &repo, number)?)));
        let state = match read {
            Ok((r, s)) => {
                ruled = Some(r);
                misses = 0;
                s
            }
            Err(e) => {
                misses += 1;
                if misses >= MISSES || Instant::now() >= deadline {
                    return Err(task::unread_pr_line(Task::Ready, &e));
                }
                sleep(POLL).await;
                continue;
            }
        };
        if !state.open {
            return Err(closed_line(number));
        }
        if !state.draft {
            return Ok(already_line(number, &url));
        }
        match verdict(ruled.as_deref().unwrap_or_default(), &state.checks) {
            Verdict::Passed => break,
            Verdict::Failed(failed) => return Err(failed_line(number, &failed)),
            Verdict::Pending(pending) if Instant::now() >= deadline => {
                return Err(timed_out_line(number, &pending, wait));
            }
            Verdict::Pending(_) => sleep(POLL).await,
        }
    }
    let n = number.to_string();
    gh(&target.dir, &["pr", "ready", &n, "-R", &repo]).map_err(|e| not_marked_line(number, &e))?;
    Ok(ready_line(number, &url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(name: &str, required: bool, bucket: Bucket) -> Check {
        Check {
            name: name.into(),
            required,
            bucket,
        }
    }

    #[test]
    fn only_required_checks_decide() {
        let checks = [
            check("lint", true, Bucket::Pass),
            check("codeql", false, Bucket::Pending),
            check("docs", false, Bucket::Fail),
        ];
        assert_eq!(verdict(&[], &checks), Verdict::Passed);
        assert_eq!(verdict(&[], &[]), Verdict::Passed);
    }

    #[test]
    fn a_ruled_check_that_has_not_started_is_pending() {
        let checks = [check("lint", true, Bucket::Pass)];
        assert_eq!(
            verdict(&["lint".into(), "tests".into()], &checks),
            Verdict::Pending(vec!["tests".into()])
        );
    }

    #[test]
    fn a_failure_wins_over_pending_and_a_rerun_that_passed_wins_over_it() {
        let checks = [
            check("lint", true, Bucket::Fail),
            check("tests", true, Bucket::Pending),
            check("title", true, Bucket::Fail),
            check("title", true, Bucket::Pass),
        ];
        assert_eq!(verdict(&[], &checks), Verdict::Failed(vec!["lint".into()]));
        let rerunning = [
            check("lint", true, Bucket::Fail),
            check("lint", true, Bucket::Pending),
        ];
        assert_eq!(
            verdict(&[], &rerunning),
            Verdict::Pending(vec!["lint".into()])
        );
    }

    #[test]
    fn the_state_is_read_from_githubs_answer() {
        let text = json!({"data": {"repository": {"pullRequest": {
        "state": "OPEN", "isDraft": true,
        "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": [
            {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED",
             "conclusion": "SKIPPED", "isRequired": true},
            {"__typename": "CheckRun", "name": "tests", "status": "IN_PROGRESS",
             "conclusion": null, "isRequired": true},
            {"__typename": "CheckRun", "name": "title", "status": "COMPLETED",
             "conclusion": "CANCELLED", "isRequired": false},
            {"__typename": "StatusContext", "context": "approval", "state": "PENDING",
             "isRequired": true},
            {"__typename": "StatusContext", "context": "deploy", "state": "ERROR",
             "isRequired": false}
        ]}}}}]}}}}})
        .to_string();
        let s = parse_state(&text).unwrap();
        assert!(s.open && s.draft);
        assert_eq!(
            s.checks,
            [
                check("lint", true, Bucket::Pass),
                check("tests", true, Bucket::Pending),
                check("title", false, Bucket::Fail),
                check("approval", true, Bucket::Pending),
                check("deploy", false, Bucket::Fail),
            ]
        );
        // A pull request with no checks yet has no rollup.
        let bare = json!({"data": {"repository": {"pullRequest": {
            "state": "MERGED", "isDraft": false,
            "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}}}}})
        .to_string();
        let s = parse_state(&bare).unwrap();
        assert!(!s.open && !s.draft && s.checks.is_empty());
        assert_eq!(parse_state("{}"), None);
    }

    #[test]
    fn ruled_checks_are_read_once_each() {
        let text = json!([
            {"type": "pull_request", "parameters": {}},
            {"type": "required_status_checks", "parameters": {"required_status_checks": [
                {"context": "lint"}, {"context": "tests", "integration_id": 15368}]}},
            {"type": "required_status_checks", "parameters": {"required_status_checks": [
                {"context": "lint"}]}}
        ])
        .to_string();
        assert_eq!(parse_ruled(&text).unwrap(), ["lint", "tests"]);
        assert_eq!(parse_ruled("[]"), Some(Vec::new()));
        assert_eq!(parse_ruled(r#"{"message": "Not Found"}"#), None);
        assert_eq!(parse_ruled("not json"), None);
    }

    #[test]
    fn a_session_at_work_hears_a_thought() {
        let ok = || Ok::<_, String>("done".to_string());
        assert_eq!(report(ok(), false).0, ReportKind::Response);
        assert_eq!(report(Err("no".into()), false).0, ReportKind::Error);
        assert_eq!(report(ok(), true).0, ReportKind::Thought);
        assert_eq!(report(Err("no".into()), true).0, ReportKind::Thought);
    }

    #[test]
    fn linear_hears_which_checks_and_the_link() {
        assert_eq!(
            failed_line(7, &["lint".into()]),
            "Pull request #7 stays a draft: the required check `lint` failed. Reply `fix \
             checks` to have them fixed, then `ready` again."
        );
        assert_eq!(
            timed_out_line(7, &["a".into(), "b".into(), "c".into()], WAIT),
            "Pull request #7 stays a draft: the required checks `a`, `b` and `c` did not \
             finish within 60 minutes. Reply `ready` again later."
        );
        assert_eq!(
            ready_line(7, "https://github.com/a/b/pull/7"),
            "Pull request #7 passed its required checks and is ready for review: \
             https://github.com/a/b/pull/7"
        );
    }
}
