//! What the automations that wait on GitHub are checked against. The GitHub
//! poll reads it (`github::watched`); here it is kept, joined with which run
//! made which commit, and turned into the event of a run by hand.

use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _, Context, Task, Window};

use super::Shell;
use crate::automation::{
    ByRun, Engine, Event, Facts, Makers, Reading, Trigger, Wanted, Watched, Worked, who_made,
};
use crate::github::pr::{ItemRef, gh_host};
use crate::model::{Status, unix_now};
use crate::t;

/// Folders of command steps kept to know whose commits are in them.
const COMMANDS_KEPT: usize = 100;

#[derive(Default)]
pub(super) struct FromGitHub {
    watched: Watched,
    made: Makers,
    /// Commits are being looked up.
    looking: bool,
    /// Where command steps ran since Arakun started. Of an agent step, its
    /// session says so.
    commands: Vec<(ByRun, PathBuf)>,
}

impl FromGitHub {
    pub(super) fn command_ran(&mut self, by: ByRun, folder: PathBuf) {
        self.commands.push((by, folder));
        let extra = self.commands.len().saturating_sub(COMMANDS_KEPT);
        self.commands.drain(..extra);
    }

    /// The runs whose command steps are known, with where they ran.
    pub(super) fn commands(&self) -> impl Iterator<Item = (&ByRun, &Path)> {
        self.commands.iter().map(|(by, at)| (by, at.as_path()))
    }

    /// Where the command steps of run `run` ran.
    pub(super) fn command_folder(&self, run: u64) -> Option<&Path> {
        self.commands()
            .find(|(by, _)| by.run == run)
            .map(|(_, at)| at)
    }
}

impl Shell {
    /// Whether automation `id` is on and can't start, because its trigger
    /// needs GitHub and GitHub is signed out or read-only. Its row says
    /// `Needs GitHub` then, as what it waits for does from the next check on.
    #[allow(dead_code)] // the Automations tab (ARAKUN-1604)
    pub(super) fn automation_needs_github(&self, id: u64, cx: &App) -> bool {
        !self.github.read(cx).usable()
            && self
                .automation(id)
                .is_some_and(|e| e.automation.on && e.automation.trigger.needs_github())
    }

    /// Has the GitHub poll read what the automations that are on wait for,
    /// and nothing else.
    pub(super) fn sync_automation_reads(&mut self, cx: &mut Context<Self>) {
        let wanted = Wanted::by(self.automations().map(|e| &e.automation));
        self.automations.github.watched.keep_only(&wanted);
        self.github.update(cx, |g, cx| g.watch_repos(wanted, cx));
    }

    /// The poll read GitHub.
    pub(super) fn automations_read(
        &mut self,
        asked: &[Wanted],
        reading: Reading,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for repo in &reading.missing {
            eprintln!("arakun: GitHub did not answer about {repo}, which an automation watches");
        }
        let github = &mut self.automations.github;
        github.watched.take(asked, reading, unix_now());
        // An automation can have been turned off while GitHub was read.
        let wanted = Wanted::by(self.automations().map(|e| &e.automation));
        self.automations.github.watched.keep_only(&wanted);
        self.look_up_commits(window, cx);
        self.check_automations(window, cx);
    }

    /// Looks up which run made the commits the automations are about to be
    /// checked against. Until a commit is looked up it is left out of the
    /// facts: it could start the automation that made it.
    pub(super) fn look_up_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.automations.github.looking {
            return;
        }
        let Some(engine) = &self.automations.engine else {
            return;
        };
        let mut shas: Vec<String> = Vec::new();
        let watched = &self.automations.github.watched;
        shas.extend(watched.pulls().iter().map(|p| p.head.clone()));
        shas.extend(watched.heads().iter().map(|h| h.sha.clone()));
        let failed = self.failed_ci(engine, cx);
        shas.extend(failed.into_iter().map(|(_, run)| run.head_sha.clone()));
        let worked = self.worked(engine);
        let github = &mut self.automations.github;
        let unknown = github.made.unknown(&shas);
        if unknown.is_empty() {
            return;
        }
        if worked.is_empty() {
            let nobody = unknown.into_iter().map(|sha| (sha, None)).collect();
            return github.made.learn(nobody);
        }
        github.looking = true;
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    who_made(unknown, &worked)
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let github = &mut this.automations.github;
                github.looking = false;
                github.made.learn(found);
                this.check_automations(window, cx);
            });
        })
        .detach();
    }

    /// Where the runs of automations that wait on GitHub worked, and when. A
    /// session that went on after its run still works for it.
    fn worked(&self, engine: &Engine) -> Vec<Worked> {
        let waits = |by: &ByRun| {
            let entry = engine.store().get(by.automation);
            entry.is_some_and(|e| e.automation.trigger.needs_github())
        };
        let window = |by: ByRun, folder: PathBuf, works: bool, last: u64| {
            let run = engine.runs().get(by.run)?;
            let works = works || engine.active().iter().any(|a| a.run().id == by.run);
            Some(Worked {
                by,
                folder,
                from: run.started,
                until: (!works).then(|| run.ended.unwrap_or(run.started).max(last)),
            })
        };
        let environments = self.projects.iter().flat_map(|p| &p.environments);
        let sessions = environments
            .filter(|e| e.remote.is_none())
            .flat_map(|e| e.sessions.iter().map(move |s| (e, s)))
            .filter_map(|(e, s)| {
                let by = s.by_run.filter(waits)?;
                let works = s.status == Status::Working;
                window(by, e.path.clone(), works, s.updated)
            });
        let commands = &self.automations.github.commands;
        let commands = commands
            .iter()
            .filter(|(by, _)| waits(by))
            .filter_map(|(by, folder)| window(*by, folder.clone(), false, 0));
        sessions.chain(commands).collect()
    }

    /// The failed CI runs of the projects an automation that is on watches.
    fn failed_ci<'a>(&'a self, engine: &Engine, cx: &'a App) -> Vec<(PathBuf, &'a crate::ci::Run)> {
        let ci = self.ci.read(cx);
        let mut projects: Vec<PathBuf> = engine
            .store()
            .iter()
            .filter(|e| e.automation.on)
            .filter_map(|e| match &e.automation.trigger {
                Trigger::CiFailed { project, .. } => project.clone(),
                _ => None,
            })
            .collect();
        projects.sort();
        projects.dedup();
        projects
            .into_iter()
            .flat_map(|project| {
                let runs = ci.repo(&project).into_iter().flat_map(|repo| &repo.runs);
                runs.filter(|r| r.state() == crate::ci::State::Failed)
                    .map(move |r| (project.clone(), r))
            })
            .collect()
    }

    /// Adds what the poll read, and the failed CI runs, to `facts`.
    pub(super) fn add_github_facts(&self, engine: &Engine, facts: &mut Facts, cx: &App) {
        let FromGitHub { watched, made, .. } = &self.automations.github;
        facts.no_github = !self.github.read(cx).usable();
        if facts.me.is_empty() {
            facts.me.clone_from(&watched.me);
        }
        let linked = self.pulls_of_runs();
        for p in watched.pulls() {
            let Some(head_by) = made.of(&p.head) else {
                continue;
            };
            let link = linked.iter().find(|(item, _)| {
                item.number == p.number && item.repo.eq_ignore_ascii_case(&p.repo)
            });
            let mut p = p.clone();
            p.head_by = head_by;
            // Seen on GitHub before its session says so: by its commit.
            p.by = link.map(|(_, by)| *by).or(head_by);
            facts.pulls.push(p);
        }
        for h in watched.heads() {
            if let Some(by) = made.of(&h.sha) {
                let mut h = h.clone();
                h.by = by;
                facts.heads.push(h);
            }
        }
        for (project, run) in self.failed_ci(engine, cx) {
            if let Some(by) = made.of(&run.head_sha) {
                facts.failed_runs.push(crate::automation::FailedRun {
                    project,
                    branch: run.head_branch.clone(),
                    id: run.id,
                    at: crate::ci::parse_time(&run.updated_at).unwrap_or(0),
                    url: run.url.clone(),
                    sha: run.head_sha.clone(),
                    by,
                });
            }
        }
    }

    /// The pull requests the sessions of runs opened.
    fn pulls_of_runs(&self) -> Vec<(ItemRef, ByRun)> {
        let host = gh_host();
        let environments = self.projects.iter().flat_map(|p| &p.environments);
        environments
            .flat_map(|e| &e.sessions)
            .filter_map(|s| {
                let by = s.by_run?;
                let url = s.meta.as_ref()?.pr.as_ref()?;
                Some((ItemRef::from_url_on(url, &host)?, by))
            })
            .collect()
    }

    // ---- a run by hand ----

    /// The event a run by hand of automation `id` is about, for
    /// [`Shell::run_now`]: pull request `number` of the trigger's repository,
    /// or the branch's current head, its newest failed run, or the session.
    /// A trigger that names its pull request takes that one, whatever
    /// `number` is. Ok(None): the trigger has no event. It answers from what
    /// is known, and otherwise reads GitHub once.
    pub(super) fn event_for_run(
        &self,
        id: u64,
        number: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<Event>, String>> {
        let (Some(entry), Some(engine)) = (self.automation(id), &self.automations.engine) else {
            return Task::ready(Ok(None));
        };
        let trigger = entry.automation.trigger.clone();
        if !trigger.needs_github() {
            let event = Event::picked(&trigger, None, &Facts::default());
            return Task::ready(Ok(event));
        }
        let facts = self.automation_facts(engine, cx);
        if let Some(event) = Event::picked(&trigger, number, &facts) {
            return Task::ready(Ok(Some(event)));
        }
        if trigger.from_pull() && trigger.pull().is_none() && number.is_none() {
            return Task::ready(Err(t!("automations-pick-pull").to_string()));
        }
        let nothing = || t!("automations-no-event").to_string();
        let Some(wanted) = Wanted::for_event(&trigger, number) else {
            return Task::ready(Err(nothing()));
        };
        cx.background_spawn(crate::guard::task_or(
            async move {
                let wanted = [wanted];
                let read = crate::github::watched::read(&wanted).map_err(|e| e.text())?;
                let facts = Facts {
                    me: read.me,
                    pulls: read.pulls,
                    heads: read.heads,
                    ..Facts::default()
                };
                let event = Event::picked(&trigger, number, &facts);
                event.map(Some).ok_or_else(nothing)
            },
            |panicked| Err(panicked.to_string()),
        ))
    }

    /// Runs automation `id` because the person pressed Run now, about pull
    /// request `number` when they picked one, and says so when it can't.
    pub(super) fn run_automation_on(
        &mut self,
        id: u64,
        number: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let event = self.event_for_run(id, number, cx);
        cx.spawn_in(window, async move |this, cx| {
            let event = event.await;
            let _ = this.update_in(cx, |this, window, cx| match event {
                Ok(event) => {
                    let view = this.views.automations.clone();
                    view.update(cx, |v, cx| v.runs(id, window, cx));
                    this.run_by_hand(id, event, window, cx);
                }
                Err(why) => this.run_refused(id, &why, cx),
            });
        })
        .detach();
    }
}
