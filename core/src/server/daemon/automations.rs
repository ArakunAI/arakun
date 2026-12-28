//! The automations this server runs itself, with no app connected: core's
//! engine (`crate::automation::Engine`) with the server's loop as its host.
//! The apps that put them here read and change them with the messages of
//! `crate::automation::remote`; phones watch them as they do an app's.
//!
//! It runs everything but what `Automation::fits_server` refuses: a server
//! reads no CI and merges nothing.

use std::cmp::Reverse;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, Task};

use super::{Daemon, Deletion, PlaceMeta, finish_deletion, offer_notice, removable, status_of};
use crate::agent::{AgentKind, Thread, ThreadEvent, plan};
use crate::automation::host::{Turn, end_notice, needs_folder, turn};
use crate::automation::remote::{Asker, Call, Done, Notice, NoticeKind, Refused, Sent, answer};
use crate::automation::sentence::reminder_title;
use crate::automation::worktree::{Made, PullBranch, branch_name, new_env, pull_env, pull_to_vet};
use crate::automation::{
    Automation, ByRun, Cause, Engine, Entry, Event, Facts, Folder, Host, Invalid, Job, Makers,
    News, NotRun, Reading, Run, RunState, Runner, Runs, RunsIn, SessionFacts, Skip, Started, Step,
    StepEnd, Store as Saved, TellMe, ToRun, Trigger, Wanted, Watched, Worked, github_args, limits,
    who_made,
};
use crate::connection::{Connection as _, github::GitHubCli};
use crate::git;
use crate::ignored::ignored_files_kept;
use crate::model::{Status, unix_now};
use crate::phone::automations as frames;
use crate::phone::host::SessionHost as _;
use crate::phone::{self, ClientId, ClientMsg, notify, push, wire};
use crate::platform::GIT_REMOTE;
use crate::server::pty::Pty;
use crate::server::store::{self, Place};
use crate::t;

/// How often the automations are checked; a run starts at most this late.
const CHECK_EVERY: Duration = Duration::from_secs(20);
/// How often GitHub is read while an automation waits on it.
const READ_EVERY: Duration = Duration::from_secs(120);
/// Folders of command steps kept to know whose commits are in them.
const FOLDERS_KEPT: usize = 100;
/// Notices kept for the next app while none is connected.
const NEWS_KEPT: usize = 20;
/// The environments made for the last runs of an automation stay, as in the app.
const ENVIRONMENTS_KEPT: usize = 5;
/// A command step's terminal. Nobody looks at it while it runs.
const SIZE: (u16, u16) = (120, 40);

/// Makes a run's environment, for the project at a folder with a name.
type MakeEnv = Box<dyn FnOnce(&Path, &str) -> Result<Made, String> + Send>;

pub(super) struct Automations {
    /// Away only while it starts a step, which needs the whole server.
    engine: Option<Engine>,
    checked_at: Option<Instant>,
    github: FromGitHub,
    /// The command steps at work.
    commands: Vec<Command>,
    /// Sessions of runs whose turn ended with subagents still at work.
    left_working: Vec<String>,
    phones: frames::Watched,
    /// The apps that follow the automations, with what each has.
    apps: HashMap<ClientId, Sent>,
    /// For the next app that connects, oldest first.
    news: VecDeque<Notice>,
    /// What the devices were last told of: the engine's count of changes,
    /// whether GitHub can't be read, and whether a save failed.
    told: (u64, bool, bool),
    /// Automations whose older environments may go.
    tidy: Vec<u64>,
    tidying: bool,
}

#[derive(Default)]
struct FromGitHub {
    watched: Watched,
    made: Makers,
    read_at: Option<Instant>,
    reading: bool,
    /// Commits are being looked up.
    looking: bool,
    /// It can't be read: `gh` is missing or signed out, or GitHub is off here.
    missing: bool,
    /// Where command steps ran since the server started.
    folders: VecDeque<(ByRun, PathBuf)>,
}

/// A command step at work. Dropping it hangs up its terminal.
struct Command {
    id: String,
    run: u64,
    step: usize,
    place: PathBuf,
    pty: Pty,
}

impl Automations {
    pub fn load(dir: &Path) -> Self {
        let runs = Runs::load_from(dir.join(crate::paths::AUTOMATION_RUNS.name()));
        let store = Saved::load_from(dir.join(crate::paths::AUTOMATIONS.name()), &runs);
        Self {
            engine: Some(Engine::new(store, runs)),
            checked_at: None,
            github: FromGitHub::default(),
            commands: Vec::new(),
            left_working: Vec::new(),
            phones: frames::Watched::default(),
            apps: HashMap::new(),
            news: VecDeque::new(),
            told: (0, false, false),
            tidy: Vec::new(),
            tidying: false,
        }
    }

    pub fn forget_client(&mut self, client: ClientId) {
        self.apps.remove(&client);
        self.phones.forget(client);
    }

    /// Ends the commands at work: the server stops.
    pub fn hang_up(&mut self) {
        self.commands.clear();
    }

    /// Whether a command step works in `place` or a folder in it.
    pub fn works_in(&self, place: &Path) -> bool {
        self.commands.iter().any(|c| c.place.starts_with(place))
    }

    fn entry(&self, id: u64) -> Option<&Entry> {
        self.engine.as_ref()?.store().get(id)
    }

    fn run(&self, id: u64) -> Option<&Run> {
        self.engine.as_ref()?.runs().get(id)
    }

    fn history(&self, id: u64) -> impl Iterator<Item = &Run> {
        self.engine.iter().flat_map(move |e| e.runs().of(id))
    }

    fn wanted(&self) -> Vec<Wanted> {
        let all = self.engine.as_ref().map(Engine::watching);
        Wanted::with_named(all.unwrap_or_default().iter())
    }
}

/// Whether this server may read GitHub at all.
fn github_allowed() -> bool {
    !crate::env_flag::off("ARAKUN_GITHUB") && !crate::host::github_read_only()
}

/// Why GitHub gave no answer.
struct NotRead {
    why: String,
    /// `gh` is not installed or not signed in: it stays so until someone
    /// does something.
    missing: bool,
}

/// Runs `gh` with `args` and gives what it printed, also when it failed over
/// a part of what was asked.
fn gh<T>(args: &[String], read: impl Fn(&[u8]) -> Option<T>) -> Result<T, NotRead> {
    if !github_allowed() {
        return Err(NotRead {
            why: t!("automations-server-github-off").to_string(),
            missing: true,
        });
    }
    let mut cmd = git::gh(&std::env::temp_dir());
    let out = git::output(cmd.args(args), GIT_REMOTE).map_err(|e| NotRead {
        why: e.to_string(),
        missing: !git::timed_out(&e),
    })?;
    read(&out.stdout).ok_or_else(|| {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let missing = GitHubCli::new().classify(&said).is_some();
        NotRead { why: said, missing }
    })
}

fn read_github(wanted: &[Wanted]) -> Result<Reading, NotRead> {
    gh(&github_args(wanted), |out| Reading::parse(out, wanted))
}

/// Where the code of a pull request is, and for a run with `cause` whether its
/// author is trusted.
fn pull_branch(repo: &str, number: u64, cause: &Cause) -> Result<PullBranch, String> {
    let api = |path: &str| {
        let args = ["api".to_string(), path.to_string()];
        gh(&args, |out| {
            let answer: serde_json::Value = serde_json::from_slice(out).ok()?;
            // An error GitHub names has a `message` in place of what was asked.
            answer["message"].is_null().then_some(answer)
        })
    };
    let is_me = |login: &str| {
        let me = api("user").ok();
        me.is_some_and(|me| {
            me["login"]
                .as_str()
                .is_some_and(|me| me.eq_ignore_ascii_case(login))
        })
    };
    PullBranch::read(repo, number, cause, is_me, api).map_err(|e| e.why)
}

impl Daemon {
    // ---- the loop ----

    /// The tick's part.
    pub(super) fn automations_tick(&mut self, cx: &mut Context<Self>) {
        let at = &mut self.automations.checked_at;
        if at.is_some_and(|at| at.elapsed() < CHECK_EVERY) {
            return;
        }
        *at = Some(Instant::now());
        self.end_settled_turns(cx);
        self.read_github_for_automations(cx);
        self.look_up_commits(cx);
        self.check_automations(cx);
    }

    fn check_automations(&mut self, cx: &mut Context<Self>) {
        self.with_automations(cx, |engine, facts, desk| engine.tick(facts, desk));
    }

    /// Lets the engine work with the server as its host. None when it is at
    /// work already, which no step's start leads to: what a session or a
    /// command reports comes later, as an event.
    fn with_automations<R>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Engine, &Facts, &mut Desk) -> R,
    ) -> Option<R> {
        let mut engine = self.automations.engine.take()?;
        let facts = self.automation_facts(cx);
        let mut desk = Desk { daemon: self, cx };
        let done = work(&mut engine, &facts, &mut desk);
        self.automations.engine = Some(engine);
        self.automations_told(cx);
        Some(done)
    }

    /// Changes the list, then tells.
    fn edit_automations<R>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Engine, u64) -> R,
    ) -> R {
        let engine = self.automations.engine.as_mut();
        // Nothing a step starts changes the list.
        let done = edit(engine.expect("the engine is not at work"), unix_now());
        // What a new one waits for is read at the next tick.
        self.automations.github.read_at = None;
        self.automations_told(cx);
        done
    }

    /// Passes on what the engine has to say, and what changed.
    fn automations_told(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = &mut self.automations.engine else {
            return;
        };
        let news = engine.take_news();
        let unsaved = engine.unsaved().then(|| engine.save().err()).flatten();
        let now = (
            engine.changes(),
            self.automations.github.missing,
            unsaved.is_some(),
        );
        if let Some(why) = unsaved.filter(|_| !self.automations.told.2) {
            eprintln!("arakun server: could not save its automations, so none runs: {why}");
        }
        let changed = std::mem::replace(&mut self.automations.told, now) != now;
        for news in news {
            self.automation_news(news, cx);
        }
        if changed {
            let apps: Vec<ClientId> = self.automations.apps.keys().copied().collect();
            for app in apps {
                self.sync_automations(app);
            }
            self.phone_automations_changed();
        }
    }

    // ---- facts ----

    fn automation_facts(&self, cx: &App) -> Facts {
        let FromGitHub {
            watched,
            made,
            missing,
            ..
        } = &self.automations.github;
        let mut facts = Facts {
            no_github: *missing,
            ..Facts::default()
        };
        // No trigger here waits for a session. An agent that runs an automation
        // is looked up in them (`Engine::refuses`).
        facts.sessions = (self.store.sessions.iter())
            .map(|s| SessionFacts {
                id: s.id.clone(),
                working: s.status == Status::Working,
                by: s.by_run,
            })
            .collect();
        let linked = self.pulls_of_runs(cx);
        watched.add_to(&mut facts, made, |p| {
            let link = linked.iter().find(|(repo, number, _)| {
                *number == p.number && repo.eq_ignore_ascii_case(&p.repo)
            });
            link.map(|(_, _, by)| *by)
        });
        facts
    }

    /// The pull requests the sessions of runs opened.
    fn pulls_of_runs(&self, cx: &App) -> Vec<(String, u64, ByRun)> {
        let of_runs = self.store.sessions.iter().filter(|s| s.by_run.is_some());
        of_runs
            .filter_map(|s| {
                let live = self.live.get(&s.id).map(|l| l.thread.read(cx).meta());
                let url = live.or_else(|| s.meta.clone())?.pr?;
                let (repo, number) = crate::linear::pr::parse_url(&url)?;
                Some((repo, number, s.by_run?))
            })
            .collect()
    }

    /// Reads what the automations that are on wait for, and nothing else.
    fn read_github_for_automations(&mut self, cx: &mut Context<Self>) {
        let wanted = self.automations.wanted();
        let github = &mut self.automations.github;
        github.watched.keep_only(&wanted);
        if wanted.is_empty() {
            github.missing = false;
            return;
        }
        let fresh = github.read_at.is_some_and(|at| at.elapsed() < READ_EVERY);
        if github.reading || fresh {
            return;
        }
        github.read_at = Some(Instant::now());
        github.reading = true;
        cx.spawn(async move |this, cx| {
            let (wanted, read) = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        let read = read_github(&wanted);
                        (wanted, read)
                    },
                    |panicked| {
                        let why = panicked.to_string();
                        (
                            Vec::new(),
                            Err(NotRead {
                                why,
                                missing: false,
                            }),
                        )
                    },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                let still = this.automations.wanted();
                let github = &mut this.automations.github;
                github.reading = false;
                let was = github.missing;
                match read {
                    Ok(read) => {
                        github.missing = false;
                        github.watched.take(&wanted, read, unix_now());
                        // One can have been turned off while GitHub was read.
                        github.watched.keep_only(&still);
                    }
                    Err(e) => {
                        github.missing = e.missing;
                        if !was {
                            let why = &e.why;
                            eprintln!(
                                "arakun server: could not read GitHub for its automations: {why}"
                            );
                        }
                    }
                }
                this.look_up_commits(cx);
                this.check_automations(cx);
            });
        })
        .detach();
    }

    /// Looks up which run made the commits the automations are about to be
    /// checked against. Until a commit is looked up it is left out of the
    /// facts: it could start the automation that made it.
    fn look_up_commits(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = &self.automations.engine else {
            return;
        };
        if self.automations.github.looking {
            return;
        }
        let sessions = self.store.sessions.iter().filter_map(|s| {
            let works = s.status == Status::Working;
            Worked::of(engine, s.by_run?, s.place.clone(), works, s.updated)
        });
        let folders = self.automations.github.folders.iter();
        let commands = folders.filter_map(|(by, at)| Worked::of(engine, *by, at.clone(), false, 0));
        let worked: Vec<Worked> = sessions.chain(commands).collect();
        let github = &mut self.automations.github;
        let shas: Vec<String> = github.watched.commits().map(str::to_string).collect();
        let unknown = github.made.unknown(&shas);
        if unknown.is_empty() {
            return;
        }
        if worked.is_empty() {
            let nobody = unknown.into_iter().map(|sha| (sha, None)).collect();
            return github.made.learn(nobody);
        }
        github.looking = true;
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    who_made(unknown, &worked)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.automations.github.looking = false;
                this.automations.github.made.learn(found);
                this.check_automations(cx);
            });
        })
        .detach();
    }

    /// What a run by hand of automation `id` is about. It answers from what
    /// is known, and otherwise reads GitHub once.
    fn event_for_run(
        &self,
        id: u64,
        number: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Event>, String>> {
        let Some(entry) = self.automations.entry(id) else {
            return Task::ready(Ok(None));
        };
        let trigger = entry.automation.trigger.clone();
        let wanted = match Event::to_run(&trigger, number, &self.automation_facts(cx)) {
            ToRun::About(event) => return Task::ready(Ok(event)),
            ToRun::Refused(why) => return Task::ready(Err(why)),
            ToRun::Read(wanted) => [wanted],
        };
        cx.background_spawn(crate::guard::task_or(
            async move {
                let read = read_github(&wanted).map_err(|e| e.why)?;
                Event::from_reading(&trigger, number, read).map(Some)
            },
            |panicked| Err(panicked.to_string()),
        ))
    }

    /// Runs automation `id` because a person or their agent asked, then calls
    /// `then` with the run, None when it is gone, or why it could not run.
    fn run_automation(
        &mut self,
        id: u64,
        pull: Option<u64>,
        cause: Cause,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Option<u64>, String>) + 'static,
    ) {
        let event = self.event_for_run(id, pull, cx);
        cx.spawn(async move |this, cx| {
            let event = event.await;
            let _ = this.update(cx, |this, cx| {
                let ran = event.and_then(|event| {
                    this.with_automations(cx, |engine, facts, desk| {
                        engine.run_now(id, cause, event, facts, desk)
                    })
                    .unwrap_or(Ok(None))
                    .map_err(NotRun::why)
                });
                then(this, ran);
            });
        })
        .detach();
    }

    /// Stops a run at work or in line, with the agent or the command at work
    /// in it. False when there is none.
    fn stop_automation_run(&mut self, run: u64, cx: &mut Context<Self>) -> bool {
        let Some(known) = self.automations.run(run) else {
            return false;
        };
        let session = known.session_at_work().map(str::to_string);
        self.with_automations(cx, |engine, facts, desk| engine.stop(run, facts, desk));
        // The engine only notes it: the agent or the command still works.
        self.automations.commands.retain(|c| c.run != run);
        if let Some(thread) = session.and_then(|id| Daemon::thread(self, &id)) {
            self.stop(&thread, false, cx);
        }
        true
    }

    // ---- how steps end ----

    /// A session said something: moves the run that started it on.
    pub(super) fn automation_thread_event(
        &mut self,
        id: &str,
        thread: &Entity<Thread>,
        ev: &ThreadEvent,
        cx: &mut Context<Self>,
    ) {
        let engine = self.automations.engine.as_ref();
        let Some((run, at)) = engine.and_then(|e| e.by_session(id)) else {
            return;
        };
        let Some(turn) = turn(thread.read(cx), ev) else {
            return;
        };
        self.automations.left_working.retain(|s| s != id);
        match turn {
            Turn::Works { asks } => {
                self.with_automations(cx, |engine, facts, desk| {
                    engine.waits_on_you(run, at, asks, facts, desk)
                });
            }
            Turn::Ended(end) => {
                self.with_automations(cx, |engine, facts, desk| {
                    engine.step_ended(run, at, end, facts, desk)
                });
            }
            Turn::Stopped => {
                self.with_automations(cx, |engine, facts, desk| engine.stop(run, facts, desk));
            }
            Turn::LeftWorking => self.automations.left_working.push(id.to_string()),
            Turn::Nothing => {}
        }
    }

    /// Ends the steps whose agent left subagents at work that are done now,
    /// and did not take another turn.
    fn end_settled_turns(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.automations.left_working) {
            let engine = self.automations.engine.as_ref();
            let Some((run, at)) = engine.and_then(|e| e.by_session(&id)) else {
                continue;
            };
            let works = Daemon::thread(self, &id).is_some_and(|t| {
                let t = t.read(cx);
                t.left_work_running() || status_of(t) == Status::Working
            });
            if works {
                self.automations.left_working.push(id);
                continue;
            }
            self.with_automations(cx, |engine, facts, desk| {
                engine.step_ended(run, at, StepEnd::Done, facts, desk)
            });
        }
    }

    /// Sessions were removed: a run waiting for one of them is stopped.
    pub(super) fn automation_sessions_removed(&mut self, ids: &[String], cx: &mut Context<Self>) {
        for id in ids {
            let engine = self.automations.engine.as_ref();
            if let Some((run, _)) = engine.and_then(|e| e.by_session(id)) {
                self.with_automations(cx, |engine, facts, desk| engine.stop(run, facts, desk));
            }
        }
    }

    /// Session `old` was handed to another agent and goes on as `new`.
    pub(super) fn automation_session_goes_on(&mut self, old: &str, new: &str) {
        if let Some(engine) = &mut self.automations.engine {
            engine.session_goes_on(old, new);
        }
    }

    /// Terminal `id` printed or ended. False when it is no command step's.
    pub(super) fn automation_command_woke(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let commands = &mut self.automations.commands;
        let Some(at) = commands.iter().position(|c| c.id == id) else {
            return false;
        };
        let Some(code) = commands[at].pty.output().exit else {
            return true;
        };
        let Command { run, step, .. } = commands.remove(at);
        self.with_automations(cx, |engine, facts, desk| match code {
            Some(code) => engine.step_ended(run, step, StepEnd::Exited(code), facts, desk),
            None => engine.stop(run, facts, desk),
        });
        true
    }

    // ---- folders ----

    /// The folder the steps of `run`, one of `a`, work in. An environment that
    /// is gone is an error: its work must not land in the main folder instead.
    fn automation_folder(
        &mut self,
        run: &Run,
        a: &Automation,
        event: Option<&Event>,
        cx: &mut Context<Self>,
    ) -> Result<Folder, String> {
        if !needs_folder(a) {
            return Ok(Folder::None);
        }
        let Some(root) = a.project.clone() else {
            return Err(t!("palette-rule-no-folder").to_string());
        };
        if self.store.place(&root).is_none() || !root.is_dir() {
            let folder = root.display().to_string();
            return Err(t!("palette-rule-folder-gone", folder = folder).to_string());
        }
        let cause = run.cause.clone();
        let to_vet = pull_to_vet(a, &run.cause, event);
        let ready = to_vet.is_none();
        let vet = move || match to_vet {
            Some((slug, number)) => pull_branch(&slug, number, &cause)?.lets_work(&cause),
            None => Ok(()),
        };
        let work: MakeEnv = match &a.runs_in {
            RunsIn::Main | RunsIn::Environment(_) => {
                let folder = self.automation_old_folder(a, &root)?;
                if ready {
                    return Ok(Folder::At(folder));
                }
                let (run, a) = (run.id, a.clone());
                cx.spawn(async move |this, cx| {
                    let vetted = cx
                        .background_spawn(crate::guard::task_or(async move { vet() }, |panicked| {
                            Err(panicked.to_string())
                        }))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        // Looked up again: it can be gone by now.
                        let folder = vetted.and_then(|()| this.automation_old_folder(&a, &root));
                        this.with_automations(cx, |engine, facts, desk| {
                            engine.folder_made(run, folder, facts, desk)
                        });
                    });
                })
                .detach();
                return Ok(Folder::Making);
            }
            RunsIn::NewEachTime => {
                let branch = branch_name(&a.name);
                Box::new(move |repo, project| {
                    vet()?;
                    new_env(repo, project, &branch, None)
                })
            }
            RunsIn::PullRequest => {
                let event = event.and_then(|e| Some((e.repo.clone(), e.number?)));
                let (slug, number) =
                    event.ok_or_else(|| t!("automations-no-pull-request").to_string())?;
                let cause = run.cause.clone();
                Box::new(move |repo, project| {
                    pull_env(repo, project, &pull_branch(&slug, number, &cause)?, &cause)
                })
            }
        };
        let run = run.id;
        let folder_name = self.store.place(&root).map(Place::name).unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let repo = root.clone();
            let made = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        let name = store::repo(&repo)
                            .and_then(|(shared, _)| store::repo_name(&shared))
                            .unwrap_or(folder_name);
                        let mut made = work(&repo, &name)?;
                        made.path = crate::platform::canonicalize(&made.path).unwrap_or(made.path);
                        let meta = PlaceMeta::read(&made.path);
                        Ok((made, meta))
                    },
                    |panicked| Err(panicked.to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                let folder =
                    made.and_then(|(made, meta)| this.automation_env(run, &root, made, meta, cx));
                this.with_automations(cx, |engine, facts, desk| {
                    engine.folder_made(run, folder, facts, desk)
                });
            });
        })
        .detach();
        Ok(Folder::Making)
    }

    /// The project's folder `root`, or the environment `a` names.
    fn automation_old_folder(&self, a: &Automation, root: &Path) -> Result<PathBuf, String> {
        let RunsIn::Environment(path) = &a.runs_in else {
            return Ok(root.to_path_buf());
        };
        let here = self.store.place(path).is_some() && path.is_dir();
        if here && !self.being_deleted(path) {
            Ok(path.clone())
        } else {
            Err(Skip::EnvironmentGone.describe())
        }
    }

    /// Makes the environment of run `run` a place, with its project's agent
    /// and settings, as a device's new one is.
    fn automation_env(
        &mut self,
        run: u64,
        project: &Path,
        made: Made,
        meta: PlaceMeta,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, String> {
        let path = made.path;
        let Some(home) = self.store.place(project).cloned() else {
            let folder = project.display().to_string();
            return Err(t!("palette-rule-folder-gone", folder = folder).to_string());
        };
        if self.store.place(&path).is_none() {
            self.offer_place(&path, home.agent)?;
        } else {
            self.admit(&path)?;
        }
        let by = self.automations.run(run).map(|r| ByRun {
            run,
            automation: r.automation,
        });
        if let Some(place) = self.store.place_mut(&path) {
            if place.picks.is_empty() {
                place.picks.clone_from(&home.picks);
            }
            // Only one made for this run alone goes by itself later on.
            if made.fresh {
                place.made_for = by;
            }
        }
        self.meta.insert(path.clone(), meta);
        // The sandbox learns of the folder before an agent starts there.
        self.save_store();
        self.sync_inbox(cx);
        Ok(path)
    }

    /// Removes the environments made for older runs of the automations in
    /// `tidy`, when nothing would be lost with them: nothing uncommitted, no
    /// ignored file but build output, and every commit in the default branch
    /// on origin.
    fn tidy_run_environments(&mut self, cx: &mut Context<Self>) {
        if self.automations.tidying {
            return;
        }
        let of = std::mem::take(&mut self.automations.tidy);
        let old: Vec<PathBuf> = of
            .iter()
            .flat_map(|id| past_kept(&self.store.places, *id))
            .collect();
        if old.is_empty() {
            return;
        }
        self.automations.tidying = true;
        cx.spawn(async move |this, cx| {
            for path in old {
                let unused = |this: &Self, cx: &App| this.unused(&path, cx);
                if !matches!(this.update(cx, |this, cx| unused(this, cx)), Ok(true)) {
                    continue;
                }
                let at = path.clone();
                let deletion = cx
                    .background_spawn(crate::guard::task_or(
                        async move { nothing_of_its_own(&at) },
                        |_| None,
                    ))
                    .await;
                let Some(deletion) = deletion else {
                    continue;
                };
                // Something may have started there meanwhile.
                let begun = this.update(cx, |this, cx| {
                    let go = unused(this, cx) && this.begin_deletion(deletion.clone()).is_ok();
                    if go {
                        this.deleting.insert(path.clone());
                        this.hang_up_terms_in(&path);
                    }
                    go
                });
                if !matches!(begun, Ok(true)) {
                    continue;
                }
                let done = cx
                    .background_spawn(crate::guard::task_or(
                        async move { finish_deletion(&deletion) },
                        |panicked| Err(panicked.to_string()),
                    ))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let (false, Some(why)) = this.deletion_done(&path, done, cx) {
                        eprintln!("arakun server: kept {}: {why}", path.display());
                    }
                });
            }
            let _ = this.update(cx, |this, cx| {
                this.automations.tidying = false;
                // A run may have ended meanwhile.
                this.tidy_run_environments(cx);
            });
        })
        .detach();
    }

    /// Whether nobody works in the environment at `path`, looks at a session
    /// in it, or has a pull request from it.
    fn unused(&self, path: &Path, cx: &App) -> bool {
        let mut sessions = (self.store.sessions.iter()).filter(|s| s.place.starts_with(path));
        self.deletable(path, cx).is_ok()
            && !self.terms.values().any(|t| t.place.starts_with(path))
            && !sessions.any(|s| {
                let live = self.live.get(&s.id).map(|l| l.thread.read(cx).meta());
                let meta = live.or_else(|| s.meta.clone());
                self.watched(&s.id) || meta.is_some_and(|m| m.pr.is_some())
            })
    }

    // ---- the apps ----

    /// An app follows the automations from now on.
    fn follow_automations(&mut self, client: ClientId) {
        self.automations.apps.insert(client, Sent::default());
        self.sync_automations(client);
        for notice in std::mem::take(&mut self.automations.news) {
            self.transport.send(client, notice.message());
        }
    }

    fn sync_automations(&mut self, client: ClientId) {
        let missing = self.automations.github.missing;
        let (Some(engine), Some(sent)) = (
            &self.automations.engine,
            self.automations.apps.get_mut(&client),
        ) else {
            return;
        };
        for frame in wire::parts(sent.next(engine, missing)) {
            self.transport.send(client, frame);
        }
    }

    /// Does what an app asks for and answers it. The change itself goes out
    /// first, so the app knows of what the answer names.
    fn automation_call(
        &mut self,
        client: ClientId,
        reference: u64,
        call: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let done = match serde_json::from_value::<Call>(call) {
            Err(_) => Err(Refused::TooOld),
            Ok(Call::Run { id, pull, command }) => {
                let cause = Asker::cause(command);
                return self.run_automation(id, pull, cause, cx, move |this, ran| {
                    let done = match ran {
                        Ok(Some(run)) => Ok(Done {
                            run: Some(run),
                            ..Done::default()
                        }),
                        Ok(None) => Err(Refused::Gone),
                        Err(why) => Err(Refused::Says(why)),
                    };
                    this.transport.send(client, answer(reference, done));
                });
            }
            Ok(Call::Add { automation }) => self.taken_in(*automation).and_then(|a| {
                let added = self.edit_automations(cx, |e, now| e.add(a, now));
                let id = added.map_err(refused)?;
                Ok(Done {
                    id: Some(id),
                    ..Done::default()
                })
            }),
            Ok(Call::Change { automation }) => self.taken_in(*automation).and_then(|a| {
                let id = a.id;
                let changed = self.edit_automations(cx, |e, now| e.change(a, now));
                found(changed.map_err(refused)?, id)
            }),
            Ok(Call::Remove { id }) => found(self.edit_automations(cx, |e, _| e.remove(id)), id),
            Ok(Call::SetOn { id, on }) => found(
                self.edit_automations(cx, |e, now| e.set_on(id, on, now)),
                id,
            ),
            Ok(Call::Stop { run }) => match self.stop_automation_run(run, cx) {
                true => Ok(Done {
                    run: Some(run),
                    ..Done::default()
                }),
                false => Err(Refused::Gone),
            },
        };
        self.transport.send(client, answer(reference, done));
    }

    /// `a` as this server keeps it, or why it can't run here.
    fn taken_in(&self, a: Automation) -> Result<Automation, Refused> {
        let a = Automation {
            place: crate::automation::Place::ThisComputer,
            ..a
        };
        a.fits_server().map_err(refused)?;
        match &a.project {
            Some(root) if self.store.place(root).is_none() => {
                let folder = root.display().to_string();
                let gone = t!("palette-rule-folder-gone", folder = folder);
                Err(Refused::Says(gone.to_string()))
            }
            _ => Ok(a),
        }
    }

    // ---- phones ----

    /// A device's message about automations.
    pub(super) fn automation_message(
        &mut self,
        client: ClientId,
        msg: ClientMsg,
        cx: &mut Context<Self>,
    ) {
        let watched = &mut self.automations.phones;
        match msg {
            ClientMsg::AutomationSync => return self.follow_automations(client),
            ClientMsg::AutomationCall { reference, call } => {
                return self.automation_call(client, reference, call, cx);
            }
            ClientMsg::Automations => watched.watch_list(client),
            ClientMsg::Automation { id } => watched.watch_history(client, id),
            ClientMsg::AutomationsClose => watched.forget(client),
            ClientMsg::AutomationOn { id, on } => {
                // The phone turned its switch already: it gets the list even
                // when nothing changed, so one that did not take goes back.
                watched.watch_list(client);
                self.edit_automations(cx, |e, now| e.set_on(id, on, now));
            }
            ClientMsg::AutomationRun { id } => {
                return self.run_automation(id, None, Cause::ByHand, cx, move |this, ran| {
                    let run = ran.as_ref().map_err(String::as_str).map(|run| {
                        let run = this.automations.run((*run)?)?;
                        Some((this.automations.entry(id)?, run))
                    });
                    this.transport.send(client, frames::ran(id, run));
                });
            }
            _ => return,
        }
        self.phone_automations_changed();
    }

    /// Sends each watching phone its list and history again, if they read
    /// otherwise than what it got last.
    fn phone_automations_changed(&mut self) {
        let mut watched = std::mem::take(&mut self.automations.phones);
        let due = watched.due(
            || self.phone_automation_list(),
            |id| self.phone_automation_history(id),
        );
        self.automations.phones = watched;
        for (client, frame) in due {
            for frame in wire::parts(frame) {
                self.transport.send(client, frame);
            }
        }
    }

    fn phone_automation_list(&self) -> String {
        let entries: Vec<(&Entry, Option<String>)> = (self.automations.engine.iter())
            .flat_map(|e| e.store().iter())
            .map(|e| {
                let project = e.automation.project.as_deref();
                let place = project.and_then(|p| self.store.place(p));
                (e, place.map(Place::name))
            })
            .collect();
        let missing = self.automations.github.missing;
        let rows: Vec<frames::Row> = entries
            .iter()
            .map(|(entry, project)| {
                let a = &entry.automation;
                let runs: Vec<&Run> = self.automations.history(a.id).collect();
                frames::Row {
                    entry,
                    needs_github: missing && a.on && a.trigger.needs_github(),
                    project: project.as_deref(),
                    last: frames::shown(runs.into_iter()).map(|r| (r, self.phone_run_session(r))),
                }
            })
            .collect();
        frames::list(&phone::host_name(), &rows)
    }

    fn phone_automation_history(&self, id: u64) -> String {
        let Some(entry) = self.automations.entry(id) else {
            return frames::gone(id);
        };
        let runs = self.automations.history(id);
        let runs: Vec<_> = runs.map(|r| (r, self.phone_run_session(r))).collect();
        frames::history(entry, &runs)
    }

    /// The session `run` started, while there is one to open.
    fn phone_run_session(&self, run: &Run) -> Option<String> {
        let id = frames::session(run)?;
        self.store.session(id).map(|s| s.id.clone())
    }

    // ---- notices ----

    fn automation_news(&mut self, news: News, cx: &mut Context<Self>) {
        let (automation, run) = match news {
            News::TurnedOff { id, name } => {
                return self.tell_apps(Notice {
                    id,
                    kind: NoticeKind::TurnedOff,
                    title: t!("automations-title").to_string(),
                    body: limits::turned_off(&name),
                });
            }
            News::Ended { automation, run } => (automation, run),
        };
        let how = match &run.state {
            RunState::Failed(_) => "failed",
            RunState::Stopped => "was stopped",
            _ => "is done",
        };
        eprintln!(
            "arakun server: run {} of automation {} {how}",
            run.id, automation.id
        );
        if let Some((went_well, body)) = end_notice(&automation, &run) {
            let kind = match went_well {
                true => NoticeKind::Done,
                false => NoticeKind::Failed,
            };
            self.tell_apps(Notice {
                id: automation.id,
                kind,
                title: automation.name.clone(),
                body,
            });
        }
        // An agent's own failure its session says already.
        if automation.tell_me != TellMe::Never
            && frames::needs_notice(&run)
            && let Some(why) = frames::failure(&automation.steps, &run)
        {
            self.tell_phones(notify::Kind::Error, &automation, &automation.name, &why, cx);
        }
        if automation.runs_in == RunsIn::NewEachTime {
            self.automations.tidy.push(automation.id);
            self.tidy_run_environments(cx);
        }
    }

    /// Sends a notice to the apps that follow, or keeps it for the next one.
    fn tell_apps(&mut self, notice: Notice) {
        let Automations { apps, news, .. } = &mut self.automations;
        if apps.is_empty() {
            keep_news(news, notice);
            return;
        }
        for app in apps.keys() {
            self.transport.send(*app, notice.message());
        }
    }

    fn tell_phones(
        &mut self,
        kind: notify::Kind,
        a: &Automation,
        title: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let computer = self.settings.relay_label().unwrap_or_default();
        let candidate = notify::Candidate {
            session: frames::notice_key(a.id),
            kind,
            turn_secs: None,
            payload: push::automation_notice(kind, a.id, &computer, title, text),
        };
        let looking = self.automations.phones.on(a.id);
        let looking = looking
            .filter(|client| !self.hidden.contains(client))
            .filter_map(|client| self.transport.device_of(client))
            .collect();
        let now = offer_notice(
            &mut self.notifier,
            candidate,
            &self.access.lock().unwrap().devices,
            &looking,
            &self.heard_idle,
            Instant::now(),
        );
        self.push_notices(now, cx);
        self.time_notices(cx);
    }

    /// Whether what a waiting notice about automation `id` says still holds.
    /// One whose history a phone has on screen is seen.
    pub(super) fn automation_notice_holds(&self, id: u64, kind: notify::Kind) -> bool {
        let seen = (self.automations.phones.on(id)).any(|client| !self.hidden.contains(&client));
        let failed = |run: &Run| matches!(run.state, RunState::Failed(_));
        !seen
            && self.automations.entry(id).is_some()
            && (kind != notify::Kind::Error
                || self.automations.history(id).next().is_some_and(failed))
    }
}

fn refused(why: Invalid) -> Refused {
    Refused::Says(why.describe())
}

fn found(there: bool, id: u64) -> Result<Done, Refused> {
    match there {
        true => Ok(Done {
            id: Some(id),
            ..Done::default()
        }),
        false => Err(Refused::Gone),
    }
}

fn keep_news(news: &mut VecDeque<Notice>, notice: Notice) {
    news.push_back(notice);
    let extra = news.len().saturating_sub(NEWS_KEPT);
    news.drain(..extra);
}

/// The environments made for runs of `automation` before its last
/// [`ENVIRONMENTS_KEPT`], oldest first.
fn past_kept(places: &[Place], automation: u64) -> Vec<PathBuf> {
    let mut made: Vec<(u64, &Path)> = places
        .iter()
        .filter_map(|p| Some((p.made_for?, p.path.as_path())))
        .filter(|(by, _)| by.automation == automation)
        .map(|(by, path)| (by.run, path))
        .collect();
    made.sort_by_key(|(run, _)| Reverse(*run));
    let past = made.into_iter().skip(ENVIRONMENTS_KEPT).rev();
    past.map(|(_, path)| path.to_path_buf()).collect()
}

/// The deletion of the environment at `path`, when nothing would be lost with
/// it. Its branch goes too: all of it is in origin's default branch.
fn nothing_of_its_own(path: &Path) -> Option<Deletion> {
    let repo = removable(path).ok()?;
    if !git::status(path).is_ok_and(|c| c.is_empty()) || ignored_files_kept(path) {
        return None;
    }
    let default = git::origin_default_branch(path);
    let base = format!("refs/remotes/origin/{default}");
    git::read(path, &["merge-base", "--is-ancestor", "HEAD", &base]).ok()?;
    Some(Deletion {
        place: path.to_path_buf(),
        repo,
        // Someone may have checked the default branch out there.
        branch: store::branch(path).filter(|b| *b != default),
    })
}

/// The server, as the engine asks it for things.
pub(super) struct Desk<'a, 'b> {
    daemon: &'a mut Daemon,
    cx: &'a mut Context<'b, Daemon>,
}

impl Desk<'_, '_> {
    /// The agent of a step that names none is its folder's.
    fn step_agent(&self, agent: Option<&str>, folder: Option<&Path>) -> Option<AgentKind> {
        match agent {
            Some(id) => AgentKind::parse(id),
            None => self.daemon.store.place(folder?).map(|p| p.agent),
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
        let agent = self
            .step_agent(agent, Some(folder))
            .ok_or_else(|| t!("palette-cmd-rule-agent-failed").to_string())?;
        self.daemon.admit(folder)?;
        let by = ByRun {
            run: job.run.id,
            automation: job.automation.id,
        };
        let id = self.daemon.start_session_for(
            folder,
            agent,
            Some(job.automation.name.clone()),
            prompt.to_string(),
            Some((by, model.map(str::to_string))),
            self.cx,
        );
        Ok(Started::Session(id))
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
        self.daemon.admit(folder)?;
        let (run, step) = (job.run.id, job.step);
        let id = format!("automation-{run}-{step}");
        let env = env
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()));
        let pty = Pty::spawn(
            id.clone(),
            folder.to_path_buf(),
            Some(crate::platform::run_once(command)),
            env.collect(),
            SIZE,
            self.daemon.term_wake.clone(),
        )
        .map_err(|e| {
            eprintln!("arakun server: could not start the command of run {run}: {e}");
            t!("palette-cmd-rule-no-terminal", command = command).to_string()
        })?;
        let by = ByRun {
            run,
            automation: job.automation.id,
        };
        let automations = &mut self.daemon.automations;
        let folders = &mut automations.github.folders;
        folders.push_back((by, folder.to_path_buf()));
        let extra = folders.len().saturating_sub(FOLDERS_KEPT);
        folders.drain(..extra);
        automations.commands.push(Command {
            id,
            run,
            step,
            place: folder.to_path_buf(),
            pty,
        });
        Ok(Started::Going)
    }

    fn show_notice(&mut self, job: &Job, text: &str) -> Result<Started, String> {
        // A reminder's name already holds its text.
        let title = match job.automation.trigger {
            Trigger::At { at } => reminder_title(at, unix_now()),
            _ => job.automation.name.clone(),
        };
        self.daemon.tell_apps(Notice {
            id: job.automation.id,
            kind: NoticeKind::Said,
            title: title.clone(),
            body: text.to_string(),
        });
        let kind = notify::Kind::Done;
        self.daemon
            .tell_phones(kind, job.automation, &title, text, self.cx);
        Ok(Started::Done)
    }

    fn merge(&mut self, _: &Job, _: &str) -> Result<Started, String> {
        Err(Invalid::ServerMerges.describe())
    }
}

impl Host for Desk<'_, '_> {
    fn folder(
        &mut self,
        run: &Run,
        a: &Automation,
        event: Option<&Event>,
    ) -> Result<Folder, String> {
        self.daemon.automation_folder(run, a, event, self.cx)
    }

    fn nearly_used(&self, a: &Automation) -> bool {
        let folder = match &a.runs_in {
            RunsIn::Environment(path) => Some(path),
            _ => a.project.as_ref(),
        };
        let five_hour = plan::latest().and_then(|p| p.five_hour_at(unix_now()));
        a.steps.iter().any(|step| {
            matches!(step, Step::Agent { agent, .. } if self
                .step_agent(agent.as_deref(), folder.map(PathBuf::as_path))
                .is_some_and(|kind| limits::nearly_used(kind, five_hour)))
        })
    }

    fn at_once(&self) -> usize {
        crate::settings::read(|s| s.general.automations_at_once).into()
    }

    fn now(&self) -> u64 {
        unix_now()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environments_of_the_last_five_runs_stay() {
        let place = |name: &str, made: Option<(u64, u64)>| Place {
            path: PathBuf::from("/w").join(name),
            agent: AgentKind::Claude,
            picks: Vec::new(),
            sandbox: None,
            made_for: made.map(|(automation, run)| ByRun { run, automation }),
        };
        let mut all = vec![place("checkout", None)];
        all.extend([9, 3, 7, 1, 5, 11, 13].map(|run| place(&format!("a{run}"), Some((1, run)))));
        all.push(place("b2", Some((2, 2))));
        assert_eq!(past_kept(&all, 1), ["/w/a1", "/w/a3"].map(PathBuf::from));
        assert!(past_kept(&all, 2).is_empty());
    }

    #[test]
    fn notices_wait_for_an_app_the_newest_first_to_stay() {
        let mut news = VecDeque::new();
        for id in 0..25 {
            keep_news(
                &mut news,
                Notice {
                    id,
                    kind: NoticeKind::Said,
                    title: "Brief".into(),
                    body: "Up".into(),
                },
            );
        }
        assert_eq!(news.len(), NEWS_KEPT);
        assert_eq!((news[0].id, news[19].id), (5, 24));
    }

    #[test]
    fn only_an_environment_with_nothing_of_its_own_goes() {
        let root = std::env::temp_dir().join(format!("arakun-server-tidy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (origin, clone, env) = (root.join("origin"), root.join("clone"), root.join("env"));
        std::fs::create_dir_all(&origin).unwrap();
        let run = |dir: &Path, args: &[&str]| {
            let out = git::git(dir)
                .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        run(&origin, &["init", "-qb", "main"]);
        run(&origin, &["commit", "--allow-empty", "-qm", "Start"]);
        let (from, to) = (origin.to_str().unwrap(), clone.to_str().unwrap());
        run(&root, &["clone", "-q", from, to]);
        run(
            &clone,
            &["worktree", "add", "-qb", "brief", env.to_str().unwrap()],
        );

        assert_eq!(nothing_of_its_own(&clone), None, "the main folder stays");
        let gone = nothing_of_its_own(&env).unwrap();
        assert_eq!(
            (gone.place, gone.branch),
            (env.clone(), Some("brief".into()))
        );

        std::fs::write(env.join("notes.md"), "Mine").unwrap();
        assert_eq!(nothing_of_its_own(&env), None, "a file git does not have");
        run(&env, &["add", "."]);
        run(&env, &["commit", "-qm", "Notes"]);
        assert_eq!(nothing_of_its_own(&env), None, "a commit of its own");
        let _ = std::fs::remove_dir_all(&root);
    }
}
