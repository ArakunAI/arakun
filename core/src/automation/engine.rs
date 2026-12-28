//! Every automation of one computer at work: what the tick of the app and the
//! server's loop share. The host says what is known and starts the steps; the
//! engine decides, saves before anything runs, and keeps the line.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::limits::{
    Admit, Live, MOST_PER_HOUR, Stage, admit, counts, next_in_line, turned_off, usage_skips,
};
use super::{
    Active, Automation, Cause, Checks, Entry, Event, EventKind, Facts, Firing, Invalid, Memory,
    Outcome, Place, Repeat, Run, RunState, Runner, Runs, Skip, StepEnd, Store, Trigger, check,
    move_old,
};
use crate::t;

/// What the engine asks its host about, besides starting the steps.
pub trait Host: Runner {
    /// The folder the steps of `run`, one of `a`, work in. An error says why
    /// there is none and fails the run.
    fn folder(
        &mut self,
        run: &Run,
        a: &Automation,
        event: Option<&Event>,
    ) -> Result<Folder, NoFolder>;

    /// Whether the plan the agent of `a` uses is nearly used
    /// (`limits::nearly_used`).
    fn nearly_used(&self, a: &Automation) -> bool;

    /// The person's number of agents at once.
    fn at_once(&self) -> usize;

    fn now(&self) -> u64;
}

/// Where a run's steps work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    /// They need none: they show notices or merge.
    None,
    At(PathBuf),
    /// It is being made. The host says how that went with
    /// [`Engine::folder_made`]; the run goes on meanwhile and starts no step.
    Making,
}

/// Why a run has no folder to work in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoFolder {
    /// Something is wrong, in the reader's words: the run fails.
    Failed(String),
    /// Nothing is wrong, but it may not start.
    Skipped(Skip),
}

impl From<String> for NoFolder {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// What the person may want to hear, for the host to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// A run ended. The automation is as it was when the run began.
    Ended {
        automation: Box<Automation>,
        run: Box<Run>,
    },
    /// It ran too often and is off now (`limits::turned_off`).
    TurnedOff { id: u64, name: String },
}

/// Why [`Engine::run_now`] ran nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotRun {
    /// The system's reason why it could not be saved.
    NotSaved(String),
    /// It may not run, in the reader's words.
    Refused(String),
}

impl NotRun {
    pub fn why(self) -> String {
        let (Self::NotSaved(why) | Self::Refused(why)) = self;
        why
    }
}

#[derive(Debug)]
pub struct Engine {
    store: Store,
    runs: Runs,
    /// The runs at work, in the order they began.
    active: Vec<Active>,
    /// What runs in line are about. After a restart it comes from the facts,
    /// except for a run by hand, which goes without.
    events: HashMap<u64, Event>,
    news: Vec<News>,
    /// Goes up with everything a list or a history shows.
    changes: u64,
}

impl Engine {
    /// Reads the files and moves the ones of 0.51 over, once. The error is
    /// about that move: nothing is lost, and the next start tries again.
    pub fn load(now: u64) -> (Self, Option<String>) {
        let runs = Runs::load();
        let store = Store::load(&runs);
        let state = crate::paths::state_file();
        let rules = crate::paths::store(crate::paths::RULES);
        Self::moved(store, runs, &state, &rules, now)
    }

    fn moved(
        mut store: Store,
        mut runs: Runs,
        state: &Path,
        rules: &Path,
        now: u64,
    ) -> (Self, Option<String>) {
        let moved = move_old(&mut store, &mut runs, state, rules, now);
        // Moved but not saved is `unsaved`, which has its own notice.
        let why = moved.err().filter(|_| !store.moved());
        (Self::new(store, runs), why)
    }

    pub fn new(store: Store, runs: Runs) -> Self {
        Self {
            store,
            runs,
            active: Vec::new(),
            events: HashMap::new(),
            news: Vec::new(),
            changes: 0,
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn runs(&self) -> &Runs {
        &self.runs
    }

    pub fn active(&self) -> &[Active] {
        &self.active
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// What happened since the last call, oldest first.
    pub fn take_news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.news)
    }

    /// A save failed: nothing starts until one works.
    pub fn unsaved(&self) -> bool {
        self.store.unsaved || self.runs.unsaved
    }

    /// Tries a save that failed again.
    pub fn save(&mut self) -> Result<(), String> {
        if self.store.unsaved {
            self.store.save()?;
        }
        if self.runs.unsaved {
            self.runs.save()?;
        }
        Ok(())
    }

    fn changed(&mut self) {
        self.changes += 1;
    }

    /// The automations whose events have to be read, each as one that is on:
    /// those that are, and those with a run in line that [`Engine::unsure`]
    /// holds, as a `once` automation is off by then.
    pub fn watching(&self) -> Vec<Automation> {
        let unsure = |id| {
            self.runs
                .line()
                .any(|r| r.automation == id && self.unsure(r))
        };
        self.store
            .iter()
            .map(|e| &e.automation)
            .filter(|a| a.on || unsure(a.id))
            .map(|a| Automation {
                on: true,
                ..a.clone()
            })
            .collect()
    }

    /// Whether `run`, in line since before a restart, waits on checks that
    /// passed then. The pull request may have changed since, so it is held
    /// until the facts show it ([`Engine::settle`]).
    fn unsure(&self, run: &Run) -> bool {
        run.cause.checks_passed().is_some() && !self.events.contains_key(&run.id)
    }

    /// Lets the runs go on whose pull request is still at the commit that
    /// passed, and skips those where it is not. A merge is of that commit or
    /// of none.
    fn settle(&mut self, facts: &Facts) {
        let unsure = self.runs.line().filter(|r| self.unsure(r));
        for run in unsure.cloned().collect::<Vec<_>>() {
            let Some((repo, number, sha)) = run.cause.checks_passed() else {
                continue;
            };
            // Not read yet.
            let Some(pull) = facts.pull(repo, number) else {
                continue;
            };
            if pull.checks == Checks::Passed && sha == Some(pull.head.as_str()) {
                let event = Event::pull(EventKind::ChecksPass, pull);
                self.events.insert(run.id, event);
                continue;
            }
            let why = Skip::Other(t!("automations-skipped-changed").to_string());
            let skipped = Run::skipped(run.id, run.automation, run.cause, why, run.started);
            let _ = self.runs.put(skipped);
            self.changed();
        }
    }

    // ---- the list ----

    /// Adds `a` and gives its id. It counts at once, also when it could not be
    /// saved yet: [`Engine::unsaved`] tells.
    pub fn add(&mut self, a: Automation, now: u64) -> Result<u64, Invalid> {
        a.validate()?;
        let id = self.store.add(a, now);
        let _ = self.store.save();
        self.changed();
        Ok(id)
    }

    /// Replaces the automation with `a`'s id. False when there is none.
    pub fn change(&mut self, a: Automation, now: u64) -> Result<bool, Invalid> {
        a.validate()?;
        let (id, on) = (a.id, a.on);
        let done = self.store.change(a, now);
        if done {
            let _ = self.store.save();
            if !on {
                self.drop_line(id, now);
            }
            self.changed();
        }
        Ok(done)
    }

    /// Turned off, its runs in line go too. The ones at work go on.
    pub fn set_on(&mut self, id: u64, on: bool, now: u64) -> bool {
        let done = self.store.set_on(id, on, now);
        if done {
            let _ = self.store.save();
            if !on {
                self.drop_line(id, now);
            }
            self.changed();
        }
        done
    }

    /// Removes it with its history. A session or a command it started goes on
    /// as the person's own.
    pub fn remove(&mut self, id: u64) -> bool {
        if self.store.remove(id).is_none() {
            return false;
        }
        let _ = self.store.save();
        self.active.retain(|a| a.automation().id != id);
        let gone: Vec<u64> = self.runs.of(id).map(|r| r.id).collect();
        self.events.retain(|run, _| !gone.contains(run));
        if self.runs.forget(id) {
            let _ = self.runs.save();
        }
        self.changed();
        true
    }

    fn drop_line(&mut self, id: u64, now: u64) {
        let line: Vec<Run> = self
            .runs
            .line()
            .filter(|r| r.automation == id)
            .cloned()
            .collect();
        for run in line {
            self.stop_queued(run, now);
        }
    }

    fn stop_queued(&mut self, run: Run, now: u64) {
        self.events.remove(&run.id);
        let _ = self.runs.put(Run {
            state: RunState::Stopped,
            ended: Some(now),
            ..run
        });
    }

    // ---- runs ----

    /// One look at every automation: fires the ones whose moment came, as far
    /// as the limits let them, and starts what waits in line.
    pub fn tick(&mut self, facts: &Facts, host: &mut dyn Host) {
        if self.save().is_err() {
            return;
        }
        let now = host.now();
        if self.runs.tidy(now) {
            let _ = self.runs.save();
            self.changed();
        }
        let ids: Vec<u64> = self.store.iter().map(|e| e.automation.id).collect();
        for id in ids {
            self.check_one(id, facts, host);
            if self.unsaved() {
                return;
            }
        }
        self.next(facts, host);
    }

    fn check_one(&mut self, id: u64, facts: &Facts, host: &mut dyn Host) {
        let now = host.now();
        let Some(before) = self.store.get(id).cloned() else {
            return;
        };
        // A server's own Arakun runs that one.
        if before.automation.place != Place::ThisComputer {
            return;
        }
        let entry = self.store.get_mut(id).expect("it was there");
        match check(&entry.automation, &mut entry.memory, facts, now) {
            Outcome::Wait(note) => {
                // The line alone is not worth a write: the next start says it
                // again.
                let same = Memory {
                    note,
                    ..before.memory.clone()
                };
                if entry.memory != same {
                    self.save_entry(before);
                } else if same.note != before.memory.note {
                    self.changed();
                }
            }
            Outcome::Ended => {
                if entry.automation.on {
                    entry.automation.on = false;
                    entry.memory.ended = true;
                    self.save_entry(before);
                }
            }
            Outcome::Skip { why, at } => {
                if self.save_entry(before) {
                    let run = Run::skipped(self.runs.next_id(), id, Cause::Schedule, why, at);
                    let _ = self.runs.put(run);
                }
            }
            Outcome::Fire(firings) => self.fire(before, firings, host),
        }
    }

    /// Saves the store. When that fails the automation goes back to `before`,
    /// so the next check finds the same again.
    fn save_entry(&mut self, before: Entry) -> bool {
        self.changed();
        let saved = self.store.save().is_ok();
        if !saved && let Some(entry) = self.store.get_mut(before.automation.id) {
            *entry = before;
        }
        saved
    }

    fn fire(&mut self, before: Entry, firings: Vec<Firing>, host: &mut dyn Host) {
        let (id, now) = (before.automation.id, host.now());
        let nearly_used = host.nearly_used(&before.automation);
        let mut live = self.live(host);
        let mut admitted = Vec::new();
        for firing in firings {
            let entry = self.store.get_mut(id).expect("it was just checked");
            let (a, memory) = (&mut entry.automation, &mut entry.memory);
            let at_once = host.at_once();
            let admit = admit(a, memory, &firing.cause, &live, at_once, nearly_used, now);
            let mut run = Run::new(self.runs.next_id(), a, firing.cause.clone(), now);
            match &admit {
                Admit::Start => {
                    let mut started = Live::in_line(a, &run, nearly_used);
                    (started.stage, started.held) = (Stage::Running, false);
                    live.push(started);
                }
                Admit::Queue => live.push(Live::in_line(a, &run, nearly_used)),
                Admit::Skip(why) => {
                    run = Run::skipped(run.id, id, firing.cause.clone(), why.clone(), now);
                }
                Admit::TurnedOff => {
                    self.news.push(News::TurnedOff {
                        id,
                        name: a.name.clone(),
                    });
                    break;
                }
            }
            admitted.push((run, firing, admit));
        }
        if !self.save_entry(before.clone()) {
            // It didn't run too often after all: nothing ran, and the next
            // check counts again.
            self.news
                .retain(|n| !matches!(n, News::TurnedOff { id: i, .. } if *i == id));
            return;
        }
        for at in 0..admitted.len() {
            let (run, firing, admit) = admitted[at].clone();
            let done = match admit {
                Admit::Start => self.begin(run, before.automation.clone(), firing.event, host),
                Admit::Queue => self.queue(run, firing.event),
                // A skip that is not on disk is in memory for the next save.
                _ => self.runs.put(run).or(Ok(())),
            };
            if done.is_err() {
                return self.take_back(before, &admitted[at..]);
            }
        }
    }

    /// The runs `left` did not get on disk, so they never happened: the
    /// automation forgets them, and fires again.
    fn take_back(&mut self, before: Entry, left: &[(Run, Firing, Admit)]) {
        let Some(entry) = self.store.get_mut(before.automation.id) else {
            return;
        };
        let memory = &mut entry.memory;
        for (_, firing, _) in left {
            match &firing.event {
                Some(event) => {
                    memory.fired.retain(|k| *k != event.key);
                    memory.recent.pop();
                }
                _ => {
                    memory.checked = before.memory.checked;
                    memory.fired = before.memory.fired.clone();
                }
            }
        }
        let _ = self.store.save();
    }

    fn queue(&mut self, run: Run, event: Option<Event>) -> Result<(), String> {
        let id = run.id;
        self.runs.put(run)?;
        if let Some(event) = event {
            self.events.insert(id, event);
        }
        self.changed();
        Ok(())
    }

    /// Begins `run`; an error means nothing ran.
    fn begin(
        &mut self,
        run: Run,
        a: Automation,
        event: Option<Event>,
        host: &mut dyn Host,
    ) -> Result<(), String> {
        let now = host.now();
        let mut active = Active::begin(run, a, event, now, &mut self.runs)?;
        let folder = match host.folder(active.run(), active.automation(), active.event()) {
            Ok(Folder::Making) => None,
            Ok(Folder::At(path)) => Some(Ok(Some(path))),
            Ok(Folder::None) => Some(Ok(None)),
            Err(why) => Some(Err(why)),
        };
        if let Some(folder) = folder {
            active.start(folder, host, &mut self.runs, now);
        }
        self.changed();
        self.keep(active);
        Ok(())
    }

    fn keep(&mut self, active: Active) {
        if active.is_over() {
            if matches!(active.run().state, RunState::Skipped(_)) {
                self.give_back(&active);
            }
            self.news.push(News::Ended {
                automation: Box::new(active.automation().clone()),
                run: Box::new(active.run().clone()),
            });
        } else {
            self.active.push(active);
        }
    }

    /// A run that may not start uses up nothing: strangers could turn an
    /// automation off with a few pull requests otherwise. It doesn't count for
    /// the hour, and an automation that runs once waits for the next event,
    /// unless it is about one pull request.
    fn give_back(&mut self, active: &Active) {
        let (run, Some(event)) = (active.run(), active.event()) else {
            return;
        };
        if !matches!(run.cause, Cause::Event { .. }) {
            return;
        }
        let Some(entry) = self.store.get_mut(run.automation) else {
            return;
        };
        let (a, memory) = (&mut entry.automation, &mut entry.memory);
        memory.recent.pop();
        if a.repeat == Repeat::Once && a.trigger.pull().is_none() {
            memory.pass_over(&event.key);
            a.on |= std::mem::take(&mut memory.ended);
        }
        let _ = self.store.save();
        self.changed();
    }

    /// Every run that has not ended, the ones at work first.
    fn live(&self, host: &dyn Host) -> Vec<Live> {
        let line = self.runs.line().filter_map(|run| {
            let a = &self.store.get(run.automation)?.automation;
            let mut live = Live::in_line(a, run, host.nearly_used(a));
            live.held |= self.unsure(run);
            Some(live)
        });
        self.active.iter().map(Active::live).chain(line).collect()
    }

    /// Starts the runs in line that can go now.
    fn next(&mut self, facts: &Facts, host: &mut dyn Host) {
        self.settle(facts);
        while !self.unsaved() {
            let live = self.live(host);
            let Some(at) = next_in_line(&live, host.at_once()) else {
                return;
            };
            let Some(run) = self
                .runs
                .line()
                .filter(|r| self.store.get(r.automation).is_some())
                .nth(at - self.active.len())
                .cloned()
            else {
                return;
            };
            let a = &self.store.get(run.automation).expect("filtered").automation;
            let a = a.clone();
            if usage_skips(&a, &run.cause, host.nearly_used(&a)) {
                self.events.remove(&run.id);
                let why = Skip::UsageNearLimit;
                let skipped = Run::skipped(run.id, run.automation, run.cause, why, run.started);
                let _ = self.runs.put(skipped);
                self.changed();
                continue;
            }
            let event = self.events.remove(&run.id).or_else(|| match &run.cause {
                Cause::Event { key, .. } => Event::find(key, facts),
                _ => None,
            });
            let id = run.id;
            if self.begin(run, a, event.clone(), host).is_err() {
                // It stays in line, and keeps what it is about.
                self.events.extend(event.map(|e| (id, e)));
                return;
            }
        }
    }

    /// Why an agent's session may not run automation `id`; None when it may,
    /// and for anyone else. A person runs one as they like. An agent is held
    /// to what holds for an event: not while it is off, and not by what the
    /// automation itself started, or it could go on forever.
    pub fn refuses(&self, id: u64, cause: &Cause, facts: &Facts) -> Option<String> {
        let Cause::Command {
            session: Some(session),
        } = cause
        else {
            return None;
        };
        let entry = self.store.get(id)?;
        if self.made(id, session, facts) {
            return Some(t!("automations-refused-own").to_string());
        }
        if entry.automation.on {
            return None;
        }
        Some(if entry.memory.off_by_limit {
            t!("automations-refused-limit", count = MOST_PER_HOUR).to_string()
        } else {
            t!("automations-refused-off").to_string()
        })
    }

    /// Whether a run of automation `id` made `session`. The host knows the
    /// sessions it has, the history the ones that are gone: what those left at
    /// work still carries their id.
    fn made(&self, id: u64, session: &str, facts: &Facts) -> bool {
        let known = facts.sessions.iter().find(|s| s.id == session);
        known.is_some_and(|s| s.by.is_some_and(|by| by.automation == id))
            || self.runs.of(id).flat_map(|r| &r.steps).any(|step| {
                step.session.as_deref() == Some(session)
                    || step.handed_over.iter().any(|old| old == session)
            })
    }

    /// Runs automation `id` because a person or an agent asked, for a person
    /// also when it is off, and gives the run's id. The run may be in line, or
    /// skipped while the last one is still going: its state says so.
    pub fn run_now(
        &mut self,
        id: u64,
        cause: Cause,
        event: Option<Event>,
        facts: &Facts,
        host: &mut dyn Host,
    ) -> Result<Option<u64>, NotRun> {
        self.save().map_err(NotRun::NotSaved)?;
        if let Some(why) = self.refuses(id, &cause, facts) {
            return Err(NotRun::Refused(why));
        }
        let now = host.now();
        let live = self.live(host);
        let Some(entry) = self.store.get_mut(id) else {
            return Ok(None);
        };
        let before = entry.clone();
        let nearly_used = host.nearly_used(&entry.automation);
        let (a, memory) = (&mut entry.automation, &mut entry.memory);
        let admit = admit(a, memory, &cause, &live, host.at_once(), nearly_used, now);
        let a = a.clone();
        // What it counts is on disk before it runs, as for an event.
        if *entry != before && !self.save_entry(before.clone()) {
            let why = self.store.save().err().unwrap_or_default();
            return Err(NotRun::NotSaved(why));
        }
        let run = Run::new(self.runs.next_id(), &a, cause.clone(), now);
        let run_id = run.id;
        let counted = counts(&cause);
        let done = match admit {
            Admit::Start => self.begin(run, a, event, host),
            Admit::Queue => self.queue(run, event),
            Admit::Skip(why) => {
                let done = self.runs.put(Run::skipped(run_id, id, cause, why, now));
                self.changed();
                done
            }
            Admit::TurnedOff => {
                self.news.push(News::TurnedOff {
                    id,
                    name: a.name.clone(),
                });
                return Err(NotRun::Refused(turned_off(&a.name)));
            }
        };
        if let Err(why) = done {
            // It never happened, so it does not count.
            if counted && let Some(entry) = self.store.get_mut(id) {
                entry.memory.recent = before.memory.recent;
                let _ = self.store.save();
            }
            return Err(NotRun::NotSaved(why));
        }
        Ok(Some(run_id))
    }

    /// The folder of run `run` is there, or why it is not: starts its first
    /// step. One that was stopped meanwhile stays so.
    pub fn folder_made(
        &mut self,
        run: u64,
        folder: Result<PathBuf, NoFolder>,
        facts: &Facts,
        host: &mut dyn Host,
    ) {
        self.with_run(run, facts, host, |active, host, runs, now| {
            active.start(folder.map(Some), host, runs, now);
        });
    }

    /// Step `step` of run `run` ended; starts the next step, or the next run.
    pub fn step_ended(
        &mut self,
        run: u64,
        step: usize,
        end: StepEnd,
        facts: &Facts,
        host: &mut dyn Host,
    ) {
        self.with_run(run, facts, host, |active, host, runs, now| {
            active.step_ended(step, end, host, runs, now);
        });
    }

    /// The agent of step `step` waits for the person, or works again.
    pub fn waits_on_you(
        &mut self,
        run: u64,
        step: usize,
        waits: bool,
        facts: &Facts,
        host: &mut dyn Host,
    ) {
        self.with_run(run, facts, host, |active, _, runs, _| {
            active.waits_on_you(step, waits, runs);
        });
    }

    /// Stops a run at work or in line. What its step started goes on; ending
    /// that is the host's.
    pub fn stop(&mut self, run: u64, facts: &Facts, host: &mut dyn Host) {
        let queued = self.runs.line().find(|r| r.id == run).cloned();
        if let Some(queued) = queued {
            self.stop_queued(queued, host.now());
            return self.changed();
        }
        self.with_run(run, facts, host, |active, _, runs, now| {
            active.stop(runs, now)
        });
    }

    fn with_run(
        &mut self,
        run: u64,
        facts: &Facts,
        host: &mut dyn Host,
        go: impl FnOnce(&mut Active, &mut dyn Host, &mut Runs, u64),
    ) {
        let Some(at) = self.active.iter().position(|a| a.run().id == run) else {
            return;
        };
        let mut active = self.active.remove(at);
        let before = active.run().clone();
        let now = host.now();
        go(&mut active, host, &mut self.runs, now);
        if *active.run() != before {
            self.changed();
        }
        if active.is_over() {
            self.keep(active);
        } else {
            self.active.insert(at, active);
        }
        self.next(facts, host);
    }

    /// The run whose step at work is session `session`: the run and the step.
    pub fn by_session(&self, session: &str) -> Option<(u64, usize)> {
        self.active.iter().find_map(|a| {
            let goes = a.at_work_in()?.session.as_deref() == Some(session);
            goes.then_some((a.run().id, a.step()?))
        })
    }

    /// Session `old` goes on as `new`.
    pub fn session_goes_on(&mut self, old: &str, new: &str) {
        let Some((run, _)) = self.by_session(old) else {
            return;
        };
        if let Some(active) = self.active.iter_mut().find(|a| a.run().id == run) {
            active.goes_on_in(new, &mut self.runs);
            self.changed();
        }
    }
}

impl Entry {
    /// When it runs next by its schedule or moment; None when it is off or
    /// waits for something else.
    pub fn next(&self) -> Option<u64> {
        let (a, memory) = (&self.automation, &self.memory);
        if !a.on {
            return None;
        }
        match &a.trigger {
            Trigger::Schedule(s) => s.next_after(memory.checked.max(memory.since)),
            Trigger::At { at } => memory.fired.is_empty().then_some(*at),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{
        ByRun, FailedRun, Job, PullFacts, SessionFacts, Started, Step, StepState,
    };
    use crate::schedule::Schedule;

    const T0: u64 = 1_800_000_000;

    /// Files of its own, gone at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("arakun-engine-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn engine(&self) -> Engine {
            let runs = Runs::load_from(self.0.join("runs.json"));
            let store = Store::load_from(self.0.join("automations.json"), &runs);
            Engine::new(store, runs)
        }

        /// Makes saving `file` fail, or work again.
        fn block(&self, file: &str, blocked: bool) {
            let (path, aside) = (self.0.join(file), self.0.join(format!("{file}.aside")));
            if blocked {
                let _ = std::fs::rename(&path, &aside);
                std::fs::create_dir_all(path.join("in the way")).unwrap();
            } else {
                std::fs::remove_dir_all(&path).unwrap();
                let _ = std::fs::rename(&aside, &path);
            }
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Agents and commands go on until the test ends them.
    struct Desk {
        now: u64,
        started: Vec<String>,
        events: Vec<Option<Event>>,
        folder: Result<Folder, NoFolder>,
        nearly_used: bool,
        at_once: usize,
    }

    impl Default for Desk {
        fn default() -> Self {
            Self {
                now: T0,
                started: Vec::new(),
                events: Vec::new(),
                folder: Ok(Folder::At("/work/app".into())),
                nearly_used: false,
                at_once: 3,
            }
        }
    }

    impl Desk {
        fn did(&mut self, job: &Job, what: String) {
            self.started.push(what);
            self.events.push(job.event.cloned());
        }
    }

    impl Runner for Desk {
        fn start_agent(
            &mut self,
            job: &Job,
            _: &str,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<Started, String> {
            self.did(job, format!("agent {}", job.automation.name));
            Ok(Started::Session(format!("s{}", job.run.id)))
        }

        fn run_command(
            &mut self,
            job: &Job,
            command: &str,
            _: &[(&'static str, String)],
        ) -> Result<Started, String> {
            self.did(job, format!("run {command}"));
            Ok(Started::Terminal("1".into()))
        }

        fn show_notice(&mut self, job: &Job, text: &str) -> Result<Started, String> {
            self.did(job, format!("notice {text}"));
            Ok(Started::Done)
        }

        fn merge(&mut self, job: &Job, method: &str) -> Result<Started, String> {
            self.did(job, format!("merge {method}"));
            Ok(Started::Going)
        }
    }

    impl Host for Desk {
        fn folder(
            &mut self,
            _: &Run,
            _: &Automation,
            _: Option<&Event>,
        ) -> Result<Folder, NoFolder> {
            self.folder.clone()
        }

        fn nearly_used(&self, _: &Automation) -> bool {
            self.nearly_used
        }

        fn at_once(&self) -> usize {
            self.at_once
        }

        fn now(&self) -> u64 {
            self.now
        }
    }

    fn command(text: &str) -> Step {
        Step::Run {
            command: text.into(),
        }
    }

    fn agent() -> Step {
        Step::Agent {
            prompt: "Look around".into(),
            agent: None,
            model: None,
        }
    }

    fn automation(name: &str, trigger: Trigger, steps: Vec<Step>) -> Automation {
        Automation {
            name: name.into(),
            repeat: trigger.default_repeat(),
            trigger,
            steps,
            project: Some("/work/app".into()),
            ..Default::default()
        }
    }

    fn ci() -> Trigger {
        Trigger::CiFailed {
            branch: "main".into(),
            project: Some("/work/app".into()),
        }
    }

    fn failures(ids: &[u64]) -> Facts {
        let failed = |id: &u64| FailedRun {
            project: "/work/app".into(),
            branch: "main".into(),
            id: *id,
            at: T0 + 5,
            sha: format!("sha{id}"),
            ..Default::default()
        };
        Facts {
            failed_runs: ids.iter().map(failed).collect(),
            ..Default::default()
        }
    }

    fn states(engine: &Engine, id: u64) -> Vec<RunState> {
        engine.runs().of(id).map(|r| r.state.clone()).collect()
    }

    #[test]
    fn a_schedule_fires_once_and_the_run_ends_with_its_command() {
        let dir = Dir::new("schedule");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let every = Trigger::Schedule(Schedule::Minutes { count: 5 });
        let id = engine
            .add(automation("Test", every, vec![command("make")]), T0)
            .unwrap();
        let none = Facts::default();
        engine.tick(&none, &mut desk);
        assert!(desk.started.is_empty());
        desk.now += 301;
        engine.tick(&none, &mut desk);
        engine.tick(&none, &mut desk);
        assert_eq!(desk.started, ["run make"]);
        let run = engine.active()[0].run().id;
        assert_eq!(engine.take_news(), []);

        let seen = engine.changes();
        engine.step_ended(run, 0, StepEnd::Exited(0), &none, &mut desk);
        assert!(engine.changes() > seen);
        assert!(engine.active().is_empty());
        let [News::Ended { run, .. }] = &engine.take_news()[..] else {
            panic!("one run ended");
        };
        assert_eq!(run.state, RunState::Done);
        // What another start of Arakun reads.
        let runs = dir.engine();
        let kept = runs.runs().of(id).next().unwrap();
        assert_eq!(
            (&kept.state, kept.steps[0].exit_code),
            (&RunState::Done, Some(0))
        );
    }

    #[test]
    fn nothing_runs_while_a_file_can_not_be_written() {
        for file in ["automations.json", "runs.json"] {
            let dir = Dir::new(&format!("unsaved-{file}"));
            let (mut engine, mut desk) = (dir.engine(), Desk::default());
            let id = engine
                .add(automation("CI", ci(), vec![command("fix")]), T0)
                .unwrap();
            dir.block(file, true);
            engine.tick(&failures(&[1, 2]), &mut desk);
            engine.tick(&failures(&[1, 2]), &mut desk);
            assert!(engine.unsaved(), "{file}");
            assert!(desk.started.is_empty(), "{file}");
            assert!(engine.runs().of(id).next().is_none(), "{file}");
            assert!(
                engine
                    .run_now(id, Cause::ByHand, None, &Facts::default(), &mut desk)
                    .is_err()
            );

            dir.block(file, false);
            engine.tick(&failures(&[1]), &mut desk);
            assert_eq!(desk.started, ["run fix"], "{file}");
        }
    }

    #[test]
    fn a_firing_that_is_taken_back_does_not_count_for_the_hour() {
        let dir = Dir::new("taken-back");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let id = engine
            .add(automation("CI", ci(), vec![command("fix")]), T0)
            .unwrap();
        for _ in 0..10 {
            dir.block("runs.json", true);
            engine.tick(&failures(&[1]), &mut desk);
            dir.block("runs.json", false);
            let _ = engine.save();
        }
        assert!(engine.store().get(id).unwrap().automation.on);
        engine.tick(&failures(&[1]), &mut desk);
        assert_eq!(desk.started, ["run fix"]);
    }

    #[test]
    fn more_agents_than_the_number_wait_in_line_and_follow() {
        let dir = Dir::new("line");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        desk.at_once = 1;
        let none = Facts::default();
        let ids: Vec<u64> = ["A", "B", "C"]
            .iter()
            .map(|n| {
                let a = automation(n, Trigger::ByHand, vec![agent()]);
                engine.add(a, T0).unwrap()
            })
            .collect();
        for id in &ids {
            engine
                .run_now(*id, Cause::ByHand, None, &Facts::default(), &mut desk)
                .unwrap();
        }
        assert_eq!(desk.started, ["agent A"]);
        assert_eq!(states(&engine, ids[1]), [RunState::Queued]);

        // One that waits on the person gives its place up.
        let (run, step) = engine.by_session("s1").unwrap();
        engine.waits_on_you(run, step, true, &none, &mut desk);
        assert_eq!(desk.started, ["agent A", "agent B"]);
        engine.stop(2, &none, &mut desk);
        assert_eq!(desk.started, ["agent A", "agent B", "agent C"]);
        assert_eq!(states(&engine, ids[1]), [RunState::Stopped]);
    }

    #[test]
    fn a_run_in_line_goes_with_its_automation() {
        let dir = Dir::new("drop-line");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        desk.at_once = 1;
        let none = Facts::default();
        let mut add = |engine: &mut Engine, name: &str| {
            let a = automation(name, Trigger::ByHand, vec![agent()]);
            let id = engine.add(a, T0).unwrap();
            engine
                .run_now(id, Cause::ByHand, None, &Facts::default(), &mut desk)
                .unwrap();
            id
        };
        let first = add(&mut engine, "A");
        let off = add(&mut engine, "B");
        let gone = add(&mut engine, "C");
        assert!(engine.set_on(off, false, T0 + 1));
        assert!(engine.remove(gone));
        assert_eq!(states(&engine, off), [RunState::Stopped]);
        assert_eq!(states(&engine, gone), []);
        engine.step_ended(1, 0, StepEnd::Done, &none, &mut desk);
        assert_eq!(desk.started, ["agent A"]);
        // One at work is let go too, and never written again.
        engine
            .run_now(first, Cause::ByHand, None, &Facts::default(), &mut desk)
            .unwrap();
        assert!(engine.remove(first));
        assert!(engine.active().is_empty());
        assert_eq!(engine.runs().iter().count(), 1);
    }

    #[test]
    fn a_once_automation_turns_off_and_its_run_in_line_still_goes() {
        let dir = Dir::new("once");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let watch = Trigger::SessionDone {
            id: "s".into(),
            title: "Deploy".into(),
        };
        let id = engine
            .add(automation("Once", watch, vec![agent()]), T0)
            .unwrap();
        assert_eq!(
            engine.store().get(id).unwrap().automation.repeat,
            Repeat::Once
        );
        let session = |working| Facts {
            sessions: vec![SessionFacts {
                id: "s".into(),
                working,
                by: None,
            }],
            ..Default::default()
        };
        desk.nearly_used = true;
        engine.tick(&session(true), &mut desk);
        engine.tick(&session(false), &mut desk);
        engine.tick(&session(false), &mut desk);
        assert!(!engine.store().get(id).unwrap().automation.on);
        assert_eq!(states(&engine, id), [RunState::Queued]);
        // The plan has room again, after a restart too.
        let mut engine = dir.engine();
        desk.nearly_used = false;
        engine.tick(&Facts::default(), &mut desk);
        assert_eq!(desk.started, ["agent Once"]);
        assert_eq!(desk.events[0].as_ref().unwrap().key, "session:s:done");
    }

    #[test]
    fn a_seventh_event_in_an_hour_turns_it_off_and_says_so_once() {
        let dir = Dir::new("loop");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let notice = Step::Notify { text: "x".into() };
        let id = engine
            .add(automation("Loop", ci(), vec![notice]), T0)
            .unwrap();
        for failure in 1..=8 {
            engine.tick(&failures(&[failure]), &mut desk);
        }
        let news = engine.take_news();
        let off = news.iter().filter(|n| matches!(n, News::TurnedOff { .. }));
        let name = "Loop".to_string();
        assert_eq!(off.collect::<Vec<_>>(), [&News::TurnedOff { id, name }]);
        assert!(!engine.store().get(id).unwrap().automation.on);
        assert_eq!(desk.started.len(), 6);
    }

    #[test]
    fn an_environment_that_is_gone_fails_the_run() {
        let dir = Dir::new("gone");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        desk.folder = Err("Its environment is gone".to_string().into());
        let id = engine
            .add(
                automation("Test", Trigger::ByHand, vec![command("make")]),
                T0,
            )
            .unwrap();
        engine
            .run_now(id, Cause::ByHand, None, &Facts::default(), &mut desk)
            .unwrap();
        assert!(desk.started.is_empty());
        let failed = RunState::Failed("Its environment is gone".into());
        assert_eq!(states(&engine, id), [failed]);
        assert!(matches!(engine.take_news()[..], [News::Ended { .. }]));
    }

    #[test]
    fn a_run_waits_for_the_environment_made_for_it() {
        let dir = Dir::new("making");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        desk.folder = Ok(Folder::Making);
        let steps = vec![command("make")];
        let id = engine
            .add(automation("Test", Trigger::ByHand, steps), T0)
            .unwrap();
        let facts = Facts::default();
        let run = |engine: &mut Engine, desk: &mut Desk| {
            let run = engine.run_now(id, Cause::ByHand, None, &facts, desk);
            run.unwrap().unwrap()
        };
        let first = run(&mut engine, &mut desk);
        assert!(desk.started.is_empty());
        assert_eq!(states(&engine, id), [RunState::Running]);
        engine.folder_made(first, Ok("/work/new".into()), &facts, &mut desk);
        assert_eq!(desk.started, ["run make"]);
        assert_eq!(engine.active()[0].folder(), Some(Path::new("/work/new")));
        // Word that comes twice starts nothing twice.
        engine.folder_made(first, Ok("/work/new".into()), &facts, &mut desk);
        assert_eq!(desk.started.len(), 1);
        engine.step_ended(first, 0, StepEnd::Exited(0), &facts, &mut desk);

        // Stopped while git works: nothing starts once it is there.
        let second = run(&mut engine, &mut desk);
        engine.stop(second, &facts, &mut desk);
        engine.folder_made(second, Ok("/work/new-2".into()), &facts, &mut desk);
        assert_eq!(desk.started.len(), 1);

        let third = run(&mut engine, &mut desk);
        engine.folder_made(
            third,
            Err(NoFolder::Failed("disk full".into())),
            &facts,
            &mut desk,
        );
        assert_eq!(
            states(&engine, id),
            [
                RunState::Failed("disk full".into()),
                RunState::Stopped,
                RunState::Done
            ]
        );
    }

    #[test]
    fn a_run_by_hand_while_the_last_one_goes_is_skipped_and_named() {
        let dir = Dir::new("again");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let id = engine
            .add(
                automation("Test", Trigger::ByHand, vec![command("make")]),
                T0,
            )
            .unwrap();
        let mut run = || {
            engine
                .run_now(id, Cause::ByHand, None, &Facts::default(), &mut desk)
                .unwrap()
                .unwrap()
        };
        let (first, second) = (run(), run());
        assert_ne!(first, second);
        let again = engine.runs().get(second).unwrap();
        assert_eq!(again.state, RunState::Skipped(Skip::StillRunning));
        assert_eq!(desk.started, ["run make"]);
        let gone = engine.run_now(99, Cause::ByHand, None, &Facts::default(), &mut desk);
        assert_eq!(gone, Ok(None));
    }

    #[test]
    fn a_merge_gets_the_commit_whose_checks_passed() {
        let dir = Dir::new("merge");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let green = Trigger::PrChecksPass {
            repo: "ArakunAI/arakun".into(),
            number: 64,
        };
        let method = "squash".to_string();
        let steps = vec![Step::Merge { method }, command("deploy")];
        engine.add(automation("Merge", green, steps), T0).unwrap();
        let facts = Facts {
            pulls: vec![PullFacts {
                repo: "ArakunAI/arakun".into(),
                number: 64,
                head: "abc".into(),
                open: true,
                checks: Checks::Passed,
                mergeable: "MERGEABLE".into(),
                review: "APPROVED".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        engine.tick(&facts, &mut desk);
        assert_eq!(desk.started, ["merge squash"]);
        assert_eq!(desk.events[0].as_ref().unwrap().sha, "abc");
        let run = engine.active()[0].run().id;
        let why = "conflicts".to_string();
        engine.step_ended(run, 0, StepEnd::Failed(why), &facts, &mut desk);
        assert_eq!(desk.started, ["merge squash"]);
        let run = engine.runs().get(run).unwrap();
        assert_eq!(run.steps[0].state, StepState::Failed("conflicts".into()));
    }

    #[test]
    fn a_session_handed_over_keeps_its_run() {
        let dir = Dir::new("hand-over");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let id = engine
            .add(automation("Ask", Trigger::ByHand, vec![agent()]), T0)
            .unwrap();
        engine
            .run_now(id, Cause::ByHand, None, &Facts::default(), &mut desk)
            .unwrap();
        engine.session_goes_on("s1", "other");
        assert_eq!(engine.by_session("s1"), None);
        assert_eq!(engine.by_session("other"), Some((1, 0)));
    }

    #[test]
    fn what_can_not_run_is_refused() {
        let dir = Dir::new("refused");
        let mut engine = dir.engine();
        let mut a = automation("Test", Trigger::ByHand, Vec::new());
        assert_eq!(engine.add(a.clone(), T0), Err(Invalid::NoSteps));
        a.steps.push(command("make"));
        a.id = engine.add(a.clone(), T0).unwrap();
        a.name = "  ".into();
        assert_eq!(engine.change(a, T0), Err(Invalid::NoName));
        assert_eq!(
            engine.store().iter().next().unwrap().automation.name,
            "Test"
        );
    }

    #[test]
    fn the_old_files_are_moved_once() {
        let dir = Dir::new("moved");
        let (state, rules) = (dir.0.join("state.json"), dir.0.join("rules.json"));
        let old =
            r#"{"projects":[{"path":"/work/app","automations":[{"name":"Tests","body":"make"}]}]}"#;
        std::fs::write(&state, "{ not json").unwrap();
        let load = || {
            let Engine { store, runs, .. } = dir.engine();
            Engine::moved(store, runs, &state, &rules, T0)
        };
        let (engine, why) = load();
        assert!(why.is_some());
        assert_eq!(engine.store().iter().count(), 0);
        std::fs::write(&state, old).unwrap();
        for _ in 0..2 {
            let (engine, why) = load();
            assert_eq!(why, None);
            assert_eq!(engine.store().iter().count(), 1);
        }
    }

    fn by_session(session: &str) -> Cause {
        Cause::Command {
            session: Some(session.into()),
        }
    }

    /// The seventh run an agent asks for turns it off, as a seventh event does.
    #[test]
    fn an_agents_runs_count_for_the_hour() {
        let dir = Dir::new("agent-hour");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let facts = Facts::default();
        let notice = Step::Notify { text: "x".into() };
        let a = automation("Loop", Trigger::ByHand, vec![notice]);
        let id = engine.add(a, T0).unwrap();
        let mut run =
            |engine: &mut Engine, cause| engine.run_now(id, cause, None, &facts, &mut desk);
        for _ in 0..3 {
            assert!(run(&mut engine, by_session("other")).is_ok());
        }
        // Another start of Arakun counts on.
        let mut engine = dir.engine();
        for _ in 0..3 {
            assert!(run(&mut engine, by_session("other")).is_ok());
            // A person's are not counted.
            assert!(run(&mut engine, Cause::ByHand).is_ok());
            assert!(run(&mut engine, Cause::Command { session: None }).is_ok());
        }
        engine.take_news();
        let why = "Loop ran 6 times in an hour and was turned off.".to_string();
        assert_eq!(
            run(&mut engine, by_session("other")),
            Err(NotRun::Refused(why))
        );
        let name = "Loop".to_string();
        assert_eq!(engine.take_news(), [News::TurnedOff { id, name }]);
        assert!(!dir.engine().store().get(id).unwrap().automation.on);
        // It stays off for the agent, and not for the person.
        let why = "It ran 6 times in an hour and was turned off".to_string();
        assert_eq!(
            run(&mut engine, by_session("other")),
            Err(NotRun::Refused(why))
        );
        assert!(run(&mut engine, Cause::ByHand).is_ok());
    }

    #[test]
    fn an_agent_runs_none_that_is_off() {
        let dir = Dir::new("agent-off");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let facts = Facts::default();
        let a = automation("Test", Trigger::ByHand, vec![command("make")]);
        let id = engine.add(a, T0).unwrap();
        engine.set_on(id, false, T0);
        let ran = engine.run_now(id, by_session("other"), None, &facts, &mut desk);
        assert_eq!(ran, Err(NotRun::Refused("It is turned off".into())));
        assert_eq!(states(&engine, id), []);
        assert!(desk.started.is_empty());
        let person = Cause::Command { session: None };
        assert!(engine.run_now(id, person, None, &facts, &mut desk).is_ok());
        assert_eq!(desk.started, ["run make"]);
    }

    #[test]
    fn a_session_can_not_run_the_automation_that_made_it() {
        let dir = Dir::new("agent-own");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let none = Facts::default();
        let id = engine
            .add(automation("Ask", Trigger::ByHand, vec![agent()]), T0)
            .unwrap();
        let other = engine
            .add(automation("Other", Trigger::ByHand, vec![agent()]), T0)
            .unwrap();
        engine
            .run_now(id, Cause::ByHand, None, &none, &mut desk)
            .unwrap();
        // Handed over meanwhile, and ended: a process it left has the old id.
        engine.session_goes_on("s1", "s1b");
        engine.step_ended(1, 0, StepEnd::Done, &none, &mut desk);
        let own = Err(NotRun::Refused(
            "This automation started the session that asks".into(),
        ));
        // The history tells, also after a restart and with the session gone.
        let mut engine = dir.engine();
        for session in ["s1", "s1b"] {
            let ran = engine.run_now(id, by_session(session), None, &none, &mut desk);
            assert_eq!(ran, own, "{session}");
        }
        // One whose run is no longer in the history: the session tells.
        let by = ByRun {
            run: 900,
            automation: id,
        };
        let facts = Facts {
            sessions: vec![SessionFacts {
                id: "old".into(),
                working: true,
                by: Some(by),
            }],
            ..Default::default()
        };
        let ran = engine.run_now(id, by_session("old"), None, &facts, &mut desk);
        assert_eq!(ran, own);
        assert_eq!(engine.runs().of(id).count(), 1);
        // Another automation it may run, and another session may run this one.
        assert!(
            engine
                .run_now(other, by_session("s1"), None, &none, &mut desk)
                .is_ok()
        );
        assert!(
            engine
                .run_now(id, by_session("mine"), None, &none, &mut desk)
                .is_ok()
        );
    }

    #[test]
    fn an_agents_run_that_is_not_saved_does_not_count() {
        let dir = Dir::new("agent-unsaved");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let facts = Facts::default();
        let a = automation("Test", Trigger::ByHand, vec![command("make")]);
        let id = engine.add(a, T0).unwrap();
        for file in ["automations.json", "runs.json"] {
            dir.block(file, true);
            let ran = engine.run_now(id, by_session("other"), None, &facts, &mut desk);
            assert!(matches!(ran, Err(NotRun::NotSaved(_))), "{file}: {ran:?}");
            dir.block(file, false);
            engine.save().unwrap();
        }
        assert!(desk.started.is_empty());
        let entry = engine.store().get(id).unwrap();
        assert_eq!(entry.memory.recent, [0u64; 0]);
    }

    fn pull_at(head: &str, checks: Checks) -> Facts {
        Facts {
            pulls: vec![PullFacts {
                repo: "ArakunAI/arakun".into(),
                number: 64,
                head: head.into(),
                open: true,
                checks,
                mergeable: "MERGEABLE".into(),
                review: "APPROVED".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// A run that merges #64 once an agent looked, in line when Arakun closed:
    /// its checks passed on `abc`. Gives the automation's id.
    fn closed_in_line(dir: &Dir) -> u64 {
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        desk.at_once = 1;
        let first = automation("First", Trigger::ByHand, vec![agent()]);
        let first = engine.add(first, T0).unwrap();
        let none = Facts::default();
        engine
            .run_now(first, Cause::ByHand, None, &none, &mut desk)
            .unwrap();
        let green = Trigger::PrChecksPass {
            repo: "ArakunAI/arakun".into(),
            number: 64,
        };
        let method = "squash".to_string();
        let steps = vec![Step::Merge { method }, agent()];
        let id = engine.add(automation("Merge", green, steps), T0).unwrap();
        engine.tick(&pull_at("abc", Checks::Passed), &mut desk);
        assert_eq!(states(&engine, id), [RunState::Queued]);
        assert_eq!(desk.started, ["agent First"]);
        id
    }

    #[test]
    fn a_run_in_line_over_a_restart_merges_the_commit_that_passed() {
        let dir = Dir::new("restart-same");
        let id = closed_in_line(&dir);
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        // Not known yet: it waits, holds up no other, and is read.
        let other = automation("Other", Trigger::ByHand, vec![agent()]);
        let other = engine.add(other, T0).unwrap();
        let none = Facts::default();
        engine.tick(&none, &mut desk);
        engine
            .run_now(other, Cause::ByHand, None, &none, &mut desk)
            .unwrap();
        assert_eq!(desk.started, ["agent Other"]);
        assert_eq!(states(&engine, id), [RunState::Queued]);
        assert!(engine.watching().iter().any(|a| a.id == id && a.on));

        engine.tick(&pull_at("abc", Checks::Passed), &mut desk);
        assert_eq!(desk.started, ["agent Other", "merge squash"]);
        assert_eq!(desk.events[1].as_ref().unwrap().sha, "abc");
        assert!(!engine.watching().iter().any(|a| a.id == id));
    }

    #[test]
    fn a_run_in_line_over_a_restart_never_merges_another_commit() {
        for (now, saved) in [
            (pull_at("def", Checks::Passed), true),
            (pull_at("abc", Checks::Failed), true),
            (pull_at("abc", Checks::Running), true),
            // From a file that does not have the commit.
            (pull_at("abc", Checks::Passed), false),
        ] {
            let dir = Dir::new("restart-other");
            let id = closed_in_line(&dir);
            if !saved {
                let path = dir.0.join("runs.json");
                let runs = std::fs::read_to_string(&path).unwrap();
                let without = runs.replace(":checks-pass:abc", ":checks-pass");
                assert_ne!(runs, without);
                std::fs::write(&path, without).unwrap();
            }
            let (mut engine, mut desk) = (dir.engine(), Desk::default());
            engine.tick(&now, &mut desk);
            assert!(desk.started.is_empty(), "{now:?}");
            let why = "The pull request may have changed since its checks passed";
            let skipped = RunState::Skipped(Skip::Other(why.into()));
            assert_eq!(states(&engine, id), [skipped]);
        }
    }

    fn stranger() -> NoFolder {
        NoFolder::Skipped(Skip::StrangersFork(Some(64)))
    }

    fn opened(numbers: std::ops::Range<u64>, at: u64) -> Facts {
        let pull = |number| PullFacts {
            repo: "o/r".into(),
            number,
            open: true,
            opened_at: at,
            ..Default::default()
        };
        Facts {
            pulls: numbers.map(pull).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_strangers_fork_is_skipped_without_a_word() {
        let dir = Dir::new("fork");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let look = Trigger::PrOpened {
            repo: "o/r".into(),
            by_others: false,
        };
        let id = engine
            .add(automation("Look", look, vec![agent()]), T0)
            .unwrap();
        // Known at once, and only after GitHub was asked.
        for (number, asked) in [(1, false), (2, true)] {
            desk.now += 10;
            desk.folder = if asked {
                Ok(Folder::Making)
            } else {
                Err(stranger())
            };
            let facts = opened(number..number + 1, desk.now - 1);
            engine.tick(&facts, &mut desk);
            if asked {
                let run = engine.active()[0].run().id;
                engine.folder_made(run, Err(stranger()), &facts, &mut desk);
            }
            let skipped = RunState::Skipped(Skip::StrangersFork(Some(64)));
            assert_eq!(states(&engine, id)[0], skipped);
            assert!(engine.active().is_empty());
        }
        for news in engine.take_news() {
            let News::Ended { automation, run } = news else {
                panic!("{news:?}");
            };
            assert_eq!(crate::automation::host::end_notice(&automation, &run), None);
        }
        assert!(desk.started.is_empty());
        // As written.
        assert_eq!(states(&dir.engine(), id).len(), 2);
    }

    #[test]
    fn forks_do_not_turn_an_automation_off() {
        let dir = Dir::new("forks");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let look = Trigger::PrOpened {
            repo: "o/r".into(),
            by_others: false,
        };
        let id = engine
            .add(automation("Look", look, vec![agent()]), T0)
            .unwrap();
        desk.folder = Err(stranger());
        for number in 1..20 {
            desk.now += 10;
            engine.tick(&opened(number..number + 1, desk.now - 1), &mut desk);
        }
        assert_eq!(states(&engine, id).len(), 19);
        assert!(engine.store().get(id).unwrap().automation.on);
        // The next one that counts still runs, and each fork was seen once.
        desk.folder = Ok(Folder::At("/work/app".into()));
        engine.tick(&opened(19..21, desk.now - 1), &mut desk);
        assert_eq!(desk.started, ["agent Look"]);
    }

    /// Watches CI on main for one failure; `failed` are the ids of the runs
    /// GitHub shows.
    fn once_ci_fails(engine: &mut Engine) -> u64 {
        let ci = Trigger::CiFailed {
            branch: "main".into(),
            project: Some("/work/app".into()),
        };
        let a = Automation {
            repeat: Repeat::Once,
            ..automation("Fix", ci, vec![agent()])
        };
        engine.add(a, T0).unwrap()
    }

    fn ci_failed(ids: &[u64], at: u64) -> Facts {
        let failed = |id: &u64| FailedRun {
            project: "/work/app".into(),
            branch: "main".into(),
            id: *id,
            at,
            url: format!("https://github.com/o/r/actions/runs/{id}"),
            ..Default::default()
        };
        Facts {
            failed_runs: ids.iter().map(failed).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_fork_does_not_use_up_an_automation_that_runs_once() {
        let dir = Dir::new("fork-once");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let id = once_ci_fails(&mut engine);
        let on = |engine: &Engine| engine.store().get(id).unwrap().automation.on;
        let at = T0 + 5;
        desk.now += 10;
        desk.folder = Ok(Folder::Making);
        engine.tick(&ci_failed(&[7], at), &mut desk);
        let run = engine.active()[0].run().id;
        // It fired, so it is off while GitHub is asked.
        engine.tick(&ci_failed(&[7], at), &mut desk);
        assert!(!on(&engine));
        engine.folder_made(run, Err(stranger()), &ci_failed(&[7], at), &mut desk);
        assert!(on(&engine));
        // Not on the same one again, also after a restart.
        let mut engine = dir.engine();
        engine.tick(&ci_failed(&[7], at), &mut desk);
        assert_eq!(states(&engine, id).len(), 1);
        desk.folder = Ok(Folder::At("/work/app".into()));
        engine.tick(&ci_failed(&[7, 8], at), &mut desk);
        assert_eq!(desk.started, ["agent Fix"]);
        engine.tick(&ci_failed(&[7, 8], at), &mut desk);
        assert!(!on(&engine));
    }

    #[test]
    fn a_fork_does_not_turn_on_what_the_person_turned_off() {
        let dir = Dir::new("fork-off");
        let (mut engine, mut desk) = (dir.engine(), Desk::default());
        let id = once_ci_fails(&mut engine);
        desk.now += 10;
        desk.folder = Ok(Folder::Making);
        let facts = ci_failed(&[7], T0 + 5);
        engine.tick(&facts, &mut desk);
        let run = engine.active()[0].run().id;
        engine.set_on(id, false, desk.now);
        engine.folder_made(run, Err(stranger()), &facts, &mut desk);
        assert!(!engine.store().get(id).unwrap().automation.on);
    }

    #[test]
    fn a_failed_ci_run_in_line_over_a_restart_can_still_be_checked() {
        let dir = Dir::new("restart-ci");
        let mut desk = Desk {
            at_once: 1,
            ..Default::default()
        };
        {
            let mut engine = dir.engine();
            let other = automation("Other", Trigger::ByHand, vec![agent()]);
            let other = engine.add(other, T0).unwrap();
            let none = Facts::default();
            engine
                .run_now(other, Cause::ByHand, None, &none, &mut desk)
                .unwrap();
            once_ci_fails(&mut engine);
            desk.now += 10;
            engine.tick(&ci_failed(&[7], T0 + 5), &mut desk);
            assert_eq!(desk.started, ["agent Other"]);
        }
        // CI is not read yet.
        dir.engine().tick(&Facts::default(), &mut desk);
        assert_eq!(desk.started, ["agent Other", "agent Fix"]);
        let event = desk.events[1].as_ref().unwrap();
        assert_eq!(event.run_url, "https://github.com/o/r/actions/runs/7");
    }
}
