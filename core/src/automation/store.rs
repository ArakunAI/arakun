//! `automations.json`: every automation this computer owns.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Automation, Memory, Runs};

/// The form the files have now, for a later Arakun that has to convert them.
pub(super) const VERSION: u32 = 1;

/// An automation as it is saved: its own fields, with what the engine
/// remembers beside them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub automation: Automation,
    #[serde(default)]
    pub memory: Memory,
}

/// Changes stay in memory until [`Store::save`].
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    moved: bool,
    last_id: u64,
    entries: Vec<Entry>,
    /// Entries of a newer Arakun that this one can't read, written back as
    /// they came.
    unread: Vec<Value>,
    /// The last save failed: the file is older than this. Nothing may run
    /// until a save works.
    pub unsaved: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    version: u32,
    moved: bool,
    last_id: u64,
    automations: Vec<Value>,
}

impl Store {
    /// `runs` is the history, so that an id in it is never given again.
    pub fn load(runs: &Runs) -> Self {
        Self::load_from(crate::paths::store(crate::paths::AUTOMATIONS), runs)
    }

    pub fn load_from(path: impl Into<PathBuf>, runs: &Runs) -> Self {
        let path = path.into();
        let missing =
            matches!(crate::durable::read(&path), Err(e) if e.kind() == ErrorKind::NotFound);
        let saved: Option<Saved> = crate::stored::load(&path);
        // The old files say that a rule which ran still waits. Moved again
        // after this file was lost, it would run a second time.
        let damaged = saved.is_none() && !missing;
        let saved = saved.unwrap_or_default();
        let (entries, unread) = read_each::<Entry>(saved.automations);
        let known = entries.iter().map(|e| e.automation.id);
        let last_id = known
            .chain(unread.iter().filter_map(|v| v["id"].as_u64()))
            .fold(saved.last_id.max(runs.last_automation()), u64::max);
        let mut store = Self {
            path,
            moved: saved.moved || damaged,
            last_id,
            entries,
            unread,
            unsaved: false,
        };
        if damaged {
            // `unsaved` tells when this fails.
            let _ = store.save();
        }
        store
    }

    /// Whether the automations and rules of 0.51 were moved here
    /// ([`super::move_old`]).
    pub fn moved(&self) -> bool {
        self.moved
    }

    pub(super) fn set_moved(&mut self) {
        self.moved = true;
    }

    /// Writes the file. After an error the caller runs nothing: what is on
    /// disk is all that is left after a restart.
    pub fn save(&mut self) -> Result<(), String> {
        let done = each_value(&self.entries, &self.unread).and_then(|automations| {
            write(
                &self.path,
                &Saved {
                    version: VERSION,
                    moved: self.moved,
                    last_id: self.last_id,
                    automations,
                },
            )
        });
        self.unsaved = done.is_err();
        done
    }

    /// In the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Entry> {
        self.entries.iter_mut()
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.automation.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.automation.id == id)
    }

    /// The automations a person means by `which`: a number is an id, anything
    /// else a whole name. Two projects can use the same name, so there may be
    /// several.
    pub fn find(&self, which: &str) -> Vec<&Entry> {
        let which = which.trim();
        match which.parse() {
            Ok(id) => self.get(id).into_iter().collect(),
            Err(_) => self
                .iter()
                .filter(|e| e.automation.name.trim() == which)
                .collect(),
        }
    }

    /// Adds a new one, made at `now`, and gives its id. The `id` and `made` it
    /// comes with are replaced.
    pub fn add(&mut self, automation: Automation, now: u64) -> u64 {
        self.insert(Entry {
            automation: Automation {
                made: now,
                ..automation
            },
            memory: Memory::made(now),
        })
    }

    /// Adds one that has a past, under a new id.
    pub(super) fn insert(&mut self, mut entry: Entry) -> u64 {
        self.last_id += 1;
        entry.automation.id = self.last_id;
        self.entries.push(entry);
        self.last_id
    }

    /// Replaces the automation with the same id by an edited one. Who made it
    /// and when stay. With another trigger it starts over from `now`: what
    /// the old one saw says nothing about the new one.
    pub fn change(&mut self, automation: Automation, now: u64) -> bool {
        let Some(entry) = self.get_mut(automation.id) else {
            return false;
        };
        let (id, on) = (automation.id, automation.on);
        let old = &entry.automation;
        if automation.trigger != old.trigger {
            entry.memory = Memory {
                since: now,
                recent: std::mem::take(&mut entry.memory.recent),
                off_by_limit: entry.memory.off_by_limit,
                ..Default::default()
            };
        }
        entry.automation = Automation {
            made: old.made,
            made_by: old.made_by.clone(),
            on: old.on,
            ..automation
        };
        self.set_on(id, on, now)
    }

    pub fn remove(&mut self, id: u64) -> Option<Entry> {
        let at = self.entries.iter().position(|e| e.automation.id == id)?;
        Some(self.entries.remove(at))
    }

    /// Flips the switch. Turned on, it starts from `now` and never catches up
    /// on the time it was off. False when there is no such automation.
    pub fn set_on(&mut self, id: u64, on: bool, now: u64) -> bool {
        let Some(entry) = self.get_mut(id) else {
            return false;
        };
        if on && !entry.automation.on {
            entry.memory.turned_on(&entry.automation.trigger, now);
        }
        entry.automation.on = on;
        entry.memory.ended = false;
        true
    }
}

/// Reads a list one by one: what this Arakun can read, and the rest as it is.
pub(super) fn read_each<T: DeserializeOwned>(values: Vec<Value>) -> (Vec<T>, Vec<Value>) {
    let (mut read, mut unread) = (Vec::new(), Vec::new());
    for value in values {
        match T::deserialize(&value) {
            Ok(item) => read.push(item),
            Err(_) => unread.push(value),
        }
    }
    (read, unread)
}

/// The list [`read_each`] took apart, to save.
pub(super) fn each_value<T: Serialize>(
    items: &[T],
    unread: &[Value],
) -> Result<Vec<Value>, String> {
    items
        .iter()
        .map(|item| serde_json::to_value(item).map_err(|e| e.to_string()))
        .chain(unread.iter().cloned().map(Ok))
        .collect()
}

pub(super) fn write(path: &Path, saved: &impl Serialize) -> Result<(), String> {
    serde_json::to_vec_pretty(saved)
        .map_err(std::io::Error::other)
        .and_then(|bytes| crate::stored::write(path, &bytes))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::super::limits::{self, Admit};
    use super::super::{
        Cause, Facts, FailedRun, Outcome, Repeat, Run, RunState, Step, Trigger, check,
    };
    use super::*;
    use crate::schedule::Schedule;
    use crate::stored::tests::{kept, scratch};

    pub const NOW: u64 = 1_798_400_000;

    fn tests_at_nine() -> Automation {
        Automation {
            name: "Tests".into(),
            trigger: Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
            steps: vec![Step::Run {
                command: "cargo test".into(),
            }],
            project: Some("/code/arakun".into()),
            ..Default::default()
        }
    }

    fn named(name: &str) -> Automation {
        Automation {
            name: name.into(),
            ..tests_at_nine()
        }
    }

    /// A folder of its own, with an empty history and store in it.
    fn open(name: &str) -> (PathBuf, Runs, Store) {
        let dir = scratch(name);
        let runs = Runs::load_from(dir.join("automation-runs.json"));
        let store = Store::load_from(dir.join("automations.json"), &runs);
        (dir, runs, store)
    }

    /// Puts a file where the folder was, so nothing in it can be written.
    pub fn break_folder(dir: &Path) {
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::write(dir, "in the way").unwrap();
    }

    pub fn mend_folder(dir: &Path) {
        std::fs::remove_file(dir).unwrap();
        std::fs::create_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_added_is_there_after_a_restart() {
        let (dir, runs, mut store) = open("automations-add");
        let id = store.add(tests_at_nine(), NOW);
        store.get_mut(id).unwrap().memory.checked = NOW + 60;
        store.save().unwrap();

        let again = Store::load_from(dir.join("automations.json"), &runs);
        let entry = again.get(id).unwrap();
        assert_eq!(entry.automation.name, "Tests");
        assert_eq!(entry.automation.made, NOW);
        assert_eq!((entry.memory.since, entry.memory.checked), (NOW, NOW + 60));
        assert_eq!(again.iter().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_file_keeps_the_memory_beside_the_automations_own_fields() {
        let (dir, _, mut store) = open("automations-form");
        store.add(tests_at_nine(), NOW);
        store.save().unwrap();
        let saved: Value =
            serde_json::from_slice(&std::fs::read(dir.join("automations.json")).unwrap()).unwrap();
        assert_eq!(saved["version"], json!(1));
        assert_eq!(saved["moved"], json!(false));
        assert_eq!(saved["last_id"], json!(1));
        let entry = &saved["automations"][0];
        assert_eq!(entry["name"], json!("Tests"));
        assert_eq!(entry["trigger"]["every"], json!("weekdays"));
        assert_eq!(entry["memory"]["since"], json!(NOW));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_id_is_never_given_twice() {
        let (dir, mut runs, mut store) = open("automations-ids");
        let first = store.add(named("One"), NOW);
        let second = store.add(named("Two"), NOW);
        assert_eq!((first, second), (1, 2));
        store.remove(second).unwrap();
        store.save().unwrap();
        let mut store = Store::load_from(dir.join("automations.json"), &runs);
        assert_eq!(store.add(named("Three"), NOW), 3);

        // Without the file, the history still knows the ids that were used.
        runs.put(Run {
            id: 1,
            automation: 9,
            started: NOW,
            ended: Some(NOW),
            cause: Cause::ByHand,
            state: RunState::Done,
            steps: Vec::new(),
        })
        .unwrap();
        let mut store = Store::load_from(dir.join("gone.json"), &runs);
        assert_eq!(store.add(named("Four"), NOW), 10);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_entry_from_a_newer_arakun_stays_and_the_rest_loads() {
        let (dir, runs, _) = open("automations-newer");
        let path = dir.join("automations.json");
        let newer = json!({
            "id": 12,
            "name": "From the future",
            "trigger": {"type": "tide_turns", "at": "Zandvoort"},
        });
        let file = json!({
            "version": 1,
            "last_id": 3,
            "automations": [newer, {"id": 3, "name": "Tests"}],
        });
        std::fs::write(&path, file.to_string()).unwrap();

        let mut store = Store::load_from(&path, &runs);
        let names: Vec<_> = store.iter().map(|e| e.automation.name.as_str()).collect();
        assert_eq!(names, ["Tests"]);
        assert_eq!(store.add(named("Next"), NOW), 13);
        store.save().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let list = saved["automations"].as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert!(list.contains(&newer));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The old files still say that a rule which ran is waiting: moved a
    /// second time, it would run again.
    #[test]
    fn a_damaged_file_is_set_aside_and_never_moves_the_old_files_again() {
        let (dir, runs, store) = open("automations-damaged");
        assert!(!store.moved());
        let path = dir.join("automations.json");
        std::fs::write(&path, "{\"automations\": [").unwrap();
        assert!(Store::load_from(&path, &runs).moved());
        assert_eq!(kept(&path).as_deref(), Some("{\"automations\": ["));
        // It says so on disk too, not only until the next start.
        assert!(Store::load_from(&path, &runs).moved());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_save_says_so_until_one_works() {
        let (dir, _, mut store) = open("automations-unsaved");
        store.add(tests_at_nine(), NOW);
        break_folder(&dir);
        assert!(store.save().is_err());
        assert!(store.unsaved);
        mend_folder(&dir);
        store.save().unwrap();
        assert!(!store.unsaved);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_number_finds_by_id_and_anything_else_by_name() {
        let (dir, _, mut store) = open("automations-find");
        for name in ["Tests", "Tests", "1"] {
            store.add(named(name), NOW);
        }
        let ids = |which: &str| -> Vec<u64> {
            store.find(which).iter().map(|e| e.automation.id).collect()
        };
        assert_eq!(ids("Tests"), [1, 2]);
        assert_eq!(ids(" 2 "), [2]);
        // The one named "1" has id 3.
        assert_eq!(ids("1"), [1]);
        assert!(ids("7").is_empty() && ids("Test").is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_edit_keeps_what_is_remembered_unless_the_trigger_changes() {
        let (dir, _, mut store) = open("automations-change");
        let id = store.add(tests_at_nine(), NOW);
        let memory = &mut store.get_mut(id).unwrap().memory;
        memory.checked = NOW + 60;
        memory.fired.push_back("run:9123".into());
        memory.recent.push(NOW + 60);

        let renamed = Automation {
            id,
            made: 5,
            ..named("All tests")
        };
        assert!(store.change(renamed.clone(), NOW + 100));
        let entry = store.get(id).unwrap();
        assert_eq!(entry.automation.name, "All tests");
        assert_eq!(entry.automation.made, NOW);
        assert_eq!((entry.memory.since, entry.memory.checked), (NOW, NOW + 60));

        let on_ci = Automation {
            trigger: Trigger::CiFailed {
                branch: "main".into(),
                project: Some("/code/arakun".into()),
            },
            repeat: Repeat::EveryTime,
            ..renamed
        };
        assert!(store.change(on_ci, NOW + 200));
        assert_eq!(
            store.get(id).unwrap().memory,
            Memory {
                since: NOW + 200,
                recent: vec![NOW + 60],
                ..Default::default()
            }
        );
        assert!(!store.change(named("Not there"), NOW));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_that_ran_once_waits_again_when_turned_on() {
        let (dir, _, mut store) = open("automations-once-again");
        let once = Automation {
            trigger: Trigger::CiFailed {
                branch: "main".into(),
                project: Some("/code/arakun".into()),
            },
            repeat: Repeat::Once,
            ..tests_at_nine()
        };
        let id = store.add(once, NOW);
        let mut facts = Facts::default();
        let check_at = |store: &mut Store, facts: &Facts, now| {
            let entry = store.get_mut(id).unwrap();
            check(&entry.automation, &mut entry.memory, facts, now)
        };
        let failed = |id, at| FailedRun {
            project: "/code/arakun".into(),
            branch: "main".into(),
            id,
            at,
            ..Default::default()
        };
        facts.failed_runs.push(failed(1, NOW + 1));
        assert!(matches!(
            check_at(&mut store, &facts, NOW + 2),
            Outcome::Fire(_)
        ));
        assert_eq!(check_at(&mut store, &facts, NOW + 3), Outcome::Ended);
        store.set_on(id, false, NOW + 3);
        store.set_on(id, true, NOW + 10);
        assert!(matches!(
            check_at(&mut store, &facts, NOW + 11),
            Outcome::Wait(_)
        ));
        facts.failed_runs.push(failed(2, NOW + 12));
        assert!(matches!(
            check_at(&mut store, &facts, NOW + 13),
            Outcome::Fire(_)
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_a_limit_turned_off_gets_a_new_hour_when_turned_on() {
        let (dir, _, mut store) = open("automations-limit-again");
        let id = store.add(tests_at_nine(), NOW);
        let event = |store: &mut Store, now| {
            let entry = store.get_mut(id).unwrap();
            let cause = Cause::Event {
                key: format!("run:{now}"),
                line: String::new(),
            };
            let (a, memory) = (&mut entry.automation, &mut entry.memory);
            limits::admit(a, memory, &cause, &[], 3, false, now)
        };
        for i in 0..6 {
            assert_eq!(event(&mut store, NOW + i), Admit::Start);
        }
        assert_eq!(event(&mut store, NOW + 6), Admit::TurnedOff);
        store.set_on(id, true, NOW + 60);
        assert_eq!(event(&mut store, NOW + 61), Admit::Start);
        assert!(store.get(id).unwrap().automation.on);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn turning_it_on_starts_from_now() {
        let (dir, _, mut store) = open("automations-on");
        let id = store.add(tests_at_nine(), NOW);
        // Already on: nothing it waits for is forgotten.
        assert!(store.set_on(id, true, NOW + 10));
        assert_eq!(store.get(id).unwrap().memory.since, NOW);

        assert!(store.set_on(id, false, NOW + 20));
        assert_eq!(store.get(id).unwrap().memory.since, NOW);
        store.get_mut(id).unwrap().memory.off_by_limit = true;
        assert!(store.set_on(id, true, NOW + 30));
        let entry = store.get(id).unwrap();
        assert!(entry.automation.on && !entry.memory.off_by_limit);
        assert_eq!(entry.memory.since, NOW + 30);

        // The editor's switch does the same.
        store.set_on(id, false, NOW + 40);
        let edited = Automation {
            id,
            ..tests_at_nine()
        };
        store.change(edited, NOW + 50);
        assert_eq!(store.get(id).unwrap().memory.since, NOW + 50);
        assert!(!store.set_on(99, true, NOW));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release("automations.json", |path| {
            let runs = Runs::load_from(path.with_file_name("none.json"));
            Store::load_from(path, &runs).save().unwrap();
        });
    }
}
