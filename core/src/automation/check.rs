//! Decides whether an automation fires, from what the host knows right now.
//! Plain functions: they read no clock, no file and no network.

use super::event::{Event, EventKind};
use super::facts::{ByRun, Checks, Facts, PullFacts};
use super::keys::moment;
use super::memory::Memory;
use super::run::{Cause, Skip};
use super::sentence::clock;
use super::step::Step;
use super::trigger::Trigger;
use super::{Automation, IfMissed, Repeat};
use crate::schedule::{self, Schedule};
use crate::t;

/// A scheduled run missed by at most this long (Arakun was closed, the
/// computer asleep) still happens.
pub const GRACE_SECS: u64 = 3600;

/// What a check of one automation decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Start a run for each, in this order, as far as the limits let them
    /// (`limits::admit`). Never empty.
    Fire(Vec<Firing>),
    /// Nothing yet. The line says what it waits for; empty when only a
    /// person starts it.
    Wait(String),
    /// A run was missed at `at` and won't be made up for: record it.
    Skip { why: Skip, at: u64 },
    /// It ran its one time or waited long enough: it can be turned off.
    Ended,
}

/// One reason to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Firing {
    pub cause: Cause,
    /// What the steps get to know; None for a schedule and a moment.
    pub event: Option<Event>,
}

impl Firing {
    fn schedule() -> Self {
        Self {
            cause: Cause::Schedule,
            event: None,
        }
    }
}

impl From<Event> for Firing {
    fn from(event: Event) -> Self {
        Self {
            cause: event.cause(),
            event: Some(event),
        }
    }
}

/// Checks `a` against what is known at `now`.
///
/// `memory` already holds what fired when this returns, so the same event
/// can't fire twice. Save it before anything runs; when that fails, put the
/// old one back and run nothing: the next check finds the same again.
pub fn check(a: &Automation, memory: &mut Memory, facts: &Facts, now: u64) -> Outcome {
    if !a.on {
        return Outcome::Wait(memory.note.clone());
    }
    if a.repeat == Repeat::Once && !memory.fired.is_empty() {
        return Outcome::Ended;
    }
    // A moment never ends unseen: if Arakun was closed then, the first check
    // after fires or says it was missed.
    if a.ends.is_some_and(|end| now >= end) && !matches!(a.trigger, Trigger::At { .. }) {
        return Outcome::Ended;
    }
    let outcome = match &a.trigger {
        Trigger::ByHand => Outcome::Wait(String::new()),
        Trigger::Schedule(schedule) => on_schedule(a, schedule, memory, now),
        Trigger::At { at } if now >= *at => {
            memory.remember(moment(*at));
            due(a, *at, now.saturating_sub(*at) <= GRACE_SECS)
        }
        Trigger::At { at } => wait(t!("palette-rule-wait-rings", time = clock(*at))),
        trigger if facts.no_github && trigger.needs_github() => wait(t!("automations-wait-github")),
        _ => match happened(a, memory, facts) {
            Err(line) => Outcome::Wait(line),
            Ok(events) => on_events(a, memory, events),
        },
    };
    memory.note = match &outcome {
        Outcome::Wait(line) => line.clone(),
        _ => String::new(),
    };
    outcome
}

fn wait(line: gpui::SharedString) -> Outcome {
    Outcome::Wait(line.to_string())
}

fn on_schedule(a: &Automation, schedule: &Schedule, memory: &mut Memory, now: u64) -> Outcome {
    let from = memory.checked.max(memory.since).max(a.made);
    let Some(first) = schedule.next_after(from) else {
        return Outcome::Wait(String::new());
    };
    if first > now {
        return wait(t!("automations-next", when = schedule::when(first, now)));
    }
    memory.checked = now;
    // Of all the runs since the last check only one is made up for, and only
    // the latest can be recent enough.
    let recent = from.max(now.saturating_sub(GRACE_SECS + 1));
    let in_grace = schedule.next_after(recent).is_some_and(|at| at <= now);
    due(a, first, in_grace)
}

/// The time `at` came. Missed by more than the grace, it fires only when `a`
/// makes up for missed runs, as a reminder does.
fn due(a: &Automation, at: u64, in_grace: bool) -> Outcome {
    if in_grace || a.if_missed == IfMissed::RunOnce {
        Outcome::Fire(vec![Firing::schedule()])
    } else {
        Outcome::Skip {
            why: Skip::ArakunClosed,
            at,
        }
    }
}

/// An event the facts show.
struct Happened {
    event: Event,
    /// Unix seconds; None for a state that counts whenever it began, such as
    /// a pull request that was merged before anyone waited for it.
    at: Option<u64>,
    /// The run that caused it.
    by: Option<ByRun>,
}

/// The events of `a`'s trigger that the facts show, new or not, or what it
/// waits for.
fn happened(a: &Automation, memory: &mut Memory, facts: &Facts) -> Result<Vec<Happened>, String> {
    let state = |event| {
        Ok(vec![Happened {
            event,
            at: None,
            by: None,
        }])
    };
    let events: Vec<Happened> = match &a.trigger {
        Trigger::PrChecksPass { repo, number } => {
            let p = facts.pull(repo, *number);
            let merges = a.steps.iter().any(|s| matches!(s, Step::Merge { .. }));
            return match (p, checks_blocker(p, *number, merges)) {
                (Some(p), None) => state(Event::pull(EventKind::ChecksPass, p)),
                (_, why) => Err(why.unwrap_or_default()),
            };
        }
        Trigger::PrMerged { repo, number } => {
            return match facts.pull(repo, *number) {
                Some(p) if p.merged => state(Event::pull(EventKind::Merged, p)),
                _ => Err(t!("palette-rule-wait-merge", number = *number).to_string()),
            };
        }
        Trigger::SessionDone { id, title } => {
            let Some(s) = facts.sessions.iter().find(|s| &s.id == id) else {
                return Err(t!("palette-rule-wait-session-missing").to_string());
            };
            if s.working {
                memory.seen_working = true;
                return Err(t!("palette-rule-wait-session-working").to_string());
            }
            if !memory.seen_working {
                return Err(t!("palette-rule-wait-session-start").to_string());
            }
            vec![Happened {
                event: Event::session(id, title),
                at: None,
                by: s.by,
            }]
        }
        Trigger::CiFailed {
            project: None,
            branch,
        } => {
            return Err(t!("palette-rule-wait-no-project", branch = branch.as_str()).to_string());
        }
        Trigger::CiFailed {
            project: Some(project),
            branch,
        } => facts
            .failed_runs
            .iter()
            .filter(|r| &r.project == project && &r.branch == branch)
            .map(|r| Happened {
                event: Event::failed_run(r),
                at: Some(r.at),
                by: r.by,
            })
            .collect(),
        Trigger::PrOpened { repo, by_others } => {
            if *by_others && facts.me.is_empty() {
                return Err(t!("automations-wait-github").to_string());
            }
            facts
                .pulls_of(repo)
                .filter(|p| p.open && !(*by_others && facts.is_me(&p.author)))
                .map(|p| Happened {
                    event: Event::pull(EventKind::Opened, p),
                    at: Some(p.opened_at),
                    by: p.by,
                })
                .collect()
        }
        Trigger::ChecksFailOnMine { repo } => {
            if facts.me.is_empty() {
                return Err(t!("automations-wait-github").to_string());
            }
            facts
                .pulls_of(repo)
                .filter(|p| p.open && facts.is_me(&p.author))
                .filter(|p| {
                    p.checks == Checks::Failed
                        && matches!(p.checks_were, Checks::Running | Checks::Passed)
                })
                .map(|p| Happened {
                    event: Event::pull(EventKind::ChecksFail, p),
                    at: Some(p.checks_at),
                    by: p.head_by,
                })
                .collect()
        }
        Trigger::BranchMoves { repo, branch } => facts
            .heads
            .iter()
            .filter(|h| h.is_on(repo, branch.as_deref()))
            .map(|h| Happened {
                event: Event::head(h),
                at: Some(h.moved_at),
                by: h.by,
            })
            .collect(),
        Trigger::ByHand | Trigger::Schedule(_) | Trigger::At { .. } => Vec::new(),
    };
    Ok(events)
}

/// Fires on the events that are new, oldest first.
fn on_events(a: &Automation, memory: &mut Memory, mut events: Vec<Happened>) -> Outcome {
    let since = memory.since.max(a.made).max(1);
    events.sort_by_key(|e| e.at);
    let once = a.repeat == Repeat::Once;
    let mut fire: Vec<Firing> = Vec::new();
    let mut dropped = Vec::new();
    for e in &events {
        if e.at.is_some_and(|at| at < since) || memory.fired_on(&e.event.key) {
            continue;
        }
        let own = e.by.is_some_and(|by| by.automation == a.id);
        if once {
            if !own && fire.is_empty() {
                memory.remember(e.event.key.clone());
                fire.push(e.event.clone().into());
            }
            continue;
        }
        // Its own event is remembered too: who caused it may be forgotten
        // over a restart, and it would fire then.
        dropped.extend(memory.remember(e.event.key.clone()));
        if !own {
            fire.push(e.event.clone().into());
        }
    }
    // An event the facts still show would fire again once its key is gone,
    // so nothing up to it counts any more.
    for e in events.iter().filter(|e| dropped.contains(&e.event.key)) {
        memory.since = memory.since.max(e.at.unwrap_or(0) + 1);
    }
    if fire.is_empty() {
        return Outcome::Wait(waits_for(&a.trigger));
    }
    Outcome::Fire(fire)
}

/// The line of a trigger whose event did not come yet.
fn waits_for(trigger: &Trigger) -> String {
    match trigger {
        Trigger::CiFailed { branch, .. } => {
            t!("palette-rule-wait-ci", branch = branch.as_str())
        }
        Trigger::PrOpened { .. } => t!("automations-wait-opened"),
        Trigger::ChecksFailOnMine { .. } => t!("automations-wait-checks-fail"),
        Trigger::BranchMoves {
            branch: Some(branch),
            ..
        } => t!("automations-wait-branch", branch = branch.as_str()),
        Trigger::BranchMoves { .. } => t!("automations-wait-default-branch"),
        _ => return String::new(),
    }
    .to_string()
}

/// Why the checks of pull request `number` don't count as passed yet, or
/// with `merges` why it can't be merged.
fn checks_blocker(p: Option<&PullFacts>, number: u64, merges: bool) -> Option<String> {
    let Some(p) = p else {
        return Some(t!("palette-rule-wait-pull-loading", number = number).to_string());
    };
    if p.merged {
        return Some(t!("palette-rule-wait-already-merged", number = number).to_string());
    }
    if !p.open {
        return Some(t!("palette-rule-wait-closed", number = number).to_string());
    }
    match p.checks {
        Checks::Failed => Some(t!("palette-rule-wait-checks-failed").to_string()),
        Checks::Running | Checks::Unknown => Some(t!("palette-rule-wait-checks").to_string()),
        Checks::Passed if merges => merge_blocker(p),
        Checks::Passed => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::KEYS_KEPT;
    use crate::automation::facts::{BranchHead, FailedRun, SessionFacts};

    const REPO: &str = "ArakunAI/arakun";
    const PROJECT: &str = "/work/app";
    /// Every automation here has this id and was made at `MADE`.
    const ID: u64 = 7;
    const MADE: u64 = 1_767_600_000;

    fn automation(trigger: Trigger) -> Automation {
        Automation {
            id: ID,
            name: "Test".into(),
            repeat: trigger.default_repeat(),
            trigger,
            steps: vec![Step::Notify { text: "x".into() }],
            made: MADE,
            ..Default::default()
        }
    }

    fn checks_pass() -> Trigger {
        Trigger::PrChecksPass {
            repo: REPO.into(),
            number: 64,
        }
    }

    fn opened(by_others: bool) -> Trigger {
        Trigger::PrOpened {
            repo: REPO.into(),
            by_others,
        }
    }

    fn ci_failed() -> Trigger {
        Trigger::CiFailed {
            branch: "main".into(),
            project: Some(PROJECT.into()),
        }
    }

    fn memory() -> Memory {
        Memory::made(MADE)
    }

    /// An open pull request someone else opened, with nothing against a merge.
    fn pull(number: u64, checks: Checks) -> PullFacts {
        PullFacts {
            repo: REPO.into(),
            number,
            checks,
            open: true,
            author: "dani".into(),
            opened_at: MADE + 10,
            head: format!("sha{number}"),
            mergeable: "MERGEABLE".into(),
            review: "APPROVED".into(),
            ..Default::default()
        }
    }

    fn facts(pulls: Vec<PullFacts>) -> Facts {
        Facts {
            me: "Rik".into(),
            pulls,
            ..Default::default()
        }
    }

    fn failed(id: u64, at: u64) -> FailedRun {
        FailedRun {
            project: PROJECT.into(),
            branch: "main".into(),
            id,
            at,
            ..Default::default()
        }
    }

    fn own() -> Option<ByRun> {
        Some(ByRun {
            run: 31,
            automation: ID,
        })
    }

    /// The keys of the events it fired on, or the outcome it had instead.
    fn keys(outcome: Outcome) -> Result<Vec<String>, Outcome> {
        let Outcome::Fire(fired) = outcome else {
            return Err(outcome);
        };
        Ok(fired
            .into_iter()
            .map(|f| match f.cause {
                // It may have the commit after the event's own key.
                Cause::Event { key, .. } => {
                    let own = f.event.unwrap().key;
                    assert!(key.starts_with(&own), "{key}");
                    own
                }
                cause => panic!("{cause:?}"),
            })
            .collect())
    }

    fn waits(line: &str) -> Outcome {
        Outcome::Wait(line.into())
    }

    fn by_schedule() -> Outcome {
        Outcome::Fire(vec![Firing {
            cause: Cause::Schedule,
            event: None,
        }])
    }

    // ---- what the palette's rules do ----

    #[test]
    fn checks_pass_fires_only_when_green_and_mergeable() {
        let mut a = automation(checks_pass());
        a.steps = vec![Step::Merge {
            method: "squash".into(),
        }];
        let (mut m, mut f) = (memory(), facts(vec![]));
        assert_eq!(
            check(&a, &mut m, &f, MADE),
            waits("Waiting for #64 to load")
        );
        f.pulls.push(pull(64, Checks::Running));
        assert_eq!(check(&a, &mut m, &f, MADE), waits("Waiting for checks"));
        f.pulls[0].checks = Checks::Failed;
        assert_eq!(check(&a, &mut m, &f, MADE), waits("Checks failed"));
        f.pulls[0].checks = Checks::Passed;
        f.pulls[0].review = "REVIEW_REQUIRED".into();
        f.pulls[0].reviewers = vec!["rikvisser-dev".into()];
        assert_eq!(
            check(&a, &mut m, &f, MADE),
            waits("Needs rikvisser-dev's approval")
        );
        assert_eq!(m.note, "Needs rikvisser-dev's approval");
        f.pulls[0].review = "APPROVED".into();
        let fired = check(&a, &mut m, &f, MADE);
        let Outcome::Fire(firings) = &fired else {
            panic!("{fired:?}");
        };
        // The merge takes the commit whose checks passed.
        assert_eq!(firings[0].event.as_ref().unwrap().sha, "sha64");
        assert_eq!(m.note, "");
    }

    #[test]
    fn without_github_its_triggers_wait_and_say_so() {
        let mut f = facts(vec![pull(64, Checks::Passed)]);
        f.no_github = true;
        let mut m = memory();
        for trigger in [checks_pass(), opened(false), ci_failed()] {
            let a = automation(trigger);
            assert_eq!(check(&a, &mut m, &f, MADE + 60), waits("Needs GitHub"));
        }
        assert_eq!(m.note, "Needs GitHub");
        // What it saw meanwhile still counts once GitHub is back.
        f.no_github = false;
        assert_eq!(
            keys(check(&automation(opened(true)), &mut m, &f, MADE + 120)),
            Ok(vec!["pull:arakunai/arakun#64:opened".into()])
        );
    }

    #[test]
    fn a_pull_request_that_is_over_has_no_checks_to_wait_for() {
        let a = automation(checks_pass());
        let mut f = facts(vec![pull(64, Checks::Passed)]);
        f.pulls[0].open = false;
        assert_eq!(check(&a, &mut memory(), &f, MADE), waits("#64 is closed"));
        f.pulls[0].merged = true;
        assert_eq!(
            check(&a, &mut memory(), &f, MADE),
            waits("#64 is already merged")
        );
    }

    #[test]
    fn what_stands_in_the_way_of_a_merge() {
        let mut p = pull(64, Checks::Passed);
        assert_eq!(merge_blocker(&p), None);
        p.review = "CHANGES_REQUESTED".into();
        assert_eq!(merge_blocker(&p).as_deref(), Some("Changes were requested"));
        p.review = "REVIEW_REQUIRED".into();
        assert_eq!(merge_blocker(&p).as_deref(), Some("Needs an approval"));
        p.mergeable = "CONFLICTING".into();
        assert_eq!(
            merge_blocker(&p).as_deref(),
            Some("Conflicts with the base branch")
        );
    }

    #[test]
    fn without_a_merge_it_does_not_wait_for_approval() {
        let mut p = pull(64, Checks::Passed);
        p.review = "REVIEW_REQUIRED".into();
        assert_eq!(
            keys(check(
                &automation(checks_pass()),
                &mut memory(),
                &facts(vec![p]),
                MADE
            )),
            Ok(vec!["pull:arakunai/arakun#64:checks-pass".into()])
        );
    }

    #[test]
    fn a_merge_is_waited_for() {
        let a = automation(Trigger::PrMerged {
            repo: "arakunai/Arakun".into(),
            number: 64,
        });
        let (mut m, mut f) = (memory(), facts(vec![pull(64, Checks::Passed)]));
        assert_eq!(
            check(&a, &mut m, &f, MADE),
            waits("Waiting for #64 to merge")
        );
        f.pulls[0].merged = true;
        f.pulls[0].open = false;
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE)),
            Ok(vec!["pull:arakunai/arakun#64:merged".into()])
        );
        assert_eq!(check(&a, &mut m, &f, MADE), Outcome::Ended);
    }

    #[test]
    fn it_stops_waiting_when_it_ends() {
        let mut a = automation(checks_pass());
        a.ends = Some(MADE + 100);
        let f = facts(vec![pull(64, Checks::Running)]);
        assert!(matches!(
            check(&a, &mut memory(), &f, MADE + 99),
            Outcome::Wait(_)
        ));
        assert_eq!(check(&a, &mut memory(), &f, MADE + 100), Outcome::Ended);
    }

    #[test]
    fn a_session_must_be_seen_working_first() {
        let a = automation(Trigger::SessionDone {
            id: "s".into(),
            title: "Tidy".into(),
        });
        let (mut m, mut f) = (memory(), facts(vec![]));
        assert_eq!(check(&a, &mut m, &f, MADE), waits("Session not found"));
        f.sessions.push(SessionFacts {
            id: "s".into(),
            ..Default::default()
        });
        assert_eq!(
            check(&a, &mut m, &f, MADE),
            waits("Waiting for the session to start")
        );
        f.sessions[0].working = true;
        assert_eq!(check(&a, &mut m, &f, MADE), waits("Session is working"));
        f.sessions[0].working = false;
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE)),
            Ok(vec!["session:s:done".into()])
        );
    }

    #[test]
    fn a_moment_rings_once_even_long_after() {
        let mut a = automation(Trigger::At { at: MADE + 300 });
        a.if_missed = IfMissed::RunOnce;
        a.ends = Some(MADE + 600);
        let (mut m, f) = (memory(), Facts::default());
        assert!(matches!(
            check(&a, &mut m, &f, MADE + 299),
            Outcome::Wait(line) if line.starts_with("Rings at ")
        ));
        // Closed at its moment and for ten days after.
        let late = MADE + 10 * 86_400;
        assert_eq!(check(&a, &mut m, &f, late), by_schedule());
        assert_eq!(check(&a, &mut m, &f, late), Outcome::Ended);
    }

    #[test]
    fn a_moment_missed_by_over_an_hour_is_skipped_unless_asked() {
        let at = MADE + 300;
        let a = automation(Trigger::At { at });
        let f = Facts::default();
        assert_eq!(check(&a, &mut memory(), &f, at + GRACE_SECS), by_schedule());
        let mut m = memory();
        let late = at + GRACE_SECS + 1;
        assert_eq!(
            check(&a, &mut m, &f, late),
            Outcome::Skip {
                why: Skip::ArakunClosed,
                at
            }
        );
        assert_eq!(check(&a, &mut m, &f, late), Outcome::Ended);
    }

    #[test]
    fn a_moment_that_passed_before_it_was_confirmed_still_rings() {
        let a = automation(Trigger::At { at: MADE - 60 });
        assert_eq!(
            check(&a, &mut memory(), &Facts::default(), MADE),
            by_schedule()
        );
    }

    #[test]
    fn ci_failures_of_another_project_or_from_before_dont_fire() {
        let mut a = automation(ci_failed());
        let (mut m, mut f) = (memory(), facts(vec![]));
        f.failed_runs.push(failed(1, MADE - 1));
        f.failed_runs.push(FailedRun {
            project: "/work/other".into(),
            ..failed(2, MADE + 1)
        });
        f.failed_runs.push(FailedRun {
            branch: "develop".into(),
            ..failed(3, MADE + 1)
        });
        // Its time is not known.
        f.failed_runs.push(failed(4, 0));
        assert_eq!(
            check(&a, &mut m, &f, MADE + 2),
            waits("Watching CI on main")
        );
        f.failed_runs.push(failed(5, MADE + 1));
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE + 2)),
            Ok(vec!["run:5".into()])
        );
        // One saved without its project never fires.
        a.trigger = Trigger::CiFailed {
            branch: "main".into(),
            project: None,
        };
        assert!(matches!(
            check(&a, &mut memory(), &f, MADE + 2),
            Outcome::Wait(_)
        ));
    }

    // ---- once, every time, on and off ----

    #[test]
    fn it_fires_once_per_event_oldest_first() {
        let a = automation(ci_failed());
        let (mut m, mut f) = (memory(), facts(vec![]));
        f.failed_runs = vec![failed(9, MADE + 9), failed(8, MADE + 8)];
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE + 10)),
            Ok(vec!["run:8".into(), "run:9".into()])
        );
        assert!(matches!(check(&a, &mut m, &f, MADE + 20), Outcome::Wait(_)));
        // Saved and read again it still knows.
        let json = serde_json::to_string(&m).unwrap();
        let mut m: Memory = serde_json::from_str(&json).unwrap();
        f.failed_runs.push(failed(10, MADE + 21));
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE + 30)),
            Ok(vec!["run:10".into()])
        );
    }

    #[test]
    fn once_takes_one_event_and_ends() {
        let mut a = automation(ci_failed());
        a.repeat = Repeat::Once;
        let (mut m, mut f) = (memory(), facts(vec![]));
        f.failed_runs = vec![failed(8, MADE + 8), failed(9, MADE + 9)];
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE + 10)),
            Ok(vec!["run:8".into()])
        );
        assert_eq!(check(&a, &mut m, &f, MADE + 10), Outcome::Ended);
    }

    #[test]
    fn turned_on_again_it_never_replays_what_it_missed() {
        let mut a = automation(ci_failed());
        let (mut m, mut f) = (memory(), facts(vec![]));
        a.on = false;
        f.failed_runs.push(failed(8, MADE + 8));
        assert_eq!(check(&a, &mut m, &f, MADE + 10), waits(""));
        a.on = true;
        m.turned_on(&a.trigger, MADE + 20);
        assert!(matches!(check(&a, &mut m, &f, MADE + 21), Outcome::Wait(_)));
        f.failed_runs.push(failed(9, MADE + 22));
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE + 23)),
            Ok(vec!["run:9".into()])
        );
    }

    #[test]
    fn a_key_it_had_to_forget_never_fires_again() {
        let a = automation(opened(true));
        let more = KEYS_KEPT as u64 + 50;
        let pulls = (1..=more)
            .map(|n| PullFacts {
                opened_at: MADE + n,
                ..pull(n, Checks::Unknown)
            })
            .collect();
        let (mut m, f) = (memory(), facts(pulls));
        let fired = keys(check(&a, &mut m, &f, MADE + 1000)).unwrap();
        assert_eq!(fired.len() as u64, more);
        assert_eq!(m.fired.len(), KEYS_KEPT);
        assert!(matches!(
            check(&a, &mut m, &f, MADE + 1001),
            Outcome::Wait(_)
        ));
    }

    // ---- the triggers that repeat ----

    #[test]
    fn a_pull_request_someone_else_opens() {
        let a = automation(opened(true));
        let (mut m, mut f) = (memory(), facts(vec![]));
        assert_eq!(
            check(&a, &mut m, &f, MADE),
            waits("Waiting for a new pull request")
        );
        let old = PullFacts {
            opened_at: MADE - 1,
            ..pull(1, Checks::Unknown)
        };
        let mine = PullFacts {
            author: "rik".into(),
            ..pull(2, Checks::Unknown)
        };
        let elsewhere = PullFacts {
            repo: "ArakunAI/other".into(),
            ..pull(3, Checks::Unknown)
        };
        let closed = PullFacts {
            open: false,
            ..pull(4, Checks::Unknown)
        };
        f.pulls = vec![old, mine, elsewhere, closed, pull(5, Checks::Unknown)];
        assert_eq!(
            keys(check(&a, &mut m, &f, MADE + 20)),
            Ok(vec!["pull:arakunai/arakun#5:opened".into()])
        );
        // "By anyone" counts yours too.
        assert_eq!(
            keys(check(
                &automation(opened(false)),
                &mut memory(),
                &f,
                MADE + 20
            ))
            .unwrap()
            .len(),
            2
        );
    }

    #[test]
    fn signed_out_nobody_is_someone_else() {
        let mut f = facts(vec![pull(5, Checks::Failed)]);
        f.me.clear();
        for trigger in [
            opened(true),
            Trigger::ChecksFailOnMine { repo: REPO.into() },
        ] {
            assert_eq!(
                check(&automation(trigger), &mut memory(), &f, MADE + 20),
                waits("Needs GitHub")
            );
        }
    }

    #[test]
    fn checks_that_go_to_failed_on_a_pull_request_of_yours() {
        let a = automation(Trigger::ChecksFailOnMine { repo: REPO.into() });
        let mut m = memory();
        let read = |number, checks, head: &str| PullFacts {
            author: "rik".into(),
            head: head.into(),
            ..pull(number, checks)
        };
        // Failed when first read: it did not go to failed while watched.
        let first = read(64, Checks::Failed, "a").after(None, MADE + 1);
        assert_eq!(
            check(&a, &mut m, &facts(vec![first.clone()]), MADE + 1),
            waits("Watching checks on your pull requests")
        );
        let running = read(64, Checks::Running, "b").after(Some(&first), MADE + 2);
        assert!(matches!(
            check(&a, &mut m, &facts(vec![running.clone()]), MADE + 2),
            Outcome::Wait(_)
        ));
        let failed = read(64, Checks::Failed, "b").after(Some(&running), MADE + 3);
        assert_eq!(
            keys(check(&a, &mut m, &facts(vec![failed.clone()]), MADE + 3)),
            Ok(vec!["pull:arakunai/arakun#64:checks-fail:b".into()])
        );
        let still = read(64, Checks::Failed, "b").after(Some(&failed), MADE + 4);
        assert!(matches!(
            check(&a, &mut m, &facts(vec![still.clone()]), MADE + 4),
            Outcome::Wait(_)
        ));
        let next = read(64, Checks::Failed, "c").after(Some(&still), MADE + 5);
        assert_eq!(
            keys(check(&a, &mut m, &facts(vec![next.clone()]), MADE + 5)),
            Ok(vec!["pull:arakunai/arakun#64:checks-fail:c".into()])
        );
        // Someone else's is theirs to fix.
        let theirs = PullFacts {
            author: "dani".into(),
            ..next
        };
        assert!(matches!(
            check(&a, &mut memory(), &facts(vec![theirs]), MADE + 5),
            Outcome::Wait(_)
        ));
    }

    #[test]
    fn a_branch_that_gets_new_commits() {
        let on = |branch: Option<&str>| {
            automation(Trigger::BranchMoves {
                repo: REPO.into(),
                branch: branch.map(Into::into),
            })
        };
        let head = |branch: &str, is_default, sha: &str, moved_at| BranchHead {
            repo: REPO.into(),
            branch: branch.into(),
            is_default,
            sha: sha.into(),
            moved_at,
            by: None,
        };
        let mut f = facts(vec![]);
        // Only read once: nothing moved.
        f.heads = vec![head("main", true, "a", 0), head("release", false, "r", 0)];
        let mut m = memory();
        assert_eq!(
            check(&on(None), &mut m, &f, MADE + 1),
            waits("Waiting for new commits on the default branch")
        );
        assert_eq!(
            check(&on(Some("release")), &mut memory(), &f, MADE + 1),
            waits("Waiting for new commits on release")
        );
        f.heads = vec![
            head("main", true, "b", MADE + 2),
            head("release", false, "s", MADE + 2),
        ];
        assert_eq!(
            keys(check(&on(None), &mut m, &f, MADE + 2)),
            Ok(vec!["head:b".into()])
        );
        assert_eq!(
            keys(check(&on(Some("release")), &mut memory(), &f, MADE + 2)),
            Ok(vec!["head:s".into()])
        );
    }

    #[test]
    fn what_its_own_run_caused_does_not_fire_it() {
        let mut f = facts(vec![
            PullFacts {
                by: own(),
                ..pull(5, Checks::Unknown)
            },
            PullFacts {
                author: "rik".into(),
                checks: Checks::Failed,
                checks_were: Checks::Running,
                checks_at: MADE + 5,
                head_by: own(),
                ..pull(6, Checks::Unknown)
            },
        ]);
        f.heads = vec![BranchHead {
            repo: REPO.into(),
            branch: "main".into(),
            is_default: true,
            sha: "b".into(),
            moved_at: MADE + 5,
            by: own(),
        }];
        f.failed_runs = vec![FailedRun {
            by: own(),
            ..failed(9, MADE + 5)
        }];
        f.sessions = vec![SessionFacts {
            id: "s".into(),
            working: false,
            by: own(),
        }];
        for trigger in [
            opened(true),
            Trigger::ChecksFailOnMine { repo: REPO.into() },
            Trigger::BranchMoves {
                repo: REPO.into(),
                branch: None,
            },
            ci_failed(),
            Trigger::SessionDone {
                id: "s".into(),
                title: String::new(),
            },
        ] {
            let seen = Memory {
                seen_working: true,
                ..memory()
            };
            let mut a = automation(trigger);
            let mut m = seen.clone();
            assert!(
                matches!(check(&a, &mut m, &f, MADE + 6), Outcome::Wait(_)),
                "{:?}",
                a.trigger
            );
            // Another automation's run is no loop.
            a.id = ID + 1;
            assert!(
                matches!(check(&a, &mut seen.clone(), &f, MADE + 6), Outcome::Fire(_)),
                "{:?}",
                a.trigger
            );
        }
    }

    #[test]
    fn its_own_event_stays_its_own_when_the_host_forgets_who_caused_it() {
        let a = automation(opened(true));
        let (mut m, mut f) = (memory(), facts(vec![pull(5, Checks::Unknown)]));
        f.pulls[0].by = own();
        check(&a, &mut m, &f, MADE + 20);
        f.pulls[0].by = None;
        assert!(matches!(check(&a, &mut m, &f, MADE + 21), Outcome::Wait(_)));
    }

    // ---- schedules ----

    /// Every day at the time of day of `MADE + 2 h`, on this computer's clock.
    fn daily() -> (Automation, u64) {
        let at = MADE + 7200 - MADE % 60;
        let l = schedule::local(at).unwrap();
        let a = automation(Trigger::Schedule(Schedule::Daily {
            hour: l.hour as u8,
            minute: l.minute as u8,
        }));
        (a, at)
    }

    #[test]
    fn a_schedule_fires_at_its_time_and_waits_for_the_next() {
        let (a, at) = daily();
        let (mut m, f) = (memory(), Facts::default());
        assert!(matches!(
            check(&a, &mut m, &f, at - 1),
            Outcome::Wait(line) if line.starts_with("next ")
        ));
        assert_eq!(check(&a, &mut m, &f, at + 15), by_schedule());
        assert_eq!(m.checked, at + 15);
        assert!(matches!(check(&a, &mut m, &f, at + 30), Outcome::Wait(_)));
    }

    #[test]
    fn a_run_missed_by_an_hour_still_happens() {
        let (a, at) = daily();
        let f = Facts::default();
        assert_eq!(check(&a, &mut memory(), &f, at + GRACE_SECS), by_schedule());
        let mut m = memory();
        assert_eq!(
            check(&a, &mut m, &f, at + GRACE_SECS + 1),
            Outcome::Skip {
                why: Skip::ArakunClosed,
                at
            }
        );
        // Told once.
        assert!(matches!(
            check(&a, &mut m, &f, at + GRACE_SECS + 2),
            Outcome::Wait(_)
        ));
    }

    #[test]
    fn missed_runs_are_made_up_for_once_when_asked() {
        let (mut a, at) = daily();
        a.if_missed = IfMissed::RunOnce;
        let (mut m, f) = (memory(), Facts::default());
        let days_later = at + 3 * 86_400 + 2 * GRACE_SECS;
        assert_eq!(check(&a, &mut m, &f, days_later), by_schedule());
        assert!(matches!(
            check(&a, &mut m, &f, days_later + 20),
            Outcome::Wait(_)
        ));
    }

    #[test]
    fn after_days_closed_a_run_due_just_now_happens() {
        let a = automation(Trigger::Schedule(Schedule::Minutes { count: 30 }));
        assert_eq!(
            check(&a, &mut memory(), &Facts::default(), MADE + 3 * 86_400),
            by_schedule()
        );
    }

    #[test]
    fn by_hand_nothing_fires() {
        for trigger in [Trigger::ByHand, Trigger::Schedule(Schedule::Manual)] {
            assert_eq!(
                check(
                    &automation(trigger),
                    &mut memory(),
                    &Facts::default(),
                    MADE + 86_400
                ),
                waits("")
            );
        }
    }
}
