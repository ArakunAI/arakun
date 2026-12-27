//! The move from the files of 0.51: the automations inside each project of
//! `state.json`, and the rules of `rules.json`. Both are only read, so an
//! older Arakun still finds them.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::store::{Entry, Store, read_each};
use super::{
    Automation, Cause, IfMissed, Memory, Repeat, Run, RunState, Runs, RunsIn, Step, StepRun,
    StepState, Trigger,
};
use crate::schedule::Schedule;

/// Moves what `state` (`state.json`) and `rules` (`rules.json`) hold into
/// `store`, and each last run into `runs`, and saves both. Once: the store
/// remembers it, and moving a rule again would run it again.
///
/// When an old file is there but can't be read, nothing is moved, and the
/// next start tries again.
pub fn move_old(
    store: &mut Store,
    runs: &mut Runs,
    state: &Path,
    rules: &Path,
    now: u64,
) -> Result<(), String> {
    if store.moved() {
        return Ok(());
    }
    let state: OldState = read(state)?;
    let rules: OldRules = read(rules)?;
    let (projects, mut unread) = read_each::<OldProject>(state.projects);
    for project in &projects {
        let (automations, odd) = read_each::<OldAutomation>(project.automations.clone());
        unread.extend(odd);
        for old in automations {
            let last_run = old.last_run();
            let id = store.insert(old.entry(project, now));
            if let Some(run) = last_run {
                let run = Run {
                    id: runs.next_id(),
                    automation: id,
                    ..run
                };
                runs.insert(run);
            }
        }
    }
    let (rules, odd) = read_each::<OldRule>(rules.items);
    unread.extend(odd);
    for rule in rules.into_iter().filter(|r| r.waits(now)) {
        store.insert(rule.entry(&projects));
    }
    if !unread.is_empty() {
        eprintln!(
            "arakun: {} old automations could not be read and were not moved",
            unread.len()
        );
    }
    store.set_moved();
    // Both, whatever the first one does: each tells by itself that it has to
    // be saved again.
    let (stored, recorded) = (store.save(), runs.save());
    stored.and(recorded)
}

/// The JSON in an old file; nothing when there is no such file.
fn read<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    let bytes = match crate::durable::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OldState {
    projects: Vec<Value>,
}

#[derive(Deserialize)]
struct OldProject {
    path: PathBuf,
    #[serde(default)]
    automations: Vec<Value>,
    #[serde(default)]
    envs: Vec<OldEnvironment>,
}

#[derive(Deserialize)]
struct OldEnvironment {
    path: PathBuf,
    #[serde(default)]
    is_main: bool,
}

impl OldProject {
    /// Where `dir` is in this project; None when it is not one of its
    /// environments.
    fn runs_in(&self, dir: &Path) -> Option<RunsIn> {
        let environment = self.envs.iter().find(|e| e.path == dir)?;
        Some(if environment.is_main {
            RunsIn::Main
        } else {
            RunsIn::Environment(dir.into())
        })
    }
}

/// `model::Automation` of 0.51. The oldest ones have only a name and a body.
#[derive(Deserialize)]
struct OldAutomation {
    name: String,
    /// The shell command, or the prompt when `agent` is set.
    body: String,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    schedule: Schedule,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    env: Option<PathBuf>,
    #[serde(default)]
    checked: u64,
    #[serde(default)]
    last_run: Option<u64>,
    #[serde(default)]
    last_session: Option<String>,
}

fn yes() -> bool {
    true
}

/// A scheduled run was noted as checked and as run in the same moment, so a
/// run this long after the check was started by hand.
const SAME_MOMENT: u64 = 60;

impl OldAutomation {
    fn entry(self, project: &OldProject, now: u64) -> Entry {
        let trigger = match self.schedule {
            Schedule::Manual => Trigger::ByHand,
            schedule => Trigger::Schedule(schedule),
        };
        let step = match self.agent {
            Some(agent) => Step::Agent {
                prompt: self.body,
                agent: Some(agent),
                model: None,
            },
            None => Step::Run { command: self.body },
        };
        // 0.51 ran it in the main checkout when its environment was gone. Only
        // the move keeps that: later, a run without its environment fails.
        let runs_in = self
            .env
            .filter(|env| env.is_dir())
            .and_then(|env| project.runs_in(&env))
            .unwrap_or(RunsIn::Main);
        let checked = match self.checked {
            0 => now,
            checked => checked.min(now),
        };
        Entry {
            automation: Automation {
                name: self.name,
                repeat: trigger.default_repeat(),
                trigger,
                steps: vec![step],
                project: Some(project.path.clone()),
                runs_in,
                on: self.enabled,
                // 0.51 did not keep it: the oldest moment it is known from.
                made: self.last_run.map_or(checked, |run| run.min(checked)),
                ..Default::default()
            },
            // Not `now`: a run that came due while Arakun was being updated
            // must still be noticed.
            memory: Memory {
                since: checked,
                checked,
                ..Default::default()
            },
        }
    }

    /// Its last run, without ids. 0.51 kept that it started and nothing of
    /// how it went, so it counts as done, with no end.
    fn last_run(&self) -> Option<Run> {
        let started = self.last_run?;
        let by_hand =
            self.schedule == Schedule::Manual || started > self.checked.saturating_add(SAME_MOMENT);
        Some(Run {
            id: 0,
            automation: 0,
            started,
            ended: None,
            cause: if by_hand {
                Cause::ByHand
            } else {
                Cause::Schedule
            },
            state: RunState::Done,
            steps: vec![StepRun {
                state: StepState::Done,
                session: self.last_session.clone(),
                ..Default::default()
            }],
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OldRules {
    items: Vec<Value>,
}

/// `palette::rules::Rule` of 0.51.
#[derive(Deserialize)]
struct OldRule {
    title: String,
    trigger: Trigger,
    steps: Vec<Step>,
    #[serde(default)]
    dir: Option<PathBuf>,
    created: u64,
    expires: u64,
    state: OldRuleState,
    #[serde(default)]
    note: String,
    #[serde(default)]
    seen_busy: bool,
}

#[derive(Deserialize)]
struct OldRuleState {
    state: String,
}

impl OldRule {
    fn is_reminder(&self) -> bool {
        matches!(self.trigger, Trigger::At { .. })
    }

    /// Whether it still waits. One left running was cut short, and that one
    /// is over too. A reminder rings however late, so it does not expire.
    fn waits(&self, now: u64) -> bool {
        self.state.state == "waiting" && (self.is_reminder() || now < self.expires)
    }

    fn entry(self, projects: &[OldProject]) -> Entry {
        let reminder = self.is_reminder();
        // The folder was the environment on screen when the rule was made.
        let (project, runs_in) = match self.dir {
            None => (None, RunsIn::Main),
            Some(dir) => projects
                .iter()
                .find_map(|p| Some((Some(p.path.clone()), p.runs_in(&dir)?)))
                .unwrap_or((Some(dir), RunsIn::Main)),
        };
        Entry {
            automation: Automation {
                name: self.title,
                trigger: self.trigger,
                repeat: Repeat::Once,
                steps: self.steps,
                project,
                runs_in,
                if_missed: if reminder {
                    IfMissed::RunOnce
                } else {
                    IfMissed::Skip
                },
                ends: (!reminder).then_some(self.expires),
                made: self.created,
                ..Default::default()
            },
            memory: Memory {
                since: self.created,
                seen_working: self.seen_busy,
                note: self.note,
                ..Default::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::store::tests::NOW;
    use super::super::{IfRunning, MadeBy, TellMe};
    use super::*;
    use crate::stored::tests::scratch;

    struct Old {
        dir: PathBuf,
        store: Store,
        runs: Runs,
    }

    impl Old {
        fn new(name: &str, state: Value, rules: Value) -> Self {
            let dir = scratch(name);
            std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
            std::fs::write(dir.join("rules.json"), rules.to_string()).unwrap();
            Self::open(dir)
        }

        fn open(dir: PathBuf) -> Self {
            let runs = Runs::load_from(dir.join("automation-runs.json"));
            let store = Store::load_from(dir.join("automations.json"), &runs);
            Self { dir, store, runs }
        }

        fn go(&mut self) -> Result<(), String> {
            let (state, rules) = (self.dir.join("state.json"), self.dir.join("rules.json"));
            move_old(&mut self.store, &mut self.runs, &state, &rules, NOW)
        }

        fn names(&self) -> Vec<&str> {
            let entries = self.store.iter();
            entries.map(|e| e.automation.name.as_str()).collect()
        }

        fn named(&self, name: &str) -> &Entry {
            self.store.find(name)[0]
        }
    }

    impl Drop for Old {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A project as 0.51.0 saves it, cut to what matters here.
    fn state(automations: Value) -> Value {
        json!({
            "projects": [{
                "path": "/code/arakun",
                "logo": 1,
                "art": 0,
                "automations": automations,
                "envs": [
                    {"path": "/code/arakun", "branch": "main", "is_main": true},
                    {"path": "/work/docs", "branch": "docs", "is_main": false},
                ],
            }],
            "active_project": 0,
        })
    }

    /// The fields 0.51.0 writes for a rule, with `with` in place of its own.
    fn rule(title: &str, with: Value) -> Value {
        let mut rule = json!({
            "id": 1,
            "title": title,
            "trigger": {"type": "pr_checks_pass", "repo": "ArakunAI/arakun", "number": 64},
            "steps": [{"type": "merge", "method": "squash"}, {"type": "notify", "text": "Merged"}],
            "dir": "/code/arakun",
            "created": NOW - 3600,
            "expires": NOW + 82_800,
            "state": {"state": "waiting"},
            "note": "",
            "seen_busy": false,
        });
        for (key, value) in with.as_object().unwrap() {
            rule[key] = value.clone();
        }
        rule
    }

    fn rules(items: Value) -> Value {
        json!({"next_id": 9, "items": items})
    }

    #[test]
    fn a_scheduled_agent_goes_on_as_it_was() {
        let docs = scratch("moved-agent-docs");
        let brief = json!({
            "name": "Morning brief",
            "body": "What waits on me?",
            "agent": "claude",
            "schedule": {"every": "weekdays", "hour": 9, "minute": 0},
            "enabled": true,
            "env": docs,
            "checked": NOW - 7200,
            "last_run": NOW - 7199,
            "last_session": "1a2b",
        });
        let mut state = state(json!([brief]));
        state["projects"][0]["envs"][1]["path"] = json!(docs);
        let mut old = Old::new("moved-agent", state, rules(json!([])));
        old.go().unwrap();
        let entry = old.named("Morning brief");
        assert_eq!(
            entry.automation,
            Automation {
                id: 1,
                name: "Morning brief".into(),
                trigger: Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
                repeat: Repeat::EveryTime,
                steps: vec![Step::Agent {
                    prompt: "What waits on me?".into(),
                    agent: Some("claude".into()),
                    model: None,
                }],
                project: Some("/code/arakun".into()),
                runs_in: RunsIn::Environment(docs.clone()),
                on: true,
                if_running: IfRunning::Skip,
                if_missed: IfMissed::Skip,
                tell_me: TellMe::OnlyProblems,
                ends: None,
                made_by: MadeBy::You,
                made: NOW - 7200,
                ..Default::default()
            }
        );
        assert_eq!(entry.automation.validate(), Ok(()));
        // A run that came due while Arakun was being updated still counts.
        assert_eq!(
            (entry.memory.since, entry.memory.checked),
            (NOW - 7200, NOW - 7200)
        );
        let history: Vec<_> = old.runs.of(1).cloned().collect();
        assert_eq!(
            history,
            [Run {
                id: 1,
                automation: 1,
                started: NOW - 7199,
                ended: None,
                cause: Cause::Schedule,
                state: RunState::Done,
                steps: vec![StepRun {
                    state: StepState::Done,
                    session: Some("1a2b".into()),
                    ..Default::default()
                }],
            }]
        );
        let _ = std::fs::remove_dir_all(docs);
    }

    /// 0.51 ran these in the main checkout, and they must go on running.
    #[test]
    fn one_whose_environment_is_gone_runs_in_the_main_checkout() {
        let unlisted = scratch("moved-gone-unlisted");
        let in_env = |name: &str, env: &Path| json!({"name": name, "body": "make", "env": env});
        let automations = json!([
            // Still in the project's list, but its folder was deleted.
            in_env("No folder", Path::new("/work/docs")),
            // Its folder is there, but the project no longer has it.
            in_env("Not listed", &unlisted),
        ]);
        let mut old = Old::new("moved-gone", state(automations), rules(json!([])));
        old.go().unwrap();
        for name in ["No folder", "Not listed"] {
            let automation = &old.named(name).automation;
            assert_eq!(automation.runs_in, RunsIn::Main, "{name}");
            assert_eq!(automation.project, Some("/code/arakun".into()));
        }
        let _ = std::fs::remove_dir_all(unlisted);
    }

    #[test]
    fn a_command_from_before_schedules_runs_by_hand() {
        let tests = json!({"name": "Tests", "body": "cargo test"});
        let mut old = Old::new("moved-body", state(json!([tests])), rules(json!([])));
        old.go().unwrap();
        let entry = old.named("Tests");
        assert_eq!(entry.automation.trigger, Trigger::ByHand);
        assert_eq!(
            entry.automation.steps,
            [Step::Run {
                command: "cargo test".into()
            }]
        );
        assert_eq!(entry.automation.runs_in, RunsIn::Main);
        assert!(entry.automation.on);
        assert_eq!(entry.automation.made, NOW);
        assert_eq!((entry.memory.since, entry.memory.checked), (NOW, NOW));
        assert!(old.runs.of(1).next().is_none());
    }

    #[test]
    fn a_last_run_by_hand_says_so() {
        let daily = json!({
            "name": "Daily",
            "body": "make",
            "agent": null,
            "schedule": {"every": "daily", "hour": 9, "minute": 0},
            "enabled": false,
            "env": null,
            "checked": NOW - 7200,
            "last_run": NOW - 60,
            "last_session": null,
        });
        let manual = json!({
            "name": "Manual",
            "body": "make",
            "agent": null,
            "schedule": {"every": "manual"},
            "enabled": true,
            "env": null,
            "checked": NOW - 60,
            "last_run": NOW - 60,
            "last_session": null,
        });
        let mut old = Old::new(
            "moved-by-hand",
            state(json!([daily, manual])),
            rules(json!([])),
        );
        old.go().unwrap();
        assert!(!old.named("Daily").automation.on);
        let causes: Vec<_> = old.runs.iter().map(|r| r.cause.clone()).collect();
        assert_eq!(causes, [Cause::ByHand, Cause::ByHand]);
    }

    #[test]
    fn a_waiting_rule_keeps_waiting_with_what_it_had_seen() {
        let merge = rule(
            "Merge #64 when green",
            json!({"note": "Checks are running"}),
        );
        let session = rule(
            "When Fix the tests finishes",
            json!({
                "trigger": {"type": "session_finished", "id": "1a2b", "title": "Fix the tests"},
                "steps": [{"type": "run", "command": "cargo test"}],
                "dir": "/work/docs",
                "seen_busy": true,
            }),
        );
        let mut old = Old::new(
            "moved-rules",
            state(json!([])),
            rules(json!([merge, session])),
        );
        old.go().unwrap();

        let entry = old.named("Merge #64 when green");
        assert_eq!(
            entry.automation,
            Automation {
                id: 1,
                name: "Merge #64 when green".into(),
                trigger: Trigger::PrChecksPass {
                    repo: "ArakunAI/arakun".into(),
                    number: 64,
                },
                repeat: Repeat::Once,
                steps: vec![
                    Step::Merge {
                        method: "squash".into()
                    },
                    Step::Notify {
                        text: "Merged".into()
                    },
                ],
                project: Some("/code/arakun".into()),
                ends: Some(NOW + 82_800),
                made: NOW - 3600,
                ..Default::default()
            }
        );
        assert_eq!(entry.automation.validate(), Ok(()));
        assert_eq!(
            entry.memory,
            Memory {
                since: NOW - 3600,
                note: "Checks are running".into(),
                ..Default::default()
            }
        );

        // Its folder is an environment, so the project is the one it is of.
        let entry = old.named("When Fix the tests finishes");
        assert!(entry.memory.seen_working);
        assert_eq!(entry.automation.project, Some("/code/arakun".into()));
        assert_eq!(
            entry.automation.runs_in,
            RunsIn::Environment("/work/docs".into())
        );
        assert_eq!(old.runs.iter().count(), 0);
    }

    #[test]
    fn a_rule_in_a_folder_of_no_project_stays_in_that_folder() {
        let loose = rule("Loose", json!({"dir": "/tmp/loose"}));
        let nowhere = rule("Nowhere", json!({"dir": null}));
        let mut old = Old::new(
            "moved-loose",
            state(json!([])),
            rules(json!([loose, nowhere])),
        );
        old.go().unwrap();
        let entry = old.named("Loose");
        assert_eq!(entry.automation.project, Some("/tmp/loose".into()));
        assert_eq!(entry.automation.runs_in, RunsIn::Main);
        assert_eq!(old.named("Nowhere").automation.project, None);
    }

    /// Today a reminder rings however late Arakun is opened.
    #[test]
    fn a_reminder_that_came_due_while_arakun_was_closed_still_rings() {
        let reminder = rule(
            "Reminder: Stand up",
            json!({
                "trigger": {"type": "at", "at": NOW - 9 * 86_400},
                "steps": [{"type": "notify", "text": "Stand up"}],
                "expires": NOW - 2 * 86_400,
            }),
        );
        let mut old = Old::new("moved-reminder", state(json!([])), rules(json!([reminder])));
        old.go().unwrap();
        let automation = &old.named("Reminder: Stand up").automation;
        assert_eq!(automation.ends, None);
        assert_eq!(automation.if_missed, IfMissed::RunOnce);
    }

    #[test]
    fn rules_that_are_over_stay_behind() {
        let over = [
            json!({"state": {"state": "running"}}),
            json!({"state": {"state": "done"}}),
            json!({"state": {"state": "expired"}}),
            json!({"state": {"state": "cancelled"}}),
            json!({"state": {"state": "failed", "why": "Exit code 1"}}),
            // Nobody looked at it since its day was over.
            json!({"expires": NOW}),
        ]
        .map(|with| rule("Over", with));
        let mut old = Old::new("moved-over", state(json!([])), rules(json!(over)));
        old.go().unwrap();
        assert!(old.names().is_empty());
        assert!(old.store.moved());
    }

    #[test]
    fn the_move_happens_once_and_leaves_the_old_files_alone() {
        let tests = json!({"name": "Tests", "body": "cargo test", "last_run": NOW - 60});
        let mut old = Old::new(
            "moved-once",
            state(json!([tests])),
            rules(json!([rule("Merge", json!({}))])),
        );
        let files = ["state.json", "rules.json"].map(|n| old.dir.join(n));
        let before = files.clone().map(|f| std::fs::read(f).unwrap());
        old.go().unwrap();
        assert_eq!(old.names(), ["Tests", "Merge"]);
        assert_eq!(files.map(|f| std::fs::read(f).unwrap()), before);

        let removed = old.store.find("Merge")[0].automation.id;
        old.store.remove(removed);
        old.store.save().unwrap();
        old.go().unwrap();
        assert_eq!(old.names(), ["Tests"]);
        let runs = Runs::load_from(old.dir.join("automation-runs.json"));
        old.store = Store::load_from(old.dir.join("automations.json"), &runs);
        old.runs = runs;
        old.go().unwrap();
        assert_eq!(old.names(), ["Tests"]);
        assert_eq!(old.runs.iter().count(), 1);
    }

    #[test]
    fn a_first_start_has_nothing_to_move() {
        let mut old = Old::open(scratch("moved-nothing"));
        old.go().unwrap();
        assert!(old.names().is_empty());
        let again = Store::load_from(old.dir.join("automations.json"), &old.runs);
        assert!(again.moved());
    }

    #[test]
    fn an_old_file_that_cannot_be_read_is_tried_again() {
        let tests = json!({"name": "Tests", "body": "cargo test"});
        let mut old = Old::new("moved-torn", state(json!([tests])), rules(json!([])));
        let path = old.dir.join("rules.json");
        std::fs::write(&path, "{\"items\": [").unwrap();
        assert!(old.go().is_err());
        assert!(old.names().is_empty() && !old.store.moved());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"items\": [");

        std::fs::write(&path, rules(json!([])).to_string()).unwrap();
        old.go().unwrap();
        assert_eq!(old.names(), ["Tests"]);
    }

    #[test]
    fn one_that_cannot_be_read_does_not_keep_the_others() {
        let tests = json!({"name": "Tests", "body": "cargo test"});
        let mut old = Old::new(
            "moved-odd",
            state(json!([{"name": "No body"}, tests])),
            rules(json!([
                rule("Odd", json!({"trigger": {"type": "tide_turns"}})),
                rule("Merge", json!({})),
            ])),
        );
        old.go().unwrap();
        assert_eq!(old.names(), ["Tests", "Merge"]);
    }
}
