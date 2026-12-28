//! What the Automations tab says about each automation: its place in the
//! list, the most pressing thing about it, and how its runs went.

use std::path::{Path, PathBuf};

use crate::automation::{Cause, Entry, Run, RunState, RunsIn, StepState, Trigger};
use crate::schedule;
use crate::t;

use super::ProjectInfo;

/// An automation in the list, with what its runs say about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub entry: Entry,
    pub run: Pressing,
    /// When it last ran, in unix seconds; skipped runs don't count.
    pub last: Option<u64>,
}

/// What its runs need you to know first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pressing {
    #[default]
    Nothing,
    WaitingOnYou,
    Running,
    Queued,
    Failed,
}

impl Row {
    /// `history` is its runs, newest first.
    pub fn new<'a>(entry: &Entry, history: impl Iterator<Item = &'a Run>) -> Self {
        let mut run = Pressing::Nothing;
        let mut last = None;
        for r in history {
            let now = match &r.state {
                RunState::Skipped(_) => continue,
                RunState::WaitingOnYou => Pressing::WaitingOnYou,
                RunState::Running => Pressing::Running,
                RunState::Queued => Pressing::Queued,
                // Only the last run's failure counts: one that worked since
                // settles it.
                RunState::Failed(_) if last.is_none() => Pressing::Failed,
                RunState::Failed(_) | RunState::Done | RunState::Stopped => Pressing::Nothing,
            };
            last = last.or(Some(r.started));
            if now.rank() > run.rank() {
                run = now;
            }
        }
        Self {
            entry: entry.clone(),
            run,
            last,
        }
    }

    pub fn id(&self) -> u64 {
        self.entry.automation.id
    }

    pub fn on(&self) -> bool {
        self.entry.automation.on
    }

    /// The end of its row.
    pub fn end(&self, github: bool, now: u64) -> End {
        let a = &self.entry.automation;
        match self.run {
            Pressing::WaitingOnYou => return End::WaitingOnYou,
            Pressing::Running => return End::Running,
            Pressing::Queued => return End::Queued,
            Pressing::Failed => return End::Failed,
            Pressing::Nothing => {}
        }
        if !a.on {
            End::Off
        } else if !github && needs_github(&a.trigger) {
            End::NeedsGitHub
        } else if let Some(at) = next(&self.entry, now) {
            End::Next(at)
        } else if let Some(at) = a.ends {
            End::Ends(at)
        } else {
            self.last.map_or(End::Nothing, End::Last)
        }
    }
}

impl Pressing {
    fn rank(self) -> u8 {
        match self {
            Self::Nothing => 0,
            Self::Failed => 1,
            Self::Queued => 2,
            Self::Running => 3,
            Self::WaitingOnYou => 4,
        }
    }
}

/// When it runs next. After a start the engine still has to note the times that
/// passed while Arakun was closed; the person sees the one to come.
pub fn next(entry: &Entry, now: u64) -> Option<u64> {
    let at = entry.next()?;
    match &entry.automation.trigger {
        Trigger::Schedule(s) if at < now => s.next_after(now),
        _ => Some(at),
    }
}

/// The word at the end of a row. Times are unix seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    WaitingOnYou,
    Running,
    Queued,
    Failed,
    Off,
    NeedsGitHub,
    Next(u64),
    Ends(u64),
    Last(u64),
    Nothing,
}

impl End {
    pub fn describe(self, now: u64) -> String {
        match self {
            Self::WaitingOnYou => t!("automations-run-waits"),
            Self::Running => t!("automations-rule-running"),
            Self::Queued => t!("automations-run-queued"),
            Self::Failed => t!("automations-end-failed"),
            Self::Off => t!("automations-end-off"),
            Self::NeedsGitHub => t!("automations-wait-github"),
            Self::Next(at) => t!("automations-next", when = schedule::when(at, now)),
            Self::Ends(at) => t!("automations-end-ends", when = schedule::when(at, now)),
            Self::Last(at) => t!("automations-last", when = schedule::when(at, now)),
            Self::Nothing => return String::new(),
        }
        .to_string()
    }
}

/// Whether only GitHub can say that `trigger` happened.
pub fn needs_github(trigger: &Trigger) -> bool {
    match trigger {
        Trigger::PrChecksPass { .. }
        | Trigger::PrMerged { .. }
        | Trigger::CiFailed { .. }
        | Trigger::PrOpened { .. }
        | Trigger::ChecksFailOnMine { .. }
        | Trigger::BranchMoves { .. } => true,
        Trigger::ByHand
        | Trigger::Schedule(_)
        | Trigger::At { .. }
        | Trigger::SessionDone { .. } => false,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    On,
    Failed,
}

impl Filter {
    pub const EACH: [Self; 3] = [Self::All, Self::On, Self::Failed];

    pub fn keeps(self, row: &Row) -> bool {
        match self {
            Self::All => true,
            Self::On => row.on(),
            Self::Failed => row.run == Pressing::Failed,
        }
    }

    pub fn count(self, rows: &[Row]) -> usize {
        rows.iter().filter(|r| self.keeps(r)).count()
    }
}

/// The automations of one project. Those of no project, such as reminders,
/// come last.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub project: Option<PathBuf>,
    pub name: String,
    /// Where its rows are in the list the groups were made from.
    pub rows: Vec<usize>,
}

/// `rows` that `filter` keeps under their projects, in the projects' order.
/// One whose project is not open any more is named by its folder.
pub fn groups(rows: &[Row], filter: Filter, projects: &[ProjectInfo]) -> Vec<Group> {
    let mut out: Vec<Group> = projects
        .iter()
        .map(|p| Group {
            project: Some(p.path.clone()),
            name: p.name.to_string(),
            rows: Vec::new(),
        })
        .collect();
    let mut none = Vec::new();
    for (i, row) in rows.iter().enumerate().filter(|(_, r)| filter.keeps(r)) {
        let Some(path) = &row.entry.automation.project else {
            none.push(i);
            continue;
        };
        match out.iter_mut().find(|g| g.project.as_ref() == Some(path)) {
            Some(group) => group.rows.push(i),
            None => out.push(Group {
                project: Some(path.clone()),
                name: folder_name(path),
                rows: vec![i],
            }),
        }
    }
    if !none.is_empty() {
        out.push(Group {
            project: None,
            name: t!("automations-no-project").to_string(),
            rows: none,
        });
    }
    out.retain(|g| !g.rows.is_empty());
    out
}

pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display(), |n| Path::new(n).display())
        .to_string()
}

/// Whether the environment it runs in was deleted.
pub fn environment_gone(runs_in: &RunsIn, project: Option<&ProjectInfo>) -> bool {
    match (runs_in, project) {
        (RunsIn::Environment(path), Some(p)) => !p.envs.iter().any(|e| &e.path == path),
        _ => false,
    }
}

/// The word of a run's state in History.
pub fn state_word(state: &RunState) -> String {
    match state {
        RunState::Queued => t!("automations-state-queued"),
        RunState::Running => t!("automations-state-running"),
        RunState::WaitingOnYou => t!("automations-state-waits"),
        RunState::Done => t!("automations-state-done"),
        RunState::Failed(_) => t!("automations-state-failed"),
        RunState::Skipped(_) => t!("automations-state-skipped"),
        RunState::Stopped => t!("automations-state-stopped"),
    }
    .to_string()
}

/// The trigger after the word WHEN, which its own sentence starts with.
pub fn after_when(trigger: &Trigger) -> String {
    match trigger {
        Trigger::ByHand | Trigger::Schedule(_) | Trigger::At { .. } => return trigger.describe(),
        Trigger::PrChecksPass { number, .. } => t!("automations-on-checks-pass", number = *number),
        Trigger::PrMerged { number, .. } => t!("automations-on-merged", number = *number),
        Trigger::SessionDone { title, .. } => {
            t!("automations-on-session", title = title.as_str())
        }
        Trigger::CiFailed { branch, .. } => {
            t!("automations-on-ci-failed", branch = branch.as_str())
        }
        Trigger::PrOpened {
            by_others: true, ..
        } => t!("automations-on-opened-by-others"),
        Trigger::PrOpened { .. } => t!("automations-happens-opened"),
        Trigger::ChecksFailOnMine { .. } => t!("automations-on-checks-fail"),
        Trigger::BranchMoves {
            branch: Some(branch),
            ..
        } => t!("automations-on-branch", branch = branch.as_str()),
        Trigger::BranchMoves { .. } => t!("automations-on-default-branch"),
    }
    .to_string()
}

/// What started a run, and for a skipped one why it was.
pub fn cause_line(run: &Run) -> String {
    let cause = match &run.cause {
        Cause::Schedule => t!("automations-cause-schedule").to_string(),
        Cause::ByHand => t!("automations-cause-by-hand").to_string(),
        Cause::Command { .. } => t!("automations-cause-command").to_string(),
        Cause::Event { line, .. } => line.clone(),
    };
    match &run.state {
        RunState::Skipped(why) if cause.is_empty() => why.describe(),
        RunState::Skipped(why) => t!(
            "automations-cause-skipped",
            cause = cause,
            why = why.describe()
        )
        .to_string(),
        _ => cause,
    }
}

/// Why a run failed: the step that did, or what kept it from starting.
pub fn failure(run: &Run) -> Option<String> {
    let RunState::Failed(why) = &run.state else {
        return None;
    };
    let step = run
        .steps
        .iter()
        .enumerate()
        .find_map(|(i, s)| match &s.state {
            StepState::Failed(why) => {
                Some(t!("automations-stopped-at", number = i + 1, why = why.clone()).to_string())
            }
            _ => None,
        });
    Some(step.unwrap_or_else(|| why.clone()))
}

/// How long a run took, or has taken so far. None for one that did not run,
/// and for one a restart cut short: nobody saw it end.
pub fn took(run: &Run, now: u64) -> Option<String> {
    let end = match run.state {
        RunState::Running | RunState::WaitingOnYou => now,
        RunState::Queued | RunState::Skipped(_) => return None,
        _ => run.ended?,
    };
    let secs = end.saturating_sub(run.started);
    Some(
        match secs {
            0..60 => t!("automations-took-seconds", count = secs),
            60..3600 => t!("automations-took-minutes", count = secs / 60),
            _ => t!(
                "automations-took-hours",
                hours = secs / 3600,
                minutes = secs % 3600 / 60
            ),
        }
        .to_string(),
    )
}

/// What a run started last, to go there: a session, or a terminal by its
/// number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Started {
    Session(String),
    Terminal(usize),
}

pub fn started(run: &Run) -> Option<Started> {
    run.steps.iter().rev().find_map(|s| {
        let session = s.session.clone().map(Started::Session);
        session.or_else(|| Some(Started::Terminal(s.terminal.as_ref()?.parse().ok()?)))
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::project;
    use super::*;
    use crate::automation::{Automation, Memory, Skip, StepRun};
    use crate::schedule::Schedule;

    const T0: u64 = 1_800_000_000;

    fn run(id: u64, state: RunState) -> Run {
        Run {
            id,
            automation: 1,
            started: T0 + id,
            ended: Some(T0 + id + 60),
            cause: Cause::Schedule,
            state,
            steps: Vec::new(),
        }
    }

    fn row(a: Automation, newest_first: &[RunState]) -> Row {
        let n = newest_first.len() as u64;
        let runs: Vec<Run> = newest_first
            .iter()
            .zip(0..)
            .map(|(s, i)| run(n - i, s.clone()))
            .collect();
        let entry = Entry {
            automation: a,
            memory: Memory {
                since: T0,
                ..Default::default()
            },
        };
        Row::new(&entry, runs.iter())
    }

    fn daily() -> Automation {
        Automation {
            id: 1,
            trigger: Trigger::Schedule(Schedule::Daily { hour: 9, minute: 0 }),
            project: Some("/code/arakun".into()),
            ..Default::default()
        }
    }

    fn opened() -> Automation {
        Automation {
            trigger: Trigger::PrOpened {
                repo: "a/b".into(),
                by_others: true,
            },
            ..daily()
        }
    }

    #[test]
    fn a_row_ends_with_the_most_pressing_thing() {
        use RunState::*;
        let skipped = || Skipped(Skip::StillRunning);
        let end = |a: Automation, runs: &[RunState]| row(a, runs).end(true, T0);
        // One in line does not hide the one that waits on you.
        assert_eq!(
            end(daily(), &[Queued, WaitingOnYou, Running]),
            End::WaitingOnYou
        );
        assert_eq!(end(daily(), &[Running, Failed("x".into())]), End::Running);
        assert_eq!(end(daily(), &[skipped(), Failed("x".into())]), End::Failed);
        let off = Automation {
            on: false,
            ..daily()
        };
        assert_eq!(end(off.clone(), &[Failed("x".into())]), End::Failed);
        assert_eq!(end(off, &[Done]), End::Off);
        // One that worked since settles a failure.
        let settled = end(daily(), &[Done, Failed("x".into())]);
        assert!(matches!(settled, End::Next(at) if at > T0));
    }

    #[test]
    fn what_waits_for_nothing_says_when_it_ends_or_ran() {
        let by_hand = Automation {
            trigger: Trigger::ByHand,
            ..daily()
        };
        assert_eq!(row(by_hand.clone(), &[]).end(true, T0), End::Nothing);
        assert_eq!(
            row(
                by_hand,
                &[RunState::Skipped(Skip::StillRunning), RunState::Done]
            )
            .end(true, T0),
            End::Last(T0 + 1)
        );
        let ending = Automation {
            ends: Some(T0 + 9),
            ..opened()
        };
        assert_eq!(row(ending, &[]).end(true, T0), End::Ends(T0 + 9));
    }

    #[test]
    fn a_time_missed_while_arakun_was_closed_is_not_next() {
        let entry = row(daily(), &[]).entry;
        let first = next(&entry, T0).unwrap();
        assert_eq!(next(&entry, first), Some(first));
        // Until the next look at the clock notes it as missed.
        let now = first + 9 * 86_400;
        let later = next(&entry, now).unwrap();
        assert!(later > now);
        assert_eq!(row(daily(), &[]).end(true, now), End::Next(later));
    }

    #[test]
    fn only_what_github_tells_needs_it() {
        assert_eq!(row(opened(), &[]).end(false, T0), End::NeedsGitHub);
        assert_eq!(row(opened(), &[]).end(true, T0), End::Nothing);
        assert!(matches!(row(daily(), &[]).end(false, T0), End::Next(_)));
        // Off, it waits for nothing.
        let off = Automation {
            on: false,
            ..opened()
        };
        assert_eq!(row(off, &[]).end(false, T0), End::Off);
    }

    #[test]
    fn rows_are_grouped_in_the_projects_order() {
        let of = |id, project: Option<&str>| {
            let a = Automation {
                id,
                project: project.map(Into::into),
                ..daily()
            };
            row(a, &[])
        };
        let rows = [
            of(1, None),
            of(2, Some("/gone/tools")),
            of(3, Some("/code/web")),
            of(4, Some("/code/arakun")),
            of(5, Some("/code/web")),
        ];
        let projects = [
            project("/code/arakun"),
            project("/code/empty"),
            project("/code/web"),
        ];
        let groups = groups(&rows, Filter::All, &projects);
        let said: Vec<_> = groups
            .iter()
            .map(|g| (g.name.as_str(), g.rows.clone()))
            .collect();
        assert_eq!(
            said,
            [
                ("arakun", vec![3]),
                ("web", vec![2, 4]),
                ("tools", vec![1]),
                ("No project", vec![0]),
            ]
        );
    }

    #[test]
    fn the_filter_keeps_and_counts() {
        let off = Automation {
            on: false,
            ..daily()
        };
        let rows = [
            row(daily(), &[RunState::Failed("x".into())]),
            row(daily(), &[RunState::Done]),
            row(off, &[]),
        ];
        let counts = Filter::EACH.map(|f| f.count(&rows));
        assert_eq!(counts, [3, 2, 1]);
        let failed = groups(&rows, Filter::Failed, &[project("/code/arakun")]);
        assert_eq!(failed[0].rows, [0]);
    }

    #[test]
    fn an_environment_that_left_its_project_is_gone() {
        let p = project("/code/arakun");
        let here = RunsIn::Environment(p.envs[0].path.clone());
        assert!(!environment_gone(&here, Some(&p)));
        let deleted = RunsIn::Environment("/envs/quiet-heron".into());
        assert!(environment_gone(&deleted, Some(&p)));
        assert!(!environment_gone(&RunsIn::Main, Some(&p)));
    }

    #[test]
    fn history_says_what_started_a_run_and_why_it_stopped() {
        let mut r = run(1, RunState::Skipped(Skip::StillRunning));
        r.cause = Cause::Event {
            key: "k".into(),
            line: "#431: checks failed".into(),
        };
        assert_eq!(
            cause_line(&r),
            "#431: checks failed · The last run was still going"
        );
        r.state = RunState::Failed("Step 2: exit code 1".into());
        r.steps = vec![
            StepRun {
                state: StepState::Done,
                session: Some("1a2b".into()),
                ..Default::default()
            },
            StepRun {
                state: StepState::Failed("exit code 1".into()),
                terminal: Some("3".into()),
                ..Default::default()
            },
        ];
        assert_eq!(failure(&r).unwrap(), "Stopped at step 2: exit code 1");
        assert_eq!(started(&r), Some(Started::Terminal(3)));
        r.steps.pop();
        assert_eq!(started(&r), Some(Started::Session("1a2b".into())));
        r.steps.clear();
        r.state = RunState::Failed("Its environment is gone".into());
        assert_eq!(failure(&r).unwrap(), "Its environment is gone");
        assert_eq!(started(&r), None);
    }

    #[test]
    fn a_run_takes_until_it_ends_or_until_now() {
        let mut r = run(0, RunState::Done);
        assert_eq!(took(&r, T0 + 999).unwrap(), "1m");
        r.ended = Some(T0 + 42);
        assert_eq!(took(&r, T0 + 999).unwrap(), "42s");
        r.state = RunState::Running;
        r.ended = None;
        assert_eq!(took(&r, T0 + 3 * 3600 + 120).unwrap(), "3h 2m");
        // A restart cut it short, so nobody saw it end.
        r.state = RunState::Stopped;
        assert_eq!(took(&r, T0 + 999), None);
    }

    #[test]
    fn a_trigger_after_when_does_not_say_when_again() {
        let repo = || "a/b".to_string();
        let merged = Trigger::PrMerged {
            repo: repo(),
            number: 64,
        };
        assert_eq!(after_when(&merged), "#64 is merged");
        let moves = |branch: Option<&str>| Trigger::BranchMoves {
            repo: repo(),
            branch: branch.map(Into::into),
        };
        assert_eq!(after_when(&moves(Some("next"))), "next gets new commits");
        assert_eq!(
            after_when(&moves(None)),
            "The default branch gets new commits"
        );
        assert_eq!(after_when(&Trigger::ByHand), "By hand");
    }
}
