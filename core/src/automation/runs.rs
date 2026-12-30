//! `automation-runs.json`: the history of every automation, with the runs
//! that wait in line.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::store::{VERSION, each_value, read_each, write};
use super::{Journal, Run, RunState, StepState};

/// The most runs kept of one automation.
const KEPT: usize = 50;
/// No run is kept longer than this.
const KEPT_SECS: u64 = 90 * 86_400;

#[derive(Debug)]
pub struct Runs {
    path: PathBuf,
    last_id: u64,
    /// By id, which is the order they came in.
    runs: Vec<Run>,
    /// Runs a newer Arakun wrote that this one can't read, written back as
    /// they came.
    unread: Vec<Value>,
    /// The last save failed: the file is older than this.
    pub unsaved: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    version: u32,
    last_id: u64,
    runs: Vec<Value>,
}

impl Runs {
    /// Reads the file once, at the start. A run the last Arakun left at work
    /// is stopped here, and never run again by itself.
    ///
    /// So is one that waited on you: its session comes back, but the question
    /// went with the agent's process, so no answer would ever end the run.
    /// Runs in line had not started and keep their place.
    pub fn load() -> Self {
        Self::load_from(crate::paths::store(crate::paths::AUTOMATION_RUNS))
    }

    pub fn load_from(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let saved: Saved = crate::stored::load(&path).unwrap_or_default();
        let (mut runs, unread) = read_each::<Run>(saved.runs);
        runs.sort_by_key(|r| r.id);
        for run in runs.iter_mut().filter(|r| at_work(&r.state)) {
            run.state = RunState::Stopped;
            for step in &mut run.steps {
                if matches!(step.state, StepState::Running | StepState::WaitingOnYou) {
                    step.state = StepState::Stopped;
                }
            }
        }
        let known = runs.iter().map(|r| r.id);
        let last_id = known
            .chain(unread.iter().filter_map(|v| v["id"].as_u64()))
            .fold(saved.last_id, u64::max);
        Self {
            path,
            last_id,
            runs,
            unread,
            unsaved: false,
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        let done = each_value(&self.runs, &self.unread).and_then(|runs| {
            write(
                &self.path,
                &Saved {
                    version: VERSION,
                    last_id: self.last_id,
                    runs,
                },
            )
        });
        self.unsaved = done.is_err();
        done
    }

    /// An id for a new run.
    pub fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// Records `run`, new or changed, and saves. After an error nothing may
    /// start: a run that was about to is taken back, as if it never came. One
    /// that was already at work keeps its change, for the next save.
    pub fn put(&mut self, run: Run) -> Result<(), String> {
        let id = run.id;
        let starts = matches!(run.state, RunState::Queued | RunState::Running);
        let before = self.insert(run);
        let done = self.save();
        let went = before.as_ref().is_some_and(|b| at_work(&b.state));
        if done.is_err() && starts && !went {
            match before {
                Some(before) => {
                    self.insert(before);
                }
                None => self.runs.retain(|r| r.id != id),
            }
        }
        done
    }

    /// [`Runs::put`] without the save. Gives the run it replaced.
    pub(super) fn insert(&mut self, run: Run) -> Option<Run> {
        self.last_id = self.last_id.max(run.id);
        match self.runs.binary_search_by_key(&run.id, |r| r.id) {
            Ok(at) => Some(std::mem::replace(&mut self.runs[at], run)),
            Err(at) => {
                self.runs.insert(at, run);
                None
            }
        }
    }

    pub fn get(&self, id: u64) -> Option<&Run> {
        let at = self.runs.binary_search_by_key(&id, |r| r.id).ok()?;
        self.runs.get(at)
    }

    /// Oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter()
    }

    /// One automation's history, newest first.
    pub fn of(&self, automation: u64) -> impl Iterator<Item = &Run> {
        self.runs
            .iter()
            .rev()
            .filter(move |r| r.automation == automation)
    }

    /// The runs that wait for their turn, in the order they came.
    pub fn line(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter().filter(|r| r.state == RunState::Queued)
    }

    /// Drops the history of an automation that was removed, its runs in line
    /// too. True when there was any; save after.
    pub fn forget(&mut self, automation: u64) -> bool {
        let before = self.runs.len() + self.unread.len();
        self.runs.retain(|r| r.automation != automation);
        self.unread
            .retain(|v| v["automation"].as_u64() != Some(automation));
        self.runs.len() + self.unread.len() < before
    }

    /// Keeps the last 50 runs of each automation and none older than 90 days.
    /// A run that has not ended always stays. True when any went; save after.
    pub fn tidy(&mut self, now: u64) -> bool {
        let before = self.runs.len();
        let mut newer: HashMap<u64, usize> = HashMap::new();
        let newest_first = std::mem::take(&mut self.runs).into_iter().rev();
        self.runs = newest_first
            .filter(|r| {
                let newer = newer.entry(r.automation).or_default();
                *newer += 1;
                r.state == RunState::Queued
                    || at_work(&r.state)
                    || (*newer <= KEPT && now.saturating_sub(r.started) <= KEPT_SECS)
            })
            .collect();
        self.runs.reverse();
        self.runs.len() < before
    }

    /// The highest automation id in the history.
    pub(super) fn last_automation(&self) -> u64 {
        let known = self.runs.iter().map(|r| r.automation);
        known
            .chain(self.unread.iter().filter_map(|v| v["automation"].as_u64()))
            .max()
            .unwrap_or(0)
    }
}

impl Journal for Runs {
    fn put(&mut self, run: &Run) -> Result<(), String> {
        Runs::put(self, run.clone())
    }
}

/// Started and not over.
fn at_work(state: &RunState) -> bool {
    matches!(state, RunState::Running | RunState::WaitingOnYou)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::store::tests::{NOW, break_folder, mend_folder};
    use super::super::{Active, Automation, Cause, StepRun};
    use super::*;
    use crate::stored::tests::scratch;

    fn run(id: u64, automation: u64, state: RunState) -> Run {
        Run {
            id,
            automation,
            started: NOW,
            ended: None,
            cause: Cause::Schedule,
            state,
            steps: Vec::new(),
        }
    }

    fn ids<'a>(runs: impl Iterator<Item = &'a Run>) -> Vec<u64> {
        runs.map(|r| r.id).collect()
    }

    #[test]
    fn a_run_is_recorded_once_and_changed_in_place() {
        let dir = scratch("runs-put");
        let path = dir.join("automation-runs.json");
        let mut runs = Runs::load_from(&path);
        let id = runs.next_id();
        runs.put(run(id, 7, RunState::Running)).unwrap();
        runs.put(Run {
            ended: Some(NOW + 60),
            ..run(id, 7, RunState::Done)
        })
        .unwrap();
        assert_eq!(runs.next_id(), 2);

        let mut again = Runs::load_from(&path);
        assert_eq!(ids(again.iter()), [1]);
        assert_eq!(again.get(1).unwrap().ended, Some(NOW + 60));
        assert_eq!(again.next_id(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn it_keeps_what_the_driver_writes() {
        let dir = scratch("runs-journal");
        let mut runs = Runs::load_from(dir.join("automation-runs.json"));
        let a = Automation {
            id: 7,
            ..Default::default()
        };
        let new = Run::new(runs.next_id(), &a, Cause::ByHand, NOW);
        let active = Active::begin(new.clone(), a.clone(), None, NOW, &mut runs).unwrap();
        assert_eq!(runs.get(1), Some(active.run()));
        assert_eq!(active.run().state, RunState::Running);
        break_folder(&dir);
        let new = Run { id: 2, ..new };
        assert!(Active::begin(new, a, None, NOW, &mut runs).is_err());
        assert!(runs.get(2).is_none());
        let _ = std::fs::remove_file(dir);
    }

    #[test]
    fn history_is_newest_first_and_the_line_oldest_first() {
        let dir = scratch("runs-order");
        let mut runs = Runs::load_from(dir.join("automation-runs.json"));
        for (id, automation, state) in [
            (4, 8, RunState::Queued),
            (1, 7, RunState::Done),
            (2, 7, RunState::Queued),
            (3, 7, RunState::Running),
        ] {
            runs.put(run(id, automation, state)).unwrap();
        }
        assert_eq!(ids(runs.of(7)), [3, 2, 1]);
        assert_eq!(ids(runs.line()), [2, 4]);
        assert!(runs.of(9).next().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_restart_stops_what_was_at_work_and_keeps_the_line() {
        let dir = scratch("runs-restart");
        let path = dir.join("automation-runs.json");
        let mut runs = Runs::load_from(&path);
        let step = |state| StepRun {
            state,
            session: Some("1a2b".into()),
            ..Default::default()
        };
        runs.put(Run {
            steps: vec![
                step(StepState::Done),
                step(StepState::Running),
                StepRun::default(),
            ],
            ..run(1, 7, RunState::Running)
        })
        .unwrap();
        runs.put(Run {
            steps: vec![step(StepState::WaitingOnYou)],
            ..run(2, 8, RunState::WaitingOnYou)
        })
        .unwrap();
        runs.put(run(3, 9, RunState::Queued)).unwrap();
        runs.put(run(4, 9, RunState::Failed("Exit code 1".into())))
            .unwrap();

        let runs = Runs::load_from(&path);
        let states: Vec<_> = runs.iter().map(|r| r.state.clone()).collect();
        assert_eq!(
            states,
            [
                RunState::Stopped,
                RunState::Stopped,
                RunState::Queued,
                RunState::Failed("Exit code 1".into()),
            ]
        );
        assert_eq!(
            runs.get(1).unwrap().steps,
            [
                step(StepState::Done),
                step(StepState::Stopped),
                StepRun::default(),
            ]
        );
        assert_eq!(runs.get(2).unwrap().steps, [step(StepState::Stopped)]);
        // When it was cut short is not known.
        assert_eq!(runs.get(1).unwrap().ended, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_run_that_could_not_be_saved_did_not_start() {
        let dir = scratch("runs-unsaved");
        let mut runs = Runs::load_from(dir.join("automation-runs.json"));
        runs.put(run(1, 7, RunState::Running)).unwrap();
        runs.put(run(2, 7, RunState::Queued)).unwrap();
        break_folder(&dir);

        assert!(runs.put(run(2, 7, RunState::Running)).is_err());
        assert_eq!(runs.get(2).unwrap().state, RunState::Queued);
        assert!(runs.put(run(3, 7, RunState::Running)).is_err());
        assert!(runs.get(3).is_none());
        // This one did run, and it is over whether that is saved or not.
        assert!(runs.put(run(1, 7, RunState::Done)).is_err());
        assert_eq!(runs.get(1).unwrap().state, RunState::Done);
        assert!(runs.unsaved);

        mend_folder(&dir);
        runs.save().unwrap();
        assert!(!runs.unsaved);
        let again = Runs::load_from(dir.join("automation-runs.json"));
        assert_eq!(again.get(1).unwrap().state, RunState::Done);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tidy_keeps_the_last_fifty_and_nothing_old() {
        let dir = scratch("runs-tidy");
        let mut runs = Runs::load_from(dir.join("automation-runs.json"));
        runs.insert(run(1, 7, RunState::Queued));
        for id in 2..=61 {
            runs.insert(run(id, 7, RunState::Done));
        }
        let day = 86_400;
        for (id, age, state) in [
            (62, 91 * day, RunState::Done),
            (63, 89 * day, RunState::Done),
            (64, 91 * day, RunState::WaitingOnYou),
        ] {
            runs.insert(Run {
                started: NOW - age,
                ..run(id, 8, state)
            });
        }
        assert!(runs.tidy(NOW));
        let of_7 = ids(runs.of(7));
        assert_eq!(of_7.len(), 51);
        assert_eq!((of_7[0], of_7[49], of_7[50]), (61, 12, 1));
        assert_eq!(ids(runs.of(8)), [64, 63]);
        assert!(!runs.tidy(NOW));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_removed_automation_takes_its_history_along() {
        let dir = scratch("runs-forget");
        let mut runs = Runs::load_from(dir.join("automation-runs.json"));
        runs.put(run(1, 7, RunState::Done)).unwrap();
        runs.put(run(2, 8, RunState::Done)).unwrap();
        runs.put(run(3, 7, RunState::Queued)).unwrap();
        assert!(runs.forget(7));
        assert_eq!(ids(runs.iter()), [2]);
        assert!(!runs.forget(7));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_run_from_a_newer_arakun_stays_and_the_rest_loads() {
        let dir = scratch("runs-newer");
        let path = dir.join("automation-runs.json");
        let newer = json!({"id": 5, "automation": 12, "state": {"on_ice": 3}});
        let file = json!({
            "last_id": 4,
            "runs": [newer, serde_json::to_value(run(4, 7, RunState::Done)).unwrap()],
        });
        std::fs::write(&path, file.to_string()).unwrap();
        let mut runs = Runs::load_from(&path);
        assert_eq!(ids(runs.iter()), [4]);
        assert_eq!(runs.last_automation(), 12);
        assert_eq!(runs.next_id(), 6);
        runs.save().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved["runs"].as_array().unwrap().contains(&newer));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release("automation-runs.json", |path| {
            Runs::load_from(path).save().unwrap();
        });
    }
}
