//! Automations that wait for something to happen ("merge #64 when the checks
//! pass and tell me"), made from a sentence in the palette and confirmed
//! there. A rule waits for its trigger, runs its steps once, and expires.
//! The shell checks them where the data already arrives (GitHub's poll, CI
//! runs, sessions); this file is the pure part: the shapes as `rules.json`
//! keeps them, the checks and the store. The sentence parser and the JSON a
//! model may answer with are in core (`automation::sentence`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::automation::{self, sentence};
use crate::t;

#[cfg(test)]
pub use sentence::Clock;
pub use sentence::{clock, pr_number, reminder_title, schema, sounds_like_rule, timeless_reminder};

/// What a rule waits for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    PrChecksPass {
        repo: String,
        number: u64,
    },
    PrMerged {
        repo: String,
        number: u64,
    },
    CiFailed {
        branch: String,
        /// The project whose CI it watches, filled in when the rule is
        /// added. A failure on the same branch of another project must not
        /// fire it. Rules saved before this was kept have none and never fire.
        #[serde(default)]
        project: Option<PathBuf>,
    },
    SessionFinished {
        id: String,
        title: String,
    },
    /// A moment: a reminder or a timer. Unix seconds.
    At {
        at: u64,
    },
}

impl Trigger {
    pub fn describe(&self) -> String {
        match self {
            Trigger::PrChecksPass { number, .. } => {
                t!("palette-rule-trigger-checks-pass", number = *number).to_string()
            }
            Trigger::PrMerged { number, .. } => {
                t!("palette-rule-trigger-merged", number = *number).to_string()
            }
            Trigger::CiFailed { branch, .. } => {
                t!("palette-rule-trigger-ci-failed", branch = branch.as_str()).to_string()
            }
            Trigger::SessionFinished { title, .. } => {
                t!("palette-rule-trigger-session", title = title.as_str()).to_string()
            }
            Trigger::At { at } => t!("palette-rule-trigger-at", time = clock(*at)).to_string(),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Trigger::PrChecksPass { .. } | Trigger::PrMerged { .. } => "github",
            Trigger::CiFailed { .. } => "activity01",
            Trigger::SessionFinished { .. } => "message01",
            Trigger::At { .. } => "alarm-clock",
        }
    }
}

/// What a rule does when its trigger happens, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// Merges the trigger's pull request (squash unless said).
    Merge {
        #[serde(default = "squash")]
        method: String,
    },
    /// A notice on the island.
    Notify { text: String },
    /// A shell command in a terminal of the project.
    Run { command: String },
    /// A new agent session with this prompt.
    Agent { prompt: String },
}

fn squash() -> String {
    "squash".into()
}

impl Step {
    pub fn describe(&self) -> String {
        match self {
            Step::Merge { method } => match method.as_str() {
                "merge" => t!("palette-rule-step-merge").to_string(),
                "rebase" => t!("palette-rule-step-rebase").to_string(),
                _ => t!("palette-rule-step-squash").to_string(),
            },
            Step::Notify { .. } => t!("palette-rule-step-notify").to_string(),
            Step::Run { command } => {
                t!("palette-rule-step-run", command = command.as_str()).to_string()
            }
            Step::Agent { prompt } => {
                t!("palette-rule-step-agent", prompt = prompt.as_str()).to_string()
            }
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Step::Merge { .. } => "git-merge",
            Step::Notify { .. } => "alarm-clock",
            Step::Run { .. } => "computer-terminal01",
            Step::Agent { .. } => "sparkles",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "why", rename_all = "snake_case")]
pub enum State {
    Waiting,
    /// Fired and running its steps; `Done` or `Failed` once they ended.
    Running,
    Done,
    Expired,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: u64,
    pub title: String,
    pub trigger: Trigger,
    pub steps: Vec<Step>,
    /// Where commands and agents run.
    #[serde(default)]
    pub dir: Option<PathBuf>,
    pub created: u64,
    pub expires: u64,
    pub state: State,
    /// The last thing it noticed, for the Automations dialog: "Needs Rik's approval".
    #[serde(default)]
    pub note: String,
    /// A session rule fires on the change from working to done, so it must
    /// have seen the session working first.
    #[serde(default)]
    pub seen_busy: bool,
}

/// A pull request as the GitHub entity last read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullFacts {
    pub repo: String,
    pub number: u64,
    /// "passed", "failed", "running" or "" when unknown.
    pub checks: String,
    pub merged: bool,
    pub open: bool,
    /// GitHub's `mergeable`: MERGEABLE, CONFLICTING, UNKNOWN.
    pub mergeable: String,
    /// GitHub's `reviewDecision`: APPROVED, REVIEW_REQUIRED, CHANGES_REQUESTED, "".
    pub review: String,
    /// Who it waits on for a review, to say so.
    pub reviewers: Vec<String>,
}

/// A failed CI run as a rule sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FailedRun {
    /// The project whose CI ran it.
    pub project: PathBuf,
    pub branch: String,
    pub id: u64,
    /// Unix seconds it finished.
    pub at: u64,
}

/// What the app knows right now, gathered by the shell each check.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub pulls: Vec<PullFacts>,
    pub failed_runs: Vec<FailedRun>,
    /// Sessions: (id, working).
    pub sessions: Vec<(String, bool)>,
}

impl Facts {
    fn pull(&self, repo: &str, number: u64) -> Option<&PullFacts> {
        self.pulls
            .iter()
            .find(|p| p.number == number && p.repo.eq_ignore_ascii_case(repo))
    }
}

/// What a check of one rule decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing yet; the note says what it waits for.
    Wait(String),
    /// Run the steps now.
    Fire,
    Expired,
}

/// Checks a waiting rule against what is known. Updates `seen_busy` and the note.
pub fn check(rule: &mut Rule, facts: &Facts, now: u64) -> Outcome {
    if rule.state != State::Waiting {
        return Outcome::Wait(rule.note.clone());
    }
    // A reminder never expires unrung: if the app was closed at its moment, it
    // rings on the first check after and says it was missed.
    if now >= rule.expires && !matches!(rule.trigger, Trigger::At { .. }) {
        return Outcome::Expired;
    }
    let merges = rule.steps.iter().any(|s| matches!(s, Step::Merge { .. }));
    let outcome = match &rule.trigger {
        Trigger::PrChecksPass { repo, number } => match facts.pull(repo, *number) {
            None => {
                Outcome::Wait(t!("palette-rule-wait-pull-loading", number = *number).to_string())
            }
            Some(p) if p.merged => {
                Outcome::Wait(t!("palette-rule-wait-already-merged", number = *number).to_string())
            }
            Some(p) if !p.open => {
                Outcome::Wait(t!("palette-rule-wait-closed", number = *number).to_string())
            }
            Some(p) if p.checks == "failed" => {
                Outcome::Wait(t!("palette-rule-wait-checks-failed").to_string())
            }
            Some(p) if p.checks != "passed" => {
                Outcome::Wait(t!("palette-rule-wait-checks").to_string())
            }
            Some(p) if merges => match merge_blocker(p) {
                Some(why) => Outcome::Wait(why),
                None => Outcome::Fire,
            },
            Some(_) => Outcome::Fire,
        },
        Trigger::PrMerged { number, repo } => match facts.pull(repo, *number) {
            Some(p) if p.merged => Outcome::Fire,
            _ => Outcome::Wait(t!("palette-rule-wait-merge", number = *number).to_string()),
        },
        Trigger::CiFailed {
            project: None,
            branch,
        } => {
            Outcome::Wait(t!("palette-rule-wait-no-project", branch = branch.as_str()).to_string())
        }
        Trigger::CiFailed {
            project: Some(project),
            branch,
        } => {
            let failed = facts
                .failed_runs
                .iter()
                .any(|r| &r.project == project && &r.branch == branch && r.at >= rule.created);
            if failed {
                Outcome::Fire
            } else {
                Outcome::Wait(t!("palette-rule-wait-ci", branch = branch.as_str()).to_string())
            }
        }
        Trigger::SessionFinished { id, .. } => match facts.sessions.iter().find(|(s, _)| s == id) {
            Some((_, true)) => {
                rule.seen_busy = true;
                Outcome::Wait(t!("palette-rule-wait-session-working").to_string())
            }
            Some((_, false)) if rule.seen_busy => Outcome::Fire,
            Some((_, false)) => Outcome::Wait(t!("palette-rule-wait-session-start").to_string()),
            None => Outcome::Wait(t!("palette-rule-wait-session-missing").to_string()),
        },
        Trigger::At { at } if now >= *at => Outcome::Fire,
        Trigger::At { at } => {
            Outcome::Wait(t!("palette-rule-wait-rings", time = clock(*at)).to_string())
        }
    };
    if let Outcome::Wait(note) = &outcome {
        rule.note = note.clone();
    }
    outcome
}

/// Why a pull request can't be merged yet, if it can't.
pub fn merge_blocker(p: &PullFacts) -> Option<String> {
    if p.mergeable == "CONFLICTING" {
        return Some(t!("palette-rule-blocker-conflicts").to_string());
    }
    match p.review.as_str() {
        "REVIEW_REQUIRED" => Some(match p.reviewers.first() {
            Some(who) => t!("palette-rule-blocker-review-from", name = who.as_str()).to_string(),
            None => t!("palette-rule-blocker-review").to_string(),
        }),
        "CHANGES_REQUESTED" => Some(t!("palette-rule-blocker-changes").to_string()),
        _ => None,
    }
}

// ---- sentences -------------------------------------------------------------------------

/// A rule read from a sentence, before the user confirms it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub trigger: Trigger,
    pub steps: Vec<Step>,
    pub hours: u64,
}

impl Draft {
    /// None when a rule can't do what core read: `rules.json` must stay
    /// readable by an older Arakun.
    fn from_core(d: sentence::Draft) -> Option<Self> {
        Some(Draft {
            title: d.title,
            trigger: Trigger::from_core(d.trigger)?,
            steps: d.steps.into_iter().map(Step::from_core).collect(),
            hours: d.hours,
        })
    }
}

impl Trigger {
    fn from_core(t: automation::Trigger) -> Option<Self> {
        Some(match t {
            automation::Trigger::PrChecksPass { repo, number } => {
                Trigger::PrChecksPass { repo, number }
            }
            automation::Trigger::PrMerged { repo, number } => Trigger::PrMerged { repo, number },
            automation::Trigger::CiFailed { branch, project } => {
                Trigger::CiFailed { branch, project }
            }
            automation::Trigger::SessionDone { id, title } => {
                Trigger::SessionFinished { id, title }
            }
            automation::Trigger::At { at } => Trigger::At { at },
            _ => return None,
        })
    }
}

impl Step {
    fn from_core(s: automation::Step) -> Self {
        match s {
            automation::Step::Merge { method } => Step::Merge { method },
            automation::Step::Notify { text } => Step::Notify { text },
            automation::Step::Run { command } => Step::Run { command },
            automation::Step::Agent { prompt, .. } => Step::Agent { prompt },
        }
    }
}

/// [`sentence::parse`], as a rule.
pub fn parse(text: &str, repo: Option<&str>, sessions: &[(String, String)]) -> Option<Draft> {
    sentence::parse(text, repo, sessions).and_then(Draft::from_core)
}

/// [`sentence::parse_reminder`], as a rule.
#[cfg(test)]
pub fn parse_reminder(text: &str, clock: &Clock) -> Option<Draft> {
    sentence::parse_reminder(text, clock).and_then(Draft::from_core)
}

/// [`sentence::from_json`], as a rule.
pub fn from_json(
    v: &Value,
    repo: Option<&str>,
    sessions: &[(String, String)],
) -> Result<Draft, String> {
    sentence::from_json(v, repo, sessions).and_then(|d| {
        Draft::from_core(d).ok_or_else(|| t!("palette-rule-error-not-automation").to_string())
    })
}

/// Where a fired rule's commands and agents run: only the folder saved with
/// it. Another project would run a command meant for this one, so a rule
/// whose folder is gone fails instead of falling back to what is open.
pub fn workdir(rule: &Rule, exists: impl Fn(&Path) -> bool) -> Result<Option<PathBuf>, String> {
    if !rule
        .steps
        .iter()
        .any(|s| matches!(s, Step::Run { .. } | Step::Agent { .. }))
    {
        return Ok(None);
    }
    match &rule.dir {
        Some(d) if exists(d) => Ok(Some(d.clone())),
        Some(d) => {
            Err(t!("palette-rule-folder-gone", folder = d.display().to_string()).to_string())
        }
        None => Err(t!("palette-rule-no-folder").to_string()),
    }
}

/// How long after its moment a reminder that never rang is still kept.
const MISSED_KEPT: u64 = 7 * 86_400;

// ---- the store -------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub items: Vec<Rule>,
    /// The last save failed: what is on disk is older than `items`, and the
    /// next check saves again.
    #[serde(skip)]
    pub unsaved: bool,
}

impl Rules {
    pub fn add(&mut self, d: Draft, dir: Option<PathBuf>, now: u64) -> u64 {
        let expires_at = match d.trigger {
            Trigger::At { at } => Some(at),
            _ => None,
        };
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(Rule {
            id,
            title: d.title,
            trigger: d.trigger,
            steps: d.steps,
            dir,
            created: now,
            // A reminder is kept a week past its moment; it still rings once if
            // the app was closed then (see `check`).
            expires: match expires_at {
                Some(at) => at.max(now) + MISSED_KEPT,
                None => now + d.hours * 3600,
            },
            state: State::Waiting,
            note: String::new(),
            seen_busy: false,
        });
        id
    }

    pub fn cancel(&mut self, id: u64) -> bool {
        match self.items.iter_mut().find(|r| r.id == id) {
            Some(r) if r.state == State::Waiting => {
                r.state = State::Cancelled;
                true
            }
            _ => false,
        }
    }

    /// Ends a running rule from how its steps went: `Done` only when they
    /// all ran, `Failed` with why otherwise.
    pub fn finish(&mut self, id: u64, result: Result<(), String>) -> bool {
        match self.items.iter_mut().find(|r| r.id == id) {
            Some(r) if r.state == State::Running => {
                match result {
                    Ok(()) => r.state = State::Done,
                    Err(why) => {
                        r.note = why.clone();
                        r.state = State::Failed(why);
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub fn waiting(&self) -> impl Iterator<Item = &Rule> {
        self.items.iter().filter(|r| r.state == State::Waiting)
    }

    /// Drops finished rules after a week so the file stays small.
    pub fn tidy(&mut self, now: u64) {
        self.items
            .retain(|r| r.state == State::Waiting || now.saturating_sub(r.expires) < 7 * 86_400);
    }

    pub fn load() -> Self {
        Self::load_from(&file())
    }

    /// Rules this build can't read (a trigger from a newer Arakun) are set
    /// aside: saved over, their record of having run would be lost and they
    /// would run again once the file was restored.
    fn load_from(path: &Path) -> Self {
        let mut rules: Self = crate::stored::load(path).unwrap_or_default();
        rules.interrupted();
        rules
    }

    /// A rule still running when the app last closed may have done only some
    /// of its steps. It is not run again (a command could run twice); it
    /// says it was cut short.
    fn interrupted(&mut self) {
        for r in &mut self.items {
            if r.state == State::Running {
                let why = t!("palette-rule-interrupted").to_string();
                r.note = why.clone();
                r.state = State::Failed(why);
            }
        }
    }

    /// Writes the rules to disk. A rule's state counts only once it is there:
    /// after a restart the file is all that is left.
    pub fn save(&mut self) -> Result<(), String> {
        self.save_with(|bytes| crate::stored::write(&file(), bytes))
    }

    fn save_with(
        &mut self,
        write: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> Result<(), String> {
        let done = serde_json::to_vec_pretty(&*self)
            .map_err(|e| e.to_string())
            .and_then(|bytes| write(&bytes).map_err(|e| e.to_string()));
        self.unsaved = done.is_err();
        done
    }

    /// Saves after `fired` were set Running, and says whether they may run.
    /// A rule runs only once Running is on disk: else the file still says
    /// Waiting, and after a restart it would run again. When the save fails
    /// they go back to Waiting, and the next check tries again.
    pub fn save_fired(&mut self, fired: &[u64]) -> Result<(), String> {
        self.save_fired_with(fired, |bytes| crate::stored::write(&file(), bytes))
    }

    fn save_fired_with(
        &mut self,
        fired: &[u64],
        write: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> Result<(), String> {
        let done = self.save_with(write);
        if done.is_err() {
            for r in &mut self.items {
                if fired.contains(&r.id) && r.state == State::Running {
                    r.state = State::Waiting;
                }
            }
        }
        done
    }
}

fn file() -> PathBuf {
    crate::paths::store(crate::paths::RULES)
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn a_reminder_fires_at_its_moment_and_lasts_until_then() {
        let mut rules = Rules::default();
        let now = 1_768_500_000;
        let d = parse_reminder(
            "remind me in 3 days to renew the domain",
            &Clock::system(now),
        )
        .unwrap();
        let id = rules.add(d, None, now);
        let r = rules.items.iter_mut().find(|r| r.id == id).unwrap();
        assert!(r.expires > now + 3 * 86_400, "it outlives the usual day");
        assert!(matches!(
            check(r, &Facts::default(), now + 1000),
            Outcome::Wait(_)
        ));
        assert_eq!(check(r, &Facts::default(), now + 3 * 86_400), Outcome::Fire);
    }

    #[test]
    fn a_missed_reminder_still_rings_once() {
        let mut rules = Rules::default();
        let now = 1_768_500_000;
        let d = parse_reminder("remind me in 5 min to call Dani", &Clock::system(now)).unwrap();
        let id = rules.add(d, None, now);
        let at = now + 300;
        let r = rules.items.iter_mut().find(|r| r.id == id).unwrap();
        // The app was closed at its moment, and opens again ten days later.
        let late = at + 10 * 86_400;
        assert!(late > r.expires);
        assert_eq!(check(r, &Facts::default(), late), Outcome::Fire);
        // Once it rang it is done, and tidied away a week after.
        r.state = State::Done;
        rules.tidy(late + 7 * 86_400);
        assert!(rules.items.is_empty());
    }

    const REPO: &str = "ArakunAI/arakun";

    fn pr(checks: &str) -> PullFacts {
        PullFacts {
            repo: REPO.into(),
            number: 64,
            checks: checks.into(),
            open: true,
            mergeable: "MERGEABLE".into(),
            review: "APPROVED".into(),
            ..Default::default()
        }
    }

    fn rule(trigger: Trigger, steps: Vec<Step>) -> Rule {
        let mut r = Rules::default();
        r.add(
            Draft {
                title: "t".into(),
                trigger,
                steps,
                hours: 24,
            },
            None,
            1000,
        );
        r.items.remove(0)
    }

    #[test]
    fn checks_pass_fires_only_when_green_and_mergeable() {
        let mut r = rule(
            Trigger::PrChecksPass {
                repo: REPO.into(),
                number: 64,
            },
            vec![Step::Merge {
                method: "squash".into(),
            }],
        );
        let mut facts = Facts::default();
        assert!(matches!(check(&mut r, &facts, 1001), Outcome::Wait(_)));
        facts.pulls.push(pr("running"));
        assert_eq!(
            check(&mut r, &facts, 1001),
            Outcome::Wait("Waiting for checks".into())
        );
        facts.pulls[0].checks = "passed".into();
        facts.pulls[0].review = "REVIEW_REQUIRED".into();
        facts.pulls[0].reviewers = vec!["rikvisser-dev".into()];
        assert_eq!(
            check(&mut r, &facts, 1001),
            Outcome::Wait("Needs rikvisser-dev's approval".into())
        );
        assert_eq!(r.note, "Needs rikvisser-dev's approval");
        facts.pulls[0].review = "APPROVED".into();
        assert_eq!(check(&mut r, &facts, 1001), Outcome::Fire);
    }

    #[test]
    fn a_notify_only_rule_does_not_wait_for_approval() {
        let mut r = rule(
            Trigger::PrChecksPass {
                repo: REPO.into(),
                number: 64,
            },
            vec![Step::Notify { text: "x".into() }],
        );
        let mut facts = Facts::default();
        let mut p = pr("passed");
        p.review = "REVIEW_REQUIRED".into();
        facts.pulls.push(p);
        assert_eq!(check(&mut r, &facts, 1001), Outcome::Fire);
    }

    #[test]
    fn rules_expire() {
        let mut r = rule(
            Trigger::PrMerged {
                repo: REPO.into(),
                number: 1,
            },
            vec![],
        );
        assert_eq!(r.expires, 1000 + 24 * 3600);
        let at = r.expires;
        assert_eq!(check(&mut r, &Facts::default(), at), Outcome::Expired);
    }

    fn failed(project: &str, branch: &str, id: u64, at: u64) -> FailedRun {
        FailedRun {
            project: project.into(),
            branch: branch.into(),
            id,
            at,
        }
    }

    #[test]
    fn ci_failures_count_only_after_the_rule() {
        let mut r = rule(
            Trigger::CiFailed {
                branch: "phone-local".into(),
                project: Some("/work/app".into()),
            },
            vec![],
        );
        let mut facts = Facts::default();
        facts
            .failed_runs
            .push(failed("/work/app", "phone-local", 1, 900));
        assert!(matches!(check(&mut r, &facts, 1001), Outcome::Wait(_)));
        facts
            .failed_runs
            .push(failed("/work/app", "phone-local", 2, 1100));
        assert_eq!(check(&mut r, &facts, 1101), Outcome::Fire);
    }

    #[test]
    fn ci_failures_of_another_project_dont_fire() {
        let mut r = rule(
            Trigger::CiFailed {
                branch: "main".into(),
                project: Some("/work/app".into()),
            },
            vec![Step::Run {
                command: "make deploy".into(),
            }],
        );
        let mut facts = Facts::default();
        facts
            .failed_runs
            .push(failed("/work/other", "main", 1, 1100));
        assert!(matches!(check(&mut r, &facts, 1101), Outcome::Wait(_)));
        // One saved without its project never fires, whatever fails.
        let mut old = r.clone();
        old.trigger = Trigger::CiFailed {
            branch: "main".into(),
            project: None,
        };
        facts.failed_runs.push(failed("/work/app", "main", 2, 1100));
        assert!(matches!(check(&mut old, &facts, 1101), Outcome::Wait(_)));
        assert_eq!(check(&mut r, &facts, 1101), Outcome::Fire);
        // A rule saved before the project was kept still loads.
        let json = r#"{"type":"ci_failed","branch":"main"}"#;
        assert_eq!(
            serde_json::from_str::<Trigger>(json).unwrap(),
            Trigger::CiFailed {
                branch: "main".into(),
                project: None
            }
        );
    }

    #[test]
    fn a_rule_is_done_only_once_its_steps_ran() {
        let mut rules = Rules::default();
        let draft = |n| Draft {
            title: "t".into(),
            trigger: Trigger::PrChecksPass {
                repo: REPO.into(),
                number: n,
            },
            steps: vec![Step::Merge {
                method: "squash".into(),
            }],
            hours: 1,
        };
        let ok = rules.add(draft(1), None, 5);
        let bad = rules.add(draft(2), None, 5);
        let cut = rules.add(draft(3), None, 5);
        // Only a running rule is finished.
        assert!(!rules.finish(ok, Ok(())));
        for r in &mut rules.items {
            r.state = State::Running;
        }
        assert!(rules.finish(ok, Ok(())));
        assert!(rules.finish(bad, Err("Could not merge #2: conflict".into())));
        assert_eq!(rules.items[0].state, State::Done);
        assert_eq!(
            rules.items[1].state,
            State::Failed("Could not merge #2: conflict".into())
        );
        assert!(!rules.finish(ok, Err("late".into())));
        // Still running when the app closed: failed, not run again.
        rules.interrupted();
        assert!(matches!(rules.items[2].state, State::Failed(_)));
        assert_eq!(rules.items[2].id, cut);
        assert_eq!(rules.waiting().count(), 0);
    }

    #[test]
    fn a_rule_runs_only_once_running_is_saved() {
        let mut rules = Rules::default();
        let draft = Draft {
            title: "Reminder".into(),
            trigger: Trigger::At { at: 10 },
            steps: vec![Step::Notify { text: "hi".into() }],
            hours: 0,
        };
        let id = rules.add(draft, None, 5);
        let full = |_: &[u8]| Err(std::io::Error::other("disk full"));
        rules.items[0].state = State::Running;
        assert!(rules.save_fired_with(&[id], full).is_err());
        // Not on disk as Running: back to Waiting, not run, saved again later.
        assert_eq!(rules.items[0].state, State::Waiting);
        assert!(rules.unsaved);
        assert_eq!(
            check(&mut rules.items[0], &Facts::default(), 20),
            Outcome::Fire
        );
        rules.items[0].state = State::Running;
        let mut written = Vec::new();
        assert!(
            rules
                .save_fired_with(&[id], |b| {
                    written = b.to_vec();
                    Ok(())
                })
                .is_ok()
        );
        assert_eq!(rules.items[0].state, State::Running);
        assert!(!rules.unsaved);
        let on_disk: Rules = serde_json::from_slice(&written).unwrap();
        assert_eq!(on_disk.items[0].state, State::Running);
    }

    #[test]
    fn an_unsaved_cancel_still_stops_the_rule_here() {
        let mut rules = Rules::default();
        let draft = Draft {
            title: "Reminder".into(),
            trigger: Trigger::At { at: 10 },
            steps: vec![Step::Notify { text: "hi".into() }],
            hours: 0,
        };
        let id = rules.add(draft, None, 5);
        assert!(rules.cancel(id));
        let full = |_: &[u8]| Err(std::io::Error::other("disk full"));
        assert!(rules.save_with(full).is_err());
        // The person asked to stop it: it never fires in this run, and the
        // next check saves again.
        assert!(rules.unsaved);
        assert_eq!(rules.items[0].state, State::Cancelled);
        assert!(matches!(
            check(&mut rules.items[0], &Facts::default(), 20),
            Outcome::Wait(_)
        ));
        assert_eq!(rules.waiting().count(), 0);
    }

    #[test]
    fn a_session_must_be_seen_working_first() {
        let mut r = rule(
            Trigger::SessionFinished {
                id: "s".into(),
                title: "S".into(),
            },
            vec![],
        );
        let mut facts = Facts {
            sessions: vec![("s".into(), false)],
            ..Default::default()
        };
        assert!(matches!(check(&mut r, &facts, 1001), Outcome::Wait(_)));
        facts.sessions[0].1 = true;
        assert!(matches!(check(&mut r, &facts, 1001), Outcome::Wait(_)));
        facts.sessions[0].1 = false;
        assert_eq!(check(&mut r, &facts, 1001), Outcome::Fire);
    }

    #[test]
    fn cancelled_rules_do_not_fire() {
        let mut rules = Rules::default();
        let id = rules.add(
            parse("tell me when #3 is merged", Some(REPO), &[]).unwrap(),
            None,
            0,
        );
        assert!(rules.cancel(id));
        assert!(!rules.cancel(id));
        assert_eq!(rules.waiting().count(), 0);
    }

    #[test]
    fn sentences_and_the_models_json_read_as_rules() {
        let d = parse(
            "tell me when Tidy up finishes",
            None,
            &[("s".into(), "Tidy up".into())],
        );
        assert_eq!(
            d.unwrap().trigger,
            Trigger::SessionFinished {
                id: "s".into(),
                title: "Tidy up".into()
            }
        );
        let v = json!({
            "understood": true,
            "trigger": {"type": "pr_checks_pass", "number": 64, "branch": "", "session": ""},
            "steps": [{"type": "merge", "text": "rebase"}, {"type": "agent", "text": "Tag it"}],
            "hours": 3
        });
        let d = from_json(&v, Some(REPO), &[]).unwrap();
        assert_eq!(
            d.steps,
            [
                Step::Merge {
                    method: "rebase".into()
                },
                Step::Agent {
                    prompt: "Tag it".into()
                },
            ]
        );
        assert_eq!((d.title.as_str(), d.hours), ("Merge #64 when green", 3));
        assert!(from_json(&v, None, &[]).is_err());
    }

    #[test]
    fn rules_round_trip_through_json() {
        let mut rules = Rules::default();
        rules.add(
            parse(
                "merge #64 when the checks pass and let me know",
                Some(REPO),
                &[],
            )
            .unwrap(),
            Some("/tmp".into()),
            5,
        );
        let back: Rules = serde_json::from_slice(&serde_json::to_vec(&rules).unwrap()).unwrap();
        assert_eq!(back, rules);
    }

    #[test]
    fn a_rule_runs_only_in_its_own_folder() {
        let run = |dir: Option<&str>| {
            let mut r = rule(
                Trigger::CiFailed {
                    branch: "main".into(),
                    project: None,
                },
                vec![Step::Run {
                    command: "make deploy".into(),
                }],
            );
            r.dir = dir.map(PathBuf::from);
            r
        };
        let here = |p: &Path| p == Path::new("/work/app");
        assert_eq!(
            workdir(&run(Some("/work/app")), here),
            Ok(Some(PathBuf::from("/work/app")))
        );
        assert_eq!(
            workdir(&run(Some("/work/gone")), here),
            Err("folder is gone: /work/gone".into())
        );
        assert!(workdir(&run(None), here).is_err());
        let mut agent = run(Some("/work/gone"));
        agent.steps = vec![Step::Agent {
            prompt: "fix it".into(),
        }];
        assert!(workdir(&agent, here).is_err());
        // Merging and telling need no folder.
        let mut notify = run(Some("/work/gone"));
        notify.steps = vec![Step::Notify { text: "hi".into() }];
        assert_eq!(workdir(&notify, here), Ok(None));
    }

    #[test]
    fn rules_from_a_newer_arakun_are_kept() {
        let dir = crate::stored::tests::scratch("rules");
        let path = dir.join("rules.json");
        let newer = r#"{"next_id":2,"items":[{"id":1,"trigger":{"kind":"from-the-future"}}]}"#;
        std::fs::write(&path, newer).unwrap();
        let mut rules = Rules::load_from(&path);
        assert!(rules.items.is_empty());
        rules
            .save_with(|bytes| crate::stored::write(&path, bytes))
            .unwrap();
        assert_eq!(crate::stored::tests::kept(&path).as_deref(), Some(newer));
        let _ = std::fs::remove_dir_all(dir);
    }
}
