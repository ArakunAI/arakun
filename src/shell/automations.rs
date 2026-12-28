//! Automations in the window: one tick over core's engine
//! (`crate::automation::Engine`), with the window as its host. What starts a
//! step is here: a session, a terminal, a notice, a merge.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, SharedString, Task, Window};

use super::Shell;
use super::island::Open;
use crate::agent::swarm::StoppedBy;
use crate::agent::{AgentKind, Setting, Thread, ThreadEvent, ThreadStatus, plan};
pub(super) use crate::automation::host::needs_folder;
use crate::automation::host::{Turn, end_notice, turn};
use crate::automation::sentence::{Draft, clock, reminder_title};
use crate::automation::{
    Automation, ByRun, Cause, Checks, Engine, Entry, Event, ExitFile, Facts, Folder, Host, Invalid,
    Job, News, NoFolder, NotRun, PullFacts, Repeat, Run, RunState, Runner, RunsIn, SessionFacts,
    Started, Step, StepEnd, Trigger, limits,
};
use crate::github::pr::{self, ItemRef};
use crate::island::AlertKind;
use crate::model::{self, Status, unix_now};
use crate::t;

/// How often the automations are checked; a run starts at most this late.
const TICK: Duration = Duration::from_secs(20);
/// The pull requests automations wait on are read again every this many ticks.
const PULLS_EVERY: u32 = 6;
/// How often a command step's terminal is asked whether the command ended.
const COMMAND_TICK: Duration = Duration::from_millis(500);

/// Tells a view that the list, a switch or a run changed: `cx.observe` it and
/// read the lists again. The number is only for telling two states apart.
pub(crate) struct AutomationsChanged(pub u64);

pub(super) struct Automations {
    /// Away only while it starts a step, which needs the whole window.
    pub(super) engine: Option<Engine>,
    pub(super) github: super::automation_github::FromGitHub,
    /// Those the paired servers run.
    pub(super) servers: super::automation_servers::ServerAutomations,
    changed: Entity<AutomationsChanged>,
    /// Sessions of runs whose turn ended with subagents still at work.
    left_working: Vec<String>,
    /// Why the automations of 0.51 were not moved, until it is told.
    not_moved: Option<String>,
    /// Why the last save failed, until one works.
    unsaved: Option<String>,
    /// The terminal each run works in now: of its command, or of the setup of
    /// its new environment.
    pub(super) terminals: HashMap<u64, (PathBuf, gpui::EntityId)>,
    ticks: u32,
}

impl Automations {
    pub(super) fn load(cx: &mut Context<Shell>) -> Self {
        let (engine, not_moved) = Engine::load(unix_now());
        Self {
            engine: Some(engine),
            github: Default::default(),
            servers: super::automation_servers::ServerAutomations::load(),
            changed: cx.new(|_| AutomationsChanged(0)),
            left_working: Vec::new(),
            not_moved,
            unsaved: None,
            terminals: HashMap::new(),
            ticks: 0,
        }
    }
}

impl Shell {
    pub(super) fn start_scheduler(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_automation_reads(cx);
        self._scheduler = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                // Also repaints the rail, so its reset countdowns keep counting.
                if this
                    .update_in(cx, |this, window, cx| {
                        this.automations_tick(window, cx);
                        this.watch_merges(cx);
                        this.clean_up_envs(window, cx);
                        this.housekeep(window, cx);
                        this.retire_idle(std::time::Instant::now(), cx);
                        // A worker can go without an event that says so, its
                        // environment removed outside Arakun: the starts in
                        // line for its place are looked at here too.
                        this.swarm_changed(window, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    // ---- what the views and the commands use ----

    /// Every automation this computer has, in the order they were added, each
    /// with what the engine remembers about it.
    pub(super) fn automations(&self) -> impl Iterator<Item = &Entry> {
        self.engine().into_iter().flat_map(|e| e.store().iter())
    }

    /// The automation with `id`, on this computer or on a paired server.
    pub(super) fn automation(&self, id: u64) -> Option<&Entry> {
        let mine = self.engine().and_then(|e| e.store().get(id));
        mine.or_else(|| self.automations.servers.entry(id))
    }

    /// Those a person means by an id or a name, which several can have. The
    /// id of a server's has its name or its id in front: `build-box:7`. An id
    /// wins over an automation called the same.
    pub(super) fn find_automations(&self, which: &str) -> Vec<&Entry> {
        let there = self.find_by_server(which);
        if !there.is_empty() {
            return there;
        }
        let mine = self.engine();
        let mut found = mine.map_or_else(Vec::new, |e| e.store().find(which));
        found.extend(self.find_on_servers(which));
        found
    }

    /// An automation's runs, newest first, wherever it is.
    pub(super) fn automation_history(&self, id: u64) -> impl Iterator<Item = &Run> {
        let mine = self.engine().into_iter();
        let mine = mine.flat_map(move |e| e.runs().of(id));
        mine.chain(self.automations.servers.history(id))
    }

    #[allow(dead_code)] // the `arakun automation` command
    pub(super) fn automation_last_run(&self, id: u64) -> Option<&Run> {
        self.automation_history(id).next()
    }

    pub(super) fn automation_run(&self, run: u64) -> Option<&Run> {
        let mine = self.engine().and_then(|e| e.runs().get(run));
        mine.or_else(|| self.automations.servers.run(run))
    }

    /// Observe it to hear when any of the above changed.
    pub(super) fn automations_changed(&self) -> &Entity<AutomationsChanged> {
        &self.automations.changed
    }

    /// Adds `a` and gives its id. It is listed at once; when it could not be
    /// saved the person is told, and it runs once a save works.
    pub(super) fn add_automation(
        &mut self,
        a: Automation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, Invalid> {
        let id = self.edit_automations(window, cx, |e, now| e.add(a, now))?;
        self.fetch_automation_pulls(cx);
        Ok(id)
    }

    /// Replaces the automation with `a`'s id. False when there is none.
    pub(super) fn change_automation(
        &mut self,
        a: Automation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, Invalid> {
        self.edit_automations(window, cx, |e, now| e.change(a, now))
    }

    /// Removes it with its history. What a run of it started goes on.
    pub(super) fn remove_automation(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_automations(window, cx, |e, _| Ok(e.remove(id))) == Ok(true)
    }

    /// Turned off, its runs in line go too; the ones at work go on. Of this
    /// computer, as the others here: [`Shell::switch_automation`] and its like
    /// also take a server's.
    pub(super) fn set_automation_on(
        &mut self,
        id: u64,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_automations(window, cx, |e, now| Ok(e.set_on(id, on, now))) == Ok(true)
    }

    /// Runs automation `id` now, also when it is off, and gives the run's id;
    /// None when there is no such automation. The run can be in line, or
    /// skipped because the last one still goes: [`Shell::automation_run`]
    /// tells. By hand, its session or terminal comes on screen. An error means
    /// it could not be saved or may not run, so nothing ran.
    pub(super) fn run_now(
        &mut self,
        id: u64,
        cause: Cause,
        event: Option<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<u64>, NotRun> {
        let show = cause == Cause::ByHand;
        self.with_engine(show, window, cx, |engine, facts, desk| {
            engine.run_now(id, cause, event, facts, desk)
        })
        .unwrap_or(Ok(None))
    }

    /// [`Shell::run_now`] by a person who is not at this computer: nothing
    /// comes on screen here. It is about what the trigger names, such as a
    /// branch's current head, which may have to be read from GitHub first.
    pub(super) fn run_from_afar(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<u64>, String>> {
        let event = self.event_for_run(id, None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let event = event.await?;
            this.update_in(cx, |this, window, cx| {
                this.with_engine(false, window, cx, |engine, facts, desk| {
                    engine.run_now(id, Cause::ByHand, event, facts, desk)
                })
                .unwrap_or(Ok(None))
                .map_err(NotRun::why)
            })
            .unwrap_or(Ok(None))
        })
    }

    /// Why an agent's session may not run automation `id` of this computer
    /// (`Engine::refuses`); None when it may, and for a person.
    pub(super) fn agent_refused(&self, id: u64, cause: &Cause, cx: &App) -> Option<String> {
        let engine = self.engine()?;
        engine.refuses(id, cause, &self.automation_facts(engine, cx))
    }

    /// Stops a run at work or in line. Its session or terminal stays open.
    pub(super) fn stop_automation_run(
        &mut self,
        run: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.automation_run(run).and_then(Run::session_at_work);
        let session = session.map(str::to_string);
        let terminal = self.automations.terminals.remove(&run);
        self.with_engine(false, window, cx, |engine, facts, desk| {
            engine.stop(run, facts, desk)
        });
        // The engine only notes it: the agent or the command still works.
        let environments = || self.projects.iter().flat_map(|p| &p.environments);
        let session = session.and_then(|id| {
            environments().find_map(|e| {
                let s = e.sessions.iter().find(|s| *s.id == *id)?;
                Some((e.path.clone(), s.id.clone()))
            })
        });
        if let Some((env, id)) = session {
            self.stop_session(&env, &id, StoppedBy::You, cx);
        }
        if let Some((env, id)) = terminal
            && let Some(env) = self.find_env(&env)
            && let Some(tab) = env.terminals.iter().find(|t| t.terminal.entity_id() == id)
        {
            tab.terminal.read(cx).kill();
        }
    }

    /// Whether run `run` is at work, as one that was stopped is not.
    pub(super) fn automation_goes(&self, run: u64) -> bool {
        self.engine()
            .is_some_and(|e| e.active().iter().any(|a| a.run().id == run))
    }

    /// The most agents of automations at work at once.
    pub(super) fn automations_at_once(&self) -> usize {
        crate::settings::read(|s| s.general.automations_at_once).into()
    }

    /// Saves the number, from 1 to 20, and starts what waited for a place.
    pub(super) fn set_automations_at_once(
        &mut self,
        n: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let n = n.clamp(1, limits::MOST_AT_ONCE) as u16;
        crate::settings::change(|s| s.general.automations_at_once = n);
        self.automations_tick(window, cx);
    }

    /// Why the automations could not be saved, until a save works. Until then
    /// none of them runs.
    pub(super) fn automations_unsaved(&self) -> Option<&str> {
        self.automations.unsaved.as_deref()
    }

    /// Whether an automation needs the environment at `path`: one that is on
    /// names it, or a run in line will work there.
    pub(super) fn automation_needs(&self, path: &Path) -> bool {
        self.engine().is_some_and(|e| needs(e, path))
    }

    // ---- the engine ----

    fn engine(&self) -> Option<&Engine> {
        self.automations.engine.as_ref()
    }

    /// Changes the list, then tells and redraws.
    fn edit_automations<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Engine, u64) -> Result<R, Invalid>,
    ) -> Result<R, Invalid> {
        let engine = self.automations.engine.as_mut();
        // Nothing a step starts changes the list.
        let done = edit(engine.expect("the engine is not at work"), unix_now());
        self.automations_told(window, cx);
        done
    }

    /// Lets the engine work with the window as its host. None when it is at
    /// work already, which no step's start leads to: what a session or a
    /// terminal reports comes later, as an event.
    pub(super) fn with_engine<R>(
        &mut self,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Engine, &Facts, &mut Desk) -> R,
    ) -> Option<R> {
        let mut engine = self.automations.engine.take()?;
        let facts = self.automation_facts(&engine, cx);
        let mut desk = Desk {
            shell: self,
            window,
            cx,
            show,
        };
        let done = work(&mut engine, &facts, &mut desk);
        self.automations.engine = Some(engine);
        self.automations_told(window, cx);
        Some(done)
    }

    pub(super) fn automations_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_automation_reads(cx);
        if self.automations.ticks.is_multiple_of(PULLS_EVERY) {
            self.fetch_automation_pulls(cx);
        }
        self.automations.ticks = self.automations.ticks.wrapping_add(1);
        self.end_settled_turns(window, cx);
        self.look_up_commits(window, cx);
        self.check_automations(window, cx);
    }

    /// Fires what can fire now, and starts what waits in line.
    pub(super) fn check_automations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_engine(false, window, cx, |engine, facts, desk| {
            engine.tick(facts, desk)
        });
    }

    /// Shows what the engine has to say, and has the lists drawn again when
    /// something changed.
    fn automations_told(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = self.automations.not_moved.take() {
            self.notify_from(
                AlertKind::Failure,
                &t!("automations-not-moved"),
                &t!("automations-not-moved-body", why = why),
                None,
                None,
                "arakun",
                cx,
            );
        }
        let Some(engine) = &mut self.automations.engine else {
            return;
        };
        let news = engine.take_news();
        let unsaved = if engine.unsaved() {
            engine.save().err()
        } else {
            None
        };
        let changes = engine.changes();
        let was = std::mem::replace(&mut self.automations.unsaved, unsaved.clone());
        if was.is_some() != unsaved.is_some() {
            // The tab's line comes or goes.
            cx.notify();
        }
        if was.is_none()
            && let Some(why) = unsaved
        {
            self.notify_from(
                AlertKind::Failure,
                &t!("palette-cmd-rules-not-saved"),
                &t!("palette-cmd-rules-not-saved-body", reason = why),
                None,
                None,
                "arakun",
                cx,
            );
        }
        for news in news {
            self.phone_automation_news(&news, window, cx);
            if let News::Ended { automation, .. } = &news {
                self.tidy_after_run(automation, window, cx);
            }
            self.tell_automation_news(news, cx);
        }
        let changed = self.automations.changed.clone();
        if changed.read(cx).0 != changes {
            self.sync_automation_reads(cx);
            changed.update(cx, |seen, cx| {
                seen.0 = changes;
                cx.notify();
            });
            cx.notify();
        }
    }

    fn tell_automation_news(&self, news: News, cx: &mut Context<Self>) {
        let (kind, title, body, id) = match news {
            News::TurnedOff { id, name } => (
                AlertKind::Warning,
                t!("automations-title").to_string(),
                limits::turned_off(&name),
                id,
            ),
            News::Ended { automation, run } => match end_notice(&automation, &run) {
                Some((true, body)) => {
                    let name = automation.name.clone();
                    (AlertKind::Success, name, body, automation.id)
                }
                Some((false, body)) => {
                    let name = automation.name.clone();
                    (AlertKind::Failure, name, body, automation.id)
                }
                None => return,
            },
        };
        let open = Some(Open::Automation(id));
        self.notify_from(kind, &title, &body, open, None, "arakun", cx);
    }

    // ---- facts ----

    /// What the automations are checked against, from GitHub's last poll, CI
    /// and the sessions. Nothing is read for it.
    pub(super) fn automation_facts(&self, engine: &Engine, cx: &App) -> Facts {
        let gh = self.github.read(cx);
        let mut facts = Facts {
            me: gh.me().unwrap_or("").to_string(),
            ..Default::default()
        };
        for item in watched_pulls(engine) {
            if let Some(crate::github::queue::Details::Pull(p)) = gh.details(&item) {
                facts.pulls.push(pull_facts(&item, p, &facts.me));
            }
        }
        self.add_github_facts(engine, &mut facts, cx);
        let environments = self.projects.iter().flat_map(|p| &p.environments);
        for s in environments.flat_map(|e| &e.sessions) {
            facts.sessions.push(SessionFacts {
                id: s.id.to_string(),
                working: s.status == Status::Working,
                by: s.by_run,
            });
        }
        facts
    }

    /// Asks GitHub about the pull requests automations wait on.
    fn fetch_automation_pulls(&mut self, cx: &mut Context<Self>) {
        for item in self.engine().map(watched_pulls).unwrap_or_default() {
            self.github.update(cx, |g, cx| g.fetch_item(item, cx));
        }
    }

    /// The agent of a step that names none is its environment's, or the one
    /// a new environment starts with.
    pub(super) fn step_agent(
        &self,
        agent: Option<&str>,
        folder: Option<&Path>,
    ) -> Option<AgentKind> {
        match agent {
            Some(id) => AgentKind::parse(id),
            None => Some(
                folder
                    .and_then(|f| self.find_env(f))
                    .map_or_else(model::default_agent, |e| e.agent),
            ),
        }
    }

    // ---- how steps end ----

    /// A session said something: moves the run that started it on. A turn that
    /// a check or a usage limit holds up is not over, so this is called where
    /// Linear hears of it too.
    pub(super) fn automation_thread_event(
        &mut self,
        id: &str,
        thread: &Entity<Thread>,
        ev: &ThreadEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((run, at)) = self.engine().and_then(|e| e.by_session(id)) else {
            return;
        };
        let Some(turn) = turn(thread.read(cx), ev) else {
            return;
        };
        self.automations.left_working.retain(|s| s != id);
        let end = match turn {
            Turn::Works { asks } => {
                self.with_engine(false, window, cx, |engine, facts, desk| {
                    engine.waits_on_you(run, at, asks, facts, desk)
                });
                return;
            }
            Turn::Ended(end) => end,
            Turn::Stopped => {
                self.with_engine(false, window, cx, |engine, facts, desk| {
                    engine.stop(run, facts, desk)
                });
                return;
            }
            Turn::LeftWorking => return self.automations.left_working.push(id.to_string()),
            Turn::Nothing => return,
        };
        self.with_engine(false, window, cx, |engine, facts, desk| {
            engine.step_ended(run, at, end, facts, desk)
        });
    }

    /// Ends the steps whose agent left subagents at work that are done now,
    /// and did not take another turn.
    fn end_settled_turns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.automations.left_working) {
            let Some((run, at)) = self.engine().and_then(|e| e.by_session(&id)) else {
                continue;
            };
            let works = self.thread_of(&id).is_some_and(|t| {
                let t = t.read(cx);
                t.left_work_running() || t.status() == ThreadStatus::Working
            });
            if works {
                self.automations.left_working.push(id);
                continue;
            }
            self.with_engine(false, window, cx, |engine, facts, desk| {
                engine.step_ended(run, at, StepEnd::Done, facts, desk)
            });
        }
    }

    pub(super) fn thread_of(&self, id: &str) -> Option<Entity<Thread>> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .find(|s| *s.id == *id)?
            .live
            .as_ref()
            .map(|l| l.thread.clone())
    }

    /// Sessions were removed: a run waiting for one of them is stopped.
    pub(super) fn automation_sessions_removed(
        &mut self,
        ids: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in ids {
            if let Some((run, _)) = self.engine().and_then(|e| e.by_session(id)) {
                self.with_engine(false, window, cx, |engine, facts, desk| {
                    engine.stop(run, facts, desk)
                });
            }
        }
    }

    /// Session `old` was handed to another agent and goes on as `new`.
    pub(super) fn automation_session_goes_on(&mut self, old: &str, new: &str) {
        if let Some(engine) = &mut self.automations.engine {
            engine.session_goes_on(old, new);
        }
    }

    /// Looks for the command's exit code until it is there, or its terminal is
    /// gone.
    pub(super) fn when_command_ends(
        &mut self,
        env: PathBuf,
        terminal: gpui::EntityId,
        exit: ExitFrom,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, CommandEnd, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(COMMAND_TICK).await;
                let Ok(goes) = this.update(cx, |this, cx| this.command_goes(&env, terminal, cx))
                else {
                    return;
                };
                // Read after the terminal: one that ended wrote it before.
                let Ok(end) = this.update(cx, |_, cx| exit.end(goes, cx)) else {
                    return;
                };
                let Some(end) = end else {
                    continue;
                };
                let _ = this.update_in(cx, |this, window, cx| then(this, end, window, cx));
                return;
            }
        })
        .detach();
    }

    fn command_goes(&self, env: &Path, terminal: gpui::EntityId, cx: &App) -> bool {
        self.find_env(env).is_some_and(|e| {
            e.terminals.iter().any(|t| {
                t.terminal.entity_id() == terminal && t.terminal.read(cx).has_exited().is_none()
            })
        })
    }

    // ---- the palette ----

    /// Saves an automation the palette read from a sentence and the person
    /// confirmed.
    pub(super) fn add_draft(&mut self, draft: &Draft, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.has_projects().then(|| {
            let (project, env) = (self.project(), self.env());
            let main = main_env(project).as_ref() == Some(&env.path);
            (project.path.clone(), (!main).then(|| env.path.clone()))
        });
        let a = from_draft(draft, place, unix_now());
        let twin = self.automations().any(|e| covers(&e.automation, &a));
        if !twin && let Err(why) = self.add_automation(a, window, cx) {
            self.notify_from(
                AlertKind::Failure,
                &draft.title,
                &why.describe(),
                None,
                None,
                "arakun",
                cx,
            );
            return;
        }
        let (title, body) = match draft.trigger {
            Trigger::At { at } => (
                t!("palette-cmd-reminder-set"),
                t!(
                    "palette-cmd-rule-at",
                    title = draft.title.clone(),
                    time = clock(at)
                ),
            ),
            _ if draft.hours > 0 => (
                t!("palette-cmd-automation-on"),
                t!(
                    "palette-cmd-rule-expires",
                    title = draft.title.clone(),
                    hours = draft.hours
                ),
            ),
            _ => (t!("palette-cmd-automation-on"), without_end(draft).into()),
        };
        self.notify_from(AlertKind::Info, &title, &body, None, None, "arakun", cx);
        self.automations_tick(window, cx);
    }

    /// Runs it because the person asked, about `event`, and says so when it
    /// can't now.
    pub(super) fn run_by_hand(
        &mut self,
        id: u64,
        event: Option<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let skipped = match self.run_now(id, Cause::ByHand, event, window, cx) {
            Ok(Some(run)) => match self.automation_run(run).map(|r| &r.state) {
                Some(RunState::Skipped(why)) => why.describe(),
                Some(RunState::Queued) => t!("automations-run-queued").to_string(),
                _ => return,
            },
            // Not saved: its own notice says so.
            _ => return,
        };
        self.tell_automation(id, &skipped, cx);
    }

    /// A notice about automation `id`.
    pub(super) fn tell_automation(&self, id: u64, text: &str, cx: &mut Context<Self>) {
        let name = self.automation(id).map(|e| e.automation.name.clone());
        let open = Some(Open::Automation(id));
        let name = name.unwrap_or_default();
        self.notify_from(AlertKind::Info, &name, text, open, None, "arakun", cx);
    }
}

/// The window, as the engine asks it for things.
pub(super) struct Desk<'a, 'b> {
    shell: &'a mut Shell,
    window: &'a mut Window,
    cx: &'a mut Context<'b, Shell>,
    /// A person started it: what it starts comes on screen.
    show: bool,
}

impl Desk<'_, '_> {
    /// A run by hand is watched: brings its environment on screen first.
    fn show_env(&mut self, folder: &Path) {
        if !self.show || self.shell.env().path == folder {
            return;
        }
        let at = self
            .shell
            .projects
            .iter()
            .enumerate()
            .find_map(|(pi, p)| Some((pi, p.env_index(folder)?)));
        if let Some((pi, ei)) = at {
            self.shell.select_env(pi, ei, self.window, self.cx);
        }
    }
}

impl Runner for Desk<'_, '_> {
    fn start_agent(
        &mut self,
        job: &Job,
        prompt: &str,
        agent: Option<&str>,
        model: Option<&str>,
    ) -> Result<Started, String> {
        let folder = job
            .folder
            .ok_or_else(|| t!("palette-cmd-rule-no-folder-agent").to_string())?;
        let failed = || t!("palette-cmd-rule-agent-failed").to_string();
        let agent = self
            .shell
            .step_agent(agent, Some(folder))
            .ok_or_else(failed)?;
        let model = model.map(|m| (Setting::Model, m.to_string()));
        self.show_env(folder);
        let id = self
            .shell
            .start_session_with(
                folder,
                agent,
                job.automation.name.clone().into(),
                prompt.to_string(),
                self.show,
                model.into_iter().collect(),
                self.window,
                self.cx,
            )
            .ok_or_else(failed)?;
        if let Some(env) = self.shell.find_env_mut(folder)
            && let Some(at) = env.session_index(&id)
        {
            env.sessions[at].by_run = Some(ByRun {
                run: job.run.id,
                automation: job.automation.id,
            });
            self.shell.save(self.cx);
        }
        Ok(Started::Session(id.to_string()))
    }

    fn run_command(
        &mut self,
        job: &Job,
        command: &str,
        env: &[(&'static str, String)],
    ) -> Result<Started, String> {
        let folder = job
            .folder
            .ok_or_else(|| t!("palette-cmd-rule-no-folder-run").to_string())?;
        let failed = || t!("palette-cmd-rule-no-terminal", command = command).to_string();
        self.show_env(folder);
        let env = env
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect();
        let (show, window) = (self.show, &mut *self.window);
        let remote = model::Remote::is_path(folder);
        let (at, file) = if remote {
            if self.shell.server_can_not_tell(folder) {
                return Err(t!("automations-server-too-old").to_string());
            }
            let at = self
                .shell
                .run_on_server_and_tell(folder, command, env, show, window, self.cx);
            (at, None)
        } else {
            let exit = ExitFile::new().map_err(|e| e.to_string())?;
            let path = exit.path();
            let at = self
                .shell
                .run_and_tell(folder, command, env, &path, show, window, self.cx);
            (at, Some(exit))
        };
        let at = at.ok_or_else(failed)?;
        let tab = self
            .shell
            .find_env(folder)
            .and_then(|e| e.terminals.get(at))
            .ok_or_else(failed)?;
        let (terminal, number) = (tab.terminal.entity_id(), tab.number);
        let exit = file.map_or_else(|| ExitFrom::Server(tab.terminal.clone()), ExitFrom::File);
        let by = ByRun {
            run: job.run.id,
            automation: job.automation.id,
        };
        let env = folder.to_path_buf();
        // Its commits are read from the folder, which is not here.
        if !remote {
            self.shell.automations.github.command_ran(by, env.clone());
        }
        let (run, step) = (job.run.id, job.step);
        let at = (env.clone(), terminal);
        self.shell.automations.terminals.insert(run, at);
        let folder = env.clone();
        self.shell.when_command_ends(
            env,
            terminal,
            exit,
            self.window,
            self.cx,
            move |this, end, window, cx| {
                this.automations.terminals.remove(&run);
                let end = match end {
                    CommandEnd::Exited(code) => Some(StepEnd::Exited(code)),
                    CommandEnd::Closed => None,
                    // Not done: the next step may be a merge.
                    CommandEnd::Unknown if this.server_can_not_tell(&folder) => Some(
                        StepEnd::Failed(t!("automations-server-too-old").to_string()),
                    ),
                    CommandEnd::Unknown => {
                        Some(StepEnd::Failed(t!("automations-can-not-tell").to_string()))
                    }
                };
                this.with_engine(false, window, cx, |engine, facts, desk| match end {
                    Some(end) => engine.step_ended(run, step, end, facts, desk),
                    None => engine.stop(run, facts, desk),
                });
            },
        );
        Ok(Started::Terminal(number.to_string()))
    }

    fn show_notice(&mut self, job: &Job, text: &str) -> Result<Started, String> {
        // The merge before it said how it went.
        if merge_speaks(job.automation, job.event) && is_plain(text, job.event) {
            return Ok(Started::Done);
        }
        // A reminder's name already holds its text.
        let title = match job.automation.trigger {
            Trigger::At { at } => reminder_title(at, unix_now()),
            _ => job.automation.name.clone(),
        };
        let open = match job.event {
            Some(event) if event.number.is_some() => Open::GitHub(None),
            _ => Open::Automation(job.automation.id),
        };
        self.shell.notify_from(
            AlertKind::Info,
            &title,
            text,
            Some(open),
            None,
            "arakun",
            self.cx,
        );
        Ok(Started::Done)
    }

    fn merge(&mut self, job: &Job, method: &str) -> Result<Started, String> {
        let event = job.event.filter(|e| e.number.is_some());
        let event = event.ok_or_else(|| t!("palette-cmd-rule-no-pull").to_string())?;
        if event.sha.is_empty() {
            return Err(t!("palette-cmd-rule-not-loaded").to_string());
        }
        let item = ItemRef {
            repo: event.repo.clone(),
            number: event.number.unwrap_or_default(),
            kind: pr::ItemKind::Pull,
        };
        let method = match method {
            "merge" => pr::MergeMethod::Merge,
            "rebase" => pr::MergeMethod::Rebase,
            _ => pr::MergeMethod::Squash,
        };
        let head = event.sha.clone();
        let speaks = merge_speaks(job.automation, job.event);
        let after = &job.automation.steps[job.step + 1..];
        let last = after.iter().all(|s| match s {
            Step::Notify { text } => is_plain(text, job.event),
            _ => false,
        });
        let (run, at) = (job.run.id, job.step);
        let name = job.automation.name.clone();
        self.cx
            .spawn_in(self.window, async move |this, cx| {
                let it = item.clone();
                let sent = cx
                    .background_spawn(crate::guard::task(async move {
                        pr::merge(&it, method, &head, None)
                    }))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let (told, end) = merge_end(sent, &item, last);
                    if let Some((kind, text)) = told
                        && (speaks || kind != AlertKind::Success)
                    {
                        let open = Some(Open::GitHub(None));
                        this.notify_from(kind, &name, &text, open, None, "github", cx);
                    }
                    this.github.update(cx, |g, cx| g.fetch_item(item, cx));
                    this.with_engine(false, window, cx, |engine, facts, desk| {
                        engine.step_ended(run, at, end, facts, desk)
                    });
                });
            })
            .detach();
        Ok(Started::Going)
    }
}

impl Host for Desk<'_, '_> {
    fn folder(
        &mut self,
        run: &Run,
        a: &Automation,
        event: Option<&Event>,
    ) -> Result<Folder, NoFolder> {
        self.shell
            .run_folder(run, a, event, self.show, self.window, self.cx)
    }

    fn nearly_used(&self, a: &Automation) -> bool {
        let folder = self.shell.known_folder(a);
        let five_hour = plan::latest().and_then(|p| p.five_hour_at(unix_now()));
        a.steps.iter().any(|step| {
            matches!(step, Step::Agent { agent, .. } if self
                .shell
                .step_agent(agent.as_deref(), folder.as_deref())
                .is_some_and(|kind| limits::nearly_used(kind, five_hour)))
        })
    }

    fn at_once(&self) -> usize {
        self.shell.automations_at_once()
    }

    fn now(&self) -> u64 {
        unix_now()
    }
}

/// Where the exit code of a run's command comes from.
pub(super) enum ExitFrom {
    File(ExitFile),
    /// The server that runs it says it to this terminal.
    Server(Entity<crate::terminal::Terminal>),
}

/// How a run's command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CommandEnd {
    Exited(i32),
    /// Its terminal was closed here.
    Closed,
    /// The server let go of the terminal without the code.
    Unknown,
}

impl ExitFrom {
    /// None while it goes on, which `goes` says of its terminal.
    fn end(&self, goes: bool, cx: &App) -> Option<CommandEnd> {
        let (code, by_server) = match self {
            Self::File(file) => (file.read(), false),
            Self::Server(terminal) => {
                let terminal = terminal.read(cx);
                (terminal.command_code(), terminal.has_exited().is_some())
            }
        };
        command_end(code, goes, by_server)
    }
}

fn command_end(code: Option<i32>, goes: bool, by_server: bool) -> Option<CommandEnd> {
    match code {
        Some(code) => Some(CommandEnd::Exited(code)),
        None if goes => None,
        None if by_server => Some(CommandEnd::Unknown),
        None => Some(CommandEnd::Closed),
    }
}

fn needs(engine: &Engine, path: &Path) -> bool {
    let names = |a: &Automation| {
        needs_folder(a) && matches!(&a.runs_in, RunsIn::Environment(p) if p == path)
    };
    let waits = |id: u64| engine.runs().line().any(|r| r.automation == id);
    // One made for a run is needed until the run is over.
    engine
        .active()
        .iter()
        .any(|active| active.folder() == Some(path) || names(active.automation()))
        || engine
            .store()
            .iter()
            .any(|e| names(&e.automation) && (e.automation.on || waits(e.automation.id)))
}

/// The pull requests the automations that are on wait on.
fn watched_pulls(engine: &Engine) -> Vec<ItemRef> {
    engine
        .watching()
        .iter()
        .filter_map(|a| a.trigger.pull())
        .map(|(repo, number)| ItemRef {
            repo: repo.to_string(),
            number,
            kind: pr::ItemKind::Pull,
        })
        .collect()
}

pub(super) fn pull_facts(item: &ItemRef, p: &pr::Pull, me: &str) -> PullFacts {
    PullFacts {
        repo: item.repo.clone(),
        number: item.number,
        title: p.title.clone(),
        branch: p.head_ref_name.clone(),
        url: p.url.clone(),
        head: p.head_ref_oid.clone(),
        author: p.author.login.clone(),
        open: p.open(),
        merged: p.merged(),
        checks: match pr::checks_summary(p).overall() {
            Some(pr::CheckState::Passed) => Checks::Passed,
            Some(pr::CheckState::Failed) => Checks::Failed,
            Some(pr::CheckState::Running) => Checks::Running,
            _ => Checks::Unknown,
        },
        mergeable: p.mergeable.clone(),
        review: p.review_decision.clone(),
        reviewers: match pr::waiting_on(p, me) {
            pr::WaitingOn::Reviewers(who) => who,
            _ => Vec::new(),
        },
        ..Default::default()
    }
}

/// Whether a merge step of `a` tells how it went itself, in place of the
/// notice that would only repeat the event.
fn merge_speaks(a: &Automation, event: Option<&Event>) -> bool {
    a.steps.iter().any(|s| matches!(s, Step::Merge { .. }))
        && a.steps
            .iter()
            .any(|s| matches!(s, Step::Notify { text } if is_plain(text, event)))
}

/// Whether a notice's text is the one a sentence gets by itself.
fn is_plain(text: &str, event: Option<&Event>) -> bool {
    event.is_some_and(|e| e.line() == text)
}

/// How a merge step went: what to say, and how the step ends. Only a merged
/// pull request lets the next steps run: a deploy after a merge that is still
/// in the queue would ship without it. When nothing comes after it (`last`),
/// a merge that GitHub took is enough.
fn merge_end(
    sent: Result<pr::Merge, crate::github::Error>,
    item: &ItemRef,
    last: bool,
) -> (Option<(AlertKind, String)>, StepEnd) {
    let number = item.number.to_string();
    match sent {
        Ok(merged) => {
            let text = super::palette::merge_text(&merged, item);
            if merged.outcome == pr::MergeOutcome::Merged {
                (Some((AlertKind::Success, text)), StepEnd::Done)
            } else if last {
                (Some((AlertKind::Info, text)), StepEnd::Done)
            } else {
                let why = t!("palette-cmd-rule-not-merged", number = number);
                (
                    Some((AlertKind::Info, text)),
                    StepEnd::Failed(why.to_string()),
                )
            }
        }
        // The run's own notice says why.
        Err(e) if pr::refused_read_only(&e) => {
            let why = t!("palette-cmd-rule-read-only-why").to_string();
            (None, StepEnd::Failed(why))
        }
        Err(e) => {
            let why = t!(
                "palette-cmd-rule-merge-failed",
                number = number,
                reason = e.text()
            );
            (None, StepEnd::Failed(why.to_string()))
        }
    }
}

/// Whether `old` already does all that `new` would, so that both would act
/// twice: the one that waits stays.
fn covers(old: &Automation, new: &Automation) -> bool {
    old.on
        && old.trigger == new.trigger
        && old.steps == new.steps
        && (old.repeat == new.repeat || old.repeat == Repeat::EveryTime)
        // One that stops waiting does not stand in for one that goes on.
        && (old.ends.is_none() || new.ends.is_some())
        // The same command at nine in two projects is two automations.
        && old.project == new.project
        && old.runs_in == new.runs_in
}

/// "Review yesterday's commits · Weekdays at 09:00". An event's name already
/// says when.
fn without_end(draft: &Draft) -> String {
    let when = draft.trigger.describe();
    if when == draft.title || !matches!(draft.trigger, Trigger::Schedule(_)) {
        draft.title.clone()
    } else {
        format!("{} · {when}", draft.title)
    }
}

/// The automation for a sentence's `draft`, made at `now` in `place`: the
/// project on screen, and its environment when that is not the main checkout.
fn from_draft(draft: &Draft, place: Option<(PathBuf, Option<PathBuf>)>, now: u64) -> Automation {
    let (project, env) = place.unzip();
    let mut trigger = draft.trigger.clone();
    // CI is watched in the project it was asked in.
    if let Trigger::CiFailed {
        project: watched, ..
    } = &mut trigger
    {
        watched.clone_from(&project);
    }
    let reminder = matches!(trigger, Trigger::At { .. });
    let mut a = Automation {
        name: draft.title.clone(),
        repeat: draft.repeat,
        if_missed: trigger.default_if_missed(),
        trigger,
        steps: draft.steps.clone(),
        ends: (draft.hours > 0).then(|| now + draft.hours * 3600),
        ..Default::default()
    };
    if needs_folder(&a) {
        a.runs_in = env.flatten().map_or(RunsIn::Main, RunsIn::Environment);
    }
    if needs_folder(&a) || !reminder {
        a.project = project;
    }
    a
}

pub(super) fn main_env(project: &model::Project) -> Option<PathBuf> {
    project
        .environments
        .iter()
        .find(|e| e.is_checkout)
        .or(project.environments.first())
        .map(|e| e.path.clone())
}

/// When it runs next or what it waits for, as the rail's menu and the palette
/// say it.
pub(super) fn when_line(e: &Entry, now: u64) -> SharedString {
    match e.next() {
        Some(next) => crate::schedule::when(next, now).into(),
        None if e.automation.on && !e.memory.note.is_empty() => e.memory.note.clone().into(),
        None => e.automation.trigger.describe().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::IfMissed;
    use crate::automation::{EventKind, Runs, Store, sentence};
    use crate::schedule::Schedule;

    const T0: u64 = 1_800_000_000;

    fn command() -> Step {
        Step::Run {
            command: "make".into(),
        }
    }

    fn pull() -> ItemRef {
        ItemRef {
            repo: "o/r".into(),
            number: 7,
            kind: pr::ItemKind::Pull,
        }
    }

    fn alone(outcome: pr::MergeOutcome) -> Result<pr::Merge, crate::github::Error> {
        Ok(pr::Merge {
            outcome,
            stack: None,
        })
    }

    #[test]
    fn the_steps_after_a_merge_run_only_when_it_merged() {
        let (told, end) = merge_end(alone(pr::MergeOutcome::Merged), &pull(), false);
        assert_eq!(told.unwrap().0, AlertKind::Success);
        assert_eq!(end, StepEnd::Done);
        // A deploy step after the merge must not run while main lacks it.
        for waiting in [
            pr::MergeOutcome::Queued,
            pr::MergeOutcome::QueuedWhenChecksPass,
            pr::MergeOutcome::Sent,
        ] {
            let (told, end) = merge_end(alone(waiting), &pull(), false);
            assert_eq!(told.unwrap().0, AlertKind::Info);
            assert_eq!(end, StepEnd::Failed("#7 is not merged yet".into()));
            // With nothing after it, GitHub's queue does the rest.
            let (told, end) = merge_end(alone(waiting), &pull(), true);
            assert_eq!(told.unwrap().0, AlertKind::Info);
            assert_eq!(end, StepEnd::Done);
        }
        let refused = Err(crate::github::Error::Other("no".into()));
        let (told, end) = merge_end(refused, &pull(), true);
        assert!(told.is_none());
        assert!(matches!(end, StepEnd::Failed(why) if why.contains("no")));
    }

    #[test]
    fn a_merge_speaks_for_the_notice_a_sentence_adds() {
        let facts = PullFacts {
            repo: "o/r".into(),
            number: 7,
            ..Default::default()
        };
        let event = Event::pull(EventKind::ChecksPass, &facts);
        let draft =
            sentence::parse("merge #7 when checks pass and tell me", Some("o/r"), &[]).unwrap();
        let mut a = from_draft(&draft, None, T0);
        assert_eq!(a.steps.len(), 2);
        assert!(merge_speaks(&a, Some(&event)));
        // A text of the person's own is shown as well.
        a.steps[1] = Step::Notify {
            text: "Go and deploy".into(),
        };
        assert!(!merge_speaks(&a, Some(&event)));
    }

    #[test]
    fn a_sentence_becomes_an_automation_that_runs_once() {
        let place = || Some((PathBuf::from("/work/app"), Some(PathBuf::from("/work/fix"))));
        let draft = |trigger, steps, hours| Draft {
            title: "Name".into(),
            trigger,
            repeat: Repeat::Once,
            steps,
            hours,
        };
        let ci = Trigger::CiFailed {
            branch: "main".into(),
            project: None,
        };
        let a = from_draft(&draft(ci.clone(), vec![command()], 24), place(), T0);
        assert_eq!(a.validate(), Ok(()));
        assert_eq!((a.repeat, a.if_missed), (Repeat::Once, IfMissed::Skip));
        assert_eq!(a.ends, Some(T0 + 24 * 3600));
        assert_eq!(a.runs_in, RunsIn::Environment("/work/fix".into()));
        // The CI of the project it was asked in.
        let watched = Trigger::CiFailed {
            branch: "main".into(),
            project: Some("/work/app".into()),
        };
        assert_eq!(a.trigger, watched);

        let main = Some((PathBuf::from("/work/app"), None));
        let a = from_draft(&draft(ci, vec![command()], 24), main, T0);
        assert_eq!(a.runs_in, RunsIn::Main);

        let notice = vec![Step::Notify { text: "Tea".into() }];
        let a = from_draft(&draft(Trigger::At { at: T0 + 60 }, notice, 0), place(), T0);
        assert_eq!(a.validate(), Ok(()));
        assert_eq!((a.if_missed, a.ends), (IfMissed::RunOnce, None));
        // It needs no folder, so it keeps no environment from being cleaned up.
        assert_eq!((a.project, a.runs_in), (None, RunsIn::Main));
    }

    #[test]
    fn a_sentence_that_repeats_becomes_an_automation_without_an_end() {
        let made = |text: &str| {
            let draft = sentence::parse(text, Some("o/r"), &[]).unwrap();
            let a = from_draft(&draft, Some(("/work/app".into(), None)), T0);
            assert_eq!(a.validate(), Ok(()), "{text}");
            (without_end(&draft), a)
        };
        let weekdays = Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 });
        let (said, a) = made("Every weekday at 9, review yesterday's commits");
        assert_eq!(
            (a.trigger, a.repeat, a.ends),
            (weekdays, Repeat::EveryTime, None)
        );
        assert_eq!(a.project, Some("/work/app".into()));
        assert_eq!(said, "Review yesterday's commits · Weekdays at 09:00");

        let (said, a) = made("tell me when CI fails on main");
        assert_eq!((a.repeat, a.ends), (Repeat::EveryTime, None));
        assert_eq!(said, "When CI fails on main");
        // An end that is said is kept, and so is once.
        let (_, a) = made("tell me when CI fails on main for 3 hours");
        assert_eq!((a.repeat, a.ends), (Repeat::EveryTime, Some(T0 + 3 * 3600)));
        let (_, a) = made("tell me once when CI fails on main");
        assert_eq!((a.repeat, a.ends), (Repeat::Once, Some(T0 + 24 * 3600)));
    }

    #[test]
    fn a_sentence_about_github_fires_on_what_the_poll_reads() {
        use crate::automation::{BranchHead, Checks, Memory, Outcome, Wanted, check};
        let theirs = PullFacts {
            repo: "o/r".into(),
            number: 65,
            author: "dani".into(),
            open: true,
            opened_at: T0 + 30,
            ..Default::default()
        };
        let mine = PullFacts {
            number: 66,
            author: "rik".into(),
            head: "b2".into(),
            checks: Checks::Failed,
            checks_were: Checks::Running,
            checks_at: T0 + 60,
            ..theirs.clone()
        };
        let head = BranchHead {
            repo: "o/r".into(),
            branch: "main".into(),
            is_default: true,
            sha: "c3".into(),
            moved_at: T0 + 60,
            ..Default::default()
        };
        let facts = Facts {
            me: "rik".into(),
            pulls: vec![theirs, mine],
            heads: vec![head],
            ..Default::default()
        };
        for (text, key) in [
            (
                "when a pull request is opened, look it over",
                "pull:o/r#65:opened",
            ),
            (
                "when checks fail on my pull requests, fix them",
                "pull:o/r#66:checks-fail:b2",
            ),
            ("when main gets new commits, run npm test", "head:c3"),
            (
                "when the default branch gets new commits, run npm test",
                "head:c3",
            ),
        ] {
            let draft = sentence::parse(text, Some("o/r"), &[]).unwrap();
            let a = from_draft(&draft, Some(("/work/app".into(), None)), T0);
            assert_eq!(a.validate(), Ok(()), "{text}");
            // The poll asks about it, and what it reads starts it.
            assert_eq!(Wanted::by([&a].into_iter()).len(), 1, "{text}");
            let fired = check(&a, &mut Memory::made(T0), &facts, T0 + 61);
            let Outcome::Fire(fired) = fired else {
                panic!("{text} did not fire");
            };
            let keys: Vec<_> = fired
                .iter()
                .filter_map(|f| f.event.as_ref().map(|e| e.key.as_str()))
                .collect();
            assert_eq!(keys, [key], "{text}");
        }
    }

    #[test]
    fn only_one_that_does_as_much_stands_in_for_a_new_one() {
        let made = |text: &str, project: &str| {
            let draft = sentence::parse(text, Some("o/r"), &[]).unwrap();
            from_draft(&draft, Some((project.into(), None)), T0)
        };
        let nine = made("every weekday at 9, run npm test", "/work/app");
        assert!(covers(&nine, &nine));
        // The same words in another project are another automation.
        assert!(!covers(
            &nine,
            &made("every weekday at 9, run npm test", "/work/web")
        ));
        let off = Automation {
            on: false,
            ..nine.clone()
        };
        assert!(!covers(&off, &nine));

        let every = made("tell me when CI fails on main", "/work/app");
        let once = made("tell me once when CI fails on main", "/work/app");
        let three_hours = made("tell me when CI fails on main for 3 hours", "/work/app");
        assert!(covers(&every, &once));
        assert!(!covers(&once, &every));
        assert!(!covers(&three_hours, &every));
    }

    #[test]
    fn only_an_environment_an_automation_names_is_kept() {
        let dir = std::env::temp_dir().join(format!("arakun-needs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let runs = Runs::load_from(dir.join("runs.json"));
        let store = Store::load_from(dir.join("automations.json"), &runs);
        let mut engine = Engine::new(store, runs);
        let fix = PathBuf::from("/work/fix");
        let mut a = Automation {
            name: "Tests".into(),
            steps: vec![command()],
            project: Some("/work/app".into()),
            runs_in: RunsIn::Environment(fix.clone()),
            ..Default::default()
        };
        let id = engine.add(a.clone(), T0).unwrap();
        assert!(needs(&engine, &fix));
        assert!(!needs(&engine, Path::new("/work/other")));
        engine.set_on(id, false, T0);
        assert!(!needs(&engine, &fix));
        // One that only shows a notice works nowhere.
        a.steps = vec![Step::Notify { text: "Hi".into() }];
        engine.add(a, T0).unwrap();
        assert!(!needs(&engine, &fix));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_on_a_server_passes_by_its_exit_code_only() {
        // Started, and at work.
        assert_eq!(command_end(None, true, false), None);
        assert_eq!(
            command_end(Some(3), true, false),
            Some(CommandEnd::Exited(3))
        );
        // The code came before the terminal went.
        assert_eq!(
            command_end(Some(0), false, true),
            Some(CommandEnd::Exited(0))
        );
        // The server stopped, or refused it.
        assert_eq!(command_end(None, false, true), Some(CommandEnd::Unknown));
        assert_eq!(command_end(None, false, false), Some(CommandEnd::Closed));
    }
}
