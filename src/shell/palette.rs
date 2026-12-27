//! Ctrl+K from the shell's side: what the palette lists (sessions of every
//! project, GitHub, runs, branches, views, commands, settings), and doing
//! what it picks. The palette itself is `crate::palette`.

use std::path::{Path, PathBuf};

use gpui::{App, ClipboardItem, Context, SharedString, Window};

use super::island::Open;
use super::*;
use crate::github::pilot;
use crate::github::pr::{self, ItemRef};
use crate::github::queue::{Group, Lane};
use crate::island::AlertKind;
use crate::l10n::Text;
use crate::model::Status;
use crate::palette::item::{Item, Kind, Lead, Preview, Setting, Target};
use crate::palette::{self, Failure, Palette, PaletteEvent, Seed};
use crate::sidebar::View;
use crate::t;
use crate::ui::Tint;

fn head(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{t}…")
    } else {
        t
    }
}

/// `owner/name` of the GitHub repository at `dir`, from `arakun.github` or the origin remote.
pub(super) fn repo_slug(dir: &Path) -> Option<String> {
    if let Some(r) = crate::branches::github_repo(dir) {
        return Some(r);
    }
    let out = crate::platform::output_within(
        crate::git::git(dir).args(["remote", "get-url", "origin"]),
        None,
        crate::platform::GIT_LOCAL,
    )
    .ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let rest = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.split("github.com/").nth(1))?;
    let slug = rest.trim_end_matches(".git").trim_matches('/');
    (slug.split('/').count() == 2).then(|| slug.to_string())
}

/// The read of every project's repository: one at a time. It starts two `git`
/// for each project and can't be stopped, so asking faster than it ends
/// would pile them up until the computer has no memory left (#3226).
#[derive(Default)]
pub(super) struct SlugsRead {
    running: bool,
    again: bool,
}

impl SlugsRead {
    pub(super) fn running(&self) -> bool {
        self.running
    }

    /// Whether to start one now; asked for during one, another follows it.
    fn ask(&mut self) -> bool {
        self.again = self.running;
        !std::mem::replace(&mut self.running, true)
    }

    /// One ended. Whether another was asked for meanwhile.
    fn ended(&mut self) -> bool {
        self.running = false;
        std::mem::take(&mut self.again)
    }
}

/// What a merge that GitHub took says: only a merged pull request is called
/// merged, and a stack names the pull requests that went with it.
fn merge_text(merged: &pr::Merge, item: &ItemRef) -> String {
    let number = item.number.to_string();
    let below = merged.stack.as_ref().map_or(0, |s| s.below);
    match merged.outcome {
        pr::MergeOutcome::Merged if below > 0 => {
            t!("palette-cmd-merged-stack", number = number, count = below)
        }
        pr::MergeOutcome::Merged => t!("palette-cmd-merged", number = number),
        pr::MergeOutcome::Queued if below > 0 => {
            t!(
                "palette-cmd-merge-queued-stack",
                number = number,
                count = below
            )
        }
        pr::MergeOutcome::Queued => t!("palette-cmd-merge-queued", number = number),
        pr::MergeOutcome::QueuedWhenChecksPass => {
            t!("palette-cmd-merge-queued-later", number = number)
        }
        pr::MergeOutcome::Sent => t!("palette-cmd-merge-sent", number = number),
    }
    .to_string()
}

/// How a rule's merge went: the notice, and whether the rule goes on. Only a
/// merged pull request lets the next steps run: a deploy after a merge that
/// is still in the queue would ship without it.
fn rule_merge(
    sent: Result<pr::Merge, crate::github::Error>,
    item: &ItemRef,
) -> (AlertKind, String, Result<(), String>) {
    match sent {
        Ok(merged) if merged.outcome == pr::MergeOutcome::Merged => {
            (AlertKind::Success, merge_text(&merged, item), Ok(()))
        }
        Ok(merged) => (
            AlertKind::Info,
            merge_text(&merged, item),
            Err(t!(
                "palette-cmd-rule-not-merged",
                number = item.number.to_string()
            )
            .to_string()),
        ),
        Err(p) if pr::refused_read_only(&p) => (
            AlertKind::Warning,
            t!("palette-cmd-rule-read-only").to_string(),
            Err(t!("palette-cmd-rule-read-only-why").to_string()),
        ),
        Err(p) => {
            let text = t!(
                "palette-cmd-rule-merge-failed",
                number = item.number.to_string(),
                reason = p.text()
            )
            .to_string();
            (AlertKind::Failure, text.clone(), Err(text))
        }
    }
}

fn local_hour() -> usize {
    crate::schedule::local(crate::memory::now()).map_or(12, |t| t.hour.clamp(0, 23) as usize)
}

fn checks_tint(s: pr::CheckState) -> Tint {
    match s {
        pr::CheckState::Passed => Tint::Green,
        pr::CheckState::Failed => Tint::Red,
        pr::CheckState::Running => Tint::Amber,
        pr::CheckState::Skipped => Tint::Neutral,
    }
}

/// Checks as at most `n` bars, each the worst of the checks it stands for.
fn check_buckets(tints: &[Tint], n: usize) -> Vec<Tint> {
    if tints.len() <= n {
        return tints.to_vec();
    }
    let rank = |t: &Tint| match t {
        Tint::Red => 3,
        Tint::Amber => 2,
        Tint::Green => 1,
        _ => 0,
    };
    (0..n)
        .map(|i| {
            let (a, b) = (
                i * tints.len() / n,
                ((i + 1) * tints.len() / n).max(i * tints.len() / n + 1),
            );
            *tints[a..b]
                .iter()
                .max_by_key(|t| rank(t))
                .unwrap_or(&Tint::Neutral)
        })
        .collect()
}

impl Shell {
    pub(super) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Replacing a dialog that is still saving would lose its result.
        if self.modal_busy(cx) {
            return;
        }
        self.menu = None;
        self.env_menu_open = false;
        self.refresh_repo_pulls(cx);
        // A project may have come or changed its remote since the last read.
        self.read_repo_slugs(cx);
        let seed = self.palette_seed(cx);
        let palette = cx.new(|cx| Palette::new(seed, window, cx));
        // The palette reads its pins, to-dos and frecency as it opens.
        self.report_unreadable(cx);
        let sub = cx.subscribe_in(&palette, window, Self::on_palette_event);
        // What GitHub brings in while it is open shows up in it.
        let weak = palette.downgrade();
        self.palette_watch = Some(cx.observe(&self.github, move |this, _, cx| {
            if let Some(p) = weak.upgrade() {
                let items = this.palette_items(cx);
                p.update(cx, |p, cx| p.set_items(items, cx));
            }
        }));
        // However it closes, what it only showed goes back.
        cx.observe_release(&palette, |this, _, cx| {
            if this.palette_tried.any() {
                this.put_back(cx);
            }
        })
        .detach();
        self.modal = Some((Modal::Palette(palette), sub));
        self.palette_threads.clear();
        self.watch_threads(cx);
        cx.notify();
    }

    /// Every open pull request of the projects, not only the user's queue:
    /// `#86` must find a teammate's.
    fn refresh_repo_pulls(&self, cx: &mut Context<Self>) {
        let repos = self.project_repos().into_iter().map(|(_, r)| r).collect();
        self.github
            .update(cx, |g, cx| g.refresh_repo_pulls(repos, cx));
    }

    /// Reads each project's repository in the background into `repo_slugs`,
    /// then shows its pull requests in the open palette.
    pub(super) fn read_repo_slugs(&mut self, cx: &mut Context<Self>) {
        if !self.repo_slugs_read.ask() {
            return;
        }
        let mut dirs: Vec<PathBuf> = self.projects.iter().map(|p| p.path.clone()).collect();
        if self.has_projects() {
            dirs.push(self.env().path.clone());
        }
        dirs.sort();
        dirs.dedup();
        cx.spawn(async move |this, cx| {
            let asked = dirs.clone();
            let mut read = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    dirs.into_iter()
                        .map(|d| {
                            let slug = repo_slug(&d);
                            (d, slug)
                        })
                        .collect::<std::collections::HashMap<_, _>>()
                }))
                .await;
            // One that failed is not asked for again on every frame.
            for dir in asked {
                read.entry(dir).or_insert(None);
            }
            let _ = this.update(cx, |this, cx| {
                if this.repo_slugs_read.ended() {
                    this.read_repo_slugs(cx);
                }
                // The start screen asks again for a project that came meanwhile.
                cx.notify();
                if this.repo_slugs == read {
                    return;
                }
                this.repo_slugs = read;
                this.refresh_repo_pulls(cx);
                if let Some((Modal::Palette(p), _)) = &this.modal {
                    let p = p.clone();
                    let repo = this.visible_repo();
                    let repos = this.project_repos();
                    let items = this.palette_items(cx);
                    p.update(cx, |p, cx| p.set_repos(repo, repos, items, cx));
                }
            });
        })
        .detach();
    }

    /// (project name, `owner/name`) of every project that lives on GitHub.
    /// Only reads `repo_slugs`: this runs on every GitHub update.
    pub(super) fn project_repos(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .projects
            .iter()
            .filter_map(|p| {
                let slug = self.repo_slugs.get(&p.path).cloned().flatten()?;
                Some((p.name.to_string(), slug))
            })
            .collect();
        out.sort();
        out.dedup_by(|a, b| a.1 == b.1);
        out
    }

    /// `owner/name` of the visible environment, or else of its project.
    fn visible_repo(&self) -> Option<String> {
        if !self.has_projects() {
            return None;
        }
        let slug = |p: &Path| self.repo_slugs.get(p).cloned().flatten();
        slug(&self.env().path).or_else(|| slug(&self.project().path))
    }

    /// Closes the palette before what was picked in it runs. An approval
    /// waiting behind it opens after that, so the pick can't close it.
    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.put_back(cx);
        self.palette_threads.clear();
        self.modal = None;
        self.focus_after_modal(window, cx);
    }

    fn on_palette_event(
        &mut self,
        palette: &Entity<Palette>,
        ev: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_event(palette, ev, window, cx);
        if self.modal.is_none() {
            self.show_next_approval(window, cx);
        }
    }

    fn palette_event(
        &mut self,
        palette: &Entity<Palette>,
        ev: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            PaletteEvent::FindPull { number, repos } => {
                for repo in repos {
                    let r = ItemRef {
                        repo: repo.clone(),
                        number: *number,
                        kind: pr::ItemKind::Pull,
                    };
                    self.github.update(cx, |g, cx| g.fetch_item(r, cx));
                }
            }
            PaletteEvent::Run { target, keep } => {
                if !*keep {
                    self.close_palette(window, cx);
                }
                if let Some(name) = self.run_palette_target(target.clone(), window, cx) {
                    crate::telemetry::count(crate::telemetry::Counter::PaletteCommand(name));
                }
                if *keep {
                    let mut now = self.palette_now(cx);
                    now.asks = palette::now::keep_order(&palette.read(cx).now().asks, now.asks);
                    let items = self.palette_items(cx);
                    palette.update(cx, |p, cx| p.set_now(now, items, cx));
                }
            }
            PaletteEvent::Answer { .. }
            | PaletteEvent::Try(_)
            | PaletteEvent::PutBack
            | PaletteEvent::Keep => self.palette_kept_event(palette, ev, cx),
            PaletteEvent::Bulk { op, targets } => {
                let targets = targets.clone();
                let op = *op;
                self.close_palette(window, cx);
                match op {
                    palette::Bulk::Summarize => {
                        let titles: Vec<String> = targets
                            .iter()
                            .filter_map(|t| match t {
                                Target::Session(pi, ei, id) => self
                                    .projects
                                    .get(*pi)
                                    .and_then(|p| p.environments.get(*ei))
                                    .and_then(|e| e.sessions.iter().find(|s| s.id == *id))
                                    .map(|s| format!("- {} ({})", s.title, s.id)),
                                _ => None,
                            })
                            .collect();
                        if self.has_projects() {
                            let prompt = format!(
                                // l10n: a prompt for the agent
                                "Summarize what these Arakun sessions did and what is left, one short paragraph each. Read them with `arakun sessions show <id>`.\n{}",
                                titles.join("\n")
                            );
                            self.ask_agent(t!("palette-cmd-summary-title"), prompt, window, cx);
                        }
                    }
                    _ => {
                        // Open all leaves marked to-dos as they are; Enter on
                        // one in the palette ticks it off.
                        for t in targets
                            .into_iter()
                            .filter(|t| !matches!(t, Target::Todo(_)))
                        {
                            self.run_palette_target(t, window, cx);
                        }
                    }
                }
            }
            PaletteEvent::KeepChatting { question, answer } => {
                self.close_palette(window, cx);
                if self.has_projects() {
                    let prompt = format!(
                        // l10n: a prompt for the agent
                        "{question}\n\nA quick answer said:\n> {}\n\nGo deeper: check it against the code and the logs.",
                        answer.replace('\n', "\n> ")
                    );
                    self.ask_agent(head(question, 60).into(), prompt, window, cx);
                }
            }
            PaletteEvent::AddRule(draft) => {
                let dir = self.has_projects().then(|| self.env().path.clone());
                // A CI rule watches the project it was made in, the same one
                // its commands run in.
                let mut draft = draft.clone();
                if let palette::rules::Trigger::CiFailed { project, .. } = &mut draft.trigger {
                    *project = self.has_projects().then(|| self.project().path.clone());
                }
                let draft = &draft;
                let now = crate::memory::now();
                // The same rule twice would act twice: keep the one already waiting.
                let twin = self
                    .rules
                    .waiting()
                    .any(|r| r.trigger == draft.trigger && r.steps == draft.steps);
                let id = if twin {
                    0
                } else {
                    self.rules.add(draft.clone(), dir, now)
                };
                // Unsaved, it still waits here, but it can't run until it is saved.
                let _ = self.save_rules(cx);
                self.close_palette(window, cx);
                self.notify_from(
                    AlertKind::Info,
                    &if matches!(draft.trigger, palette::rules::Trigger::At { .. }) {
                        t!("palette-cmd-reminder-set")
                    } else {
                        t!("palette-cmd-automation-on")
                    },
                    &match draft.trigger {
                        palette::rules::Trigger::At { at } => t!(
                            "palette-cmd-rule-at",
                            title = draft.title.clone(),
                            time = palette::rules::clock(at)
                        ),
                        _ => t!(
                            "palette-cmd-rule-expires",
                            title = draft.title.clone(),
                            hours = draft.hours
                        ),
                    },
                    None,
                    None,
                    "arakun",
                    cx,
                );
                let _ = id;
                self.check_rules(window, cx);
                self.refresh_automations(cx);
            }
            // The result shows in the palette, which is still open on its confirm.
            PaletteEvent::Merge { item, head } => {
                let act = confirmed_merge(item, head);
                let _ = self.run_action(act, Caller::Person, None, window, cx);
            }
            PaletteEvent::CloudTask(req) => {
                let req = req.clone();
                let weak = palette.downgrade();
                cx.spawn_in(window, async move |this, cx| {
                    // Read again: the admin token is only taken when a task goes.
                    let result = cx
                        .background_spawn(crate::guard::task(async move {
                            let cfg = pilot::load_config()
                                .ok_or_else(|| t!("palette-cmd-pilot-not-connected").to_string())?;
                            pilot::send_task(&cfg, &req)
                        }))
                        .await;
                    let shown = weak
                        .update_in(cx, |p, window, cx| p.cloud_sent(result.clone(), window, cx));
                    // The palette closed meanwhile: the island says it instead.
                    if shown.is_err() {
                        let _ = this.update(cx, |this, cx| {
                            let (kind, text) = match &result {
                                Ok(id) => (AlertKind::Info, palette::cloud::sent_note(id)),
                                Err(e) => (
                                    AlertKind::Warning,
                                    t!("palette-cmd-cloud-not-sent", reason = e.clone())
                                        .to_string(),
                                ),
                            };
                            this.notify_from(
                                kind,
                                &t!("palette-cmd-cloud-agent"),
                                &text,
                                None,
                                None,
                                "github",
                                cx,
                            );
                        });
                    }
                })
                .detach();
            }
            PaletteEvent::PinsChanged => {
                self.pins = palette::pins::Pins::load();
                cx.notify();
            }
            PaletteEvent::Dismissed => {
                self.close_palette(window, cx);
            }
        }
    }

    /// Squash-merges `item` at `head`, the head the person confirmed, not
    /// the one GitHub shows now: a push since they said yes is not merged
    /// unseen. The result shows in `palette` when it came from there, and in
    /// the island otherwise.
    pub(super) fn merge_pull(
        &mut self,
        item: ItemRef,
        head: String,
        palette: Option<gpui::WeakEntity<Palette>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let it = item.clone();
            let result = if head.is_empty() {
                Err(crate::github::Error::Other(
                    t!("palette-cmd-merge-not-loaded").to_string(),
                ))
            } else {
                cx.background_spawn(crate::guard::task(async move {
                    pr::merge(&it, pr::MergeMethod::Squash, &head, None)
                }))
                .await
            };
            let (text, ok) = match result {
                Ok(merged) => (merge_text(&merged, &item), true),
                Err(p) if pr::refused_read_only(&p) => {
                    (t!("palette-cmd-merge-read-only").to_string(), false)
                }
                Err(p) => (
                    t!("palette-cmd-merge-failed", reason = p.text()).to_string(),
                    false,
                ),
            };
            match &palette {
                Some(weak) => {
                    let _ = weak.update(cx, |p, cx| p.show_note(text.clone(), ok, cx));
                }
                None => {
                    let _ = this.update(cx, |this, cx| {
                        let kind = if ok {
                            AlertKind::Info
                        } else {
                            AlertKind::Warning
                        };
                        this.notify_from(kind, "GitHub", &text, None, None, "github", cx);
                    });
                }
            }
            let _ = this.update(cx, |this, cx| {
                if ok {
                    this.github
                        .update(cx, |g, cx| g.fetch_item(item.clone(), cx));
                }
            });
        })
        .detach();
    }

    /// Opens pin `n` (0-based) from anywhere: the sidebar, Ctrl+Alt+1..9.
    pub(super) fn open_pinned(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pin) = self.pins.items.get(n).cloned() else {
            return;
        };
        if let Some(target) = pin.target() {
            self.run_palette_target(target, window, cx);
            return;
        }
        let key = pin.key();
        if let Some(item) = self.palette_items(cx).into_iter().find(|i| i.key == key) {
            self.run_palette_target(item.target, window, cx);
        }
    }

    /// The action pin `n` runs, so a command is gated on that action and not
    /// on opening a pin. None when the pin is gone or runs no action.
    pub(super) fn pinned_act(&mut self, n: usize, cx: &mut Context<Self>) -> Option<Act> {
        let pin = self.pins.items.get(n).cloned()?;
        let target = match pin.target() {
            Some(target) => target,
            None => {
                let key = pin.key();
                self.palette_items(cx)
                    .into_iter()
                    .find(|i| i.key == key)?
                    .target
            }
        };
        let projects = &self.projects;
        act_for(
            target,
            |pi| projects.get(pi).map(|p| p.path.clone()),
            |pi, ei| {
                projects
                    .get(pi)
                    .and_then(|p| p.environments.get(ei))
                    .map(|e| e.path.clone())
            },
        )
    }

    /// A change to the pins from outside the palette: saved, and drawn.
    pub(super) fn edit_pins(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut palette::pins::Pins),
    ) {
        f(&mut self.pins);
        self.pins.save();
        cx.notify();
    }

    pub(super) fn palette_seed(&self, cx: &App) -> Seed {
        let items = self.palette_items(cx);
        let has = self.has_projects();
        let root = has.then(|| self.env().path.clone());
        let repo = self.visible_repo();
        let repos = self.project_repos();
        let branches: Vec<String> = if has {
            self.views
                .branches
                .read(cx)
                .branch_list()
                .into_iter()
                .map(|(n, _)| n)
                .chain(
                    self.projects
                        .iter()
                        .flat_map(|p| p.environments.iter().map(|e| e.branch.to_string())),
                )
                .collect()
        } else {
            Vec::new()
        };
        let sessions = self
            .projects
            .iter()
            .flat_map(|p| p.environments.iter())
            .flat_map(|e| e.sessions.iter())
            .map(|s| (s.id.to_string(), s.title.to_string()))
            .collect();
        Seed {
            items,
            now: self.palette_now(cx),
            look: self.palette_look(cx),
            project: if has {
                self.projects[self.active_project].name.to_string()
            } else {
                String::new()
            },
            branch: if has {
                self.env().branch.to_string()
            } else {
                String::new()
            },
            root,
            repo,
            repos,
            branches,
            sessions,
            read_only: crate::github::read_only(),
            heads: self
                .github
                .read(cx)
                .all_details()
                .filter_map(|(r, d)| match d {
                    crate::github::queue::Details::Pull(p) if !p.head_ref_oid.is_empty() => {
                        Some((r, p.head_ref_oid.clone()))
                    }
                    _ => None,
                })
                .collect(),
            agent: if has {
                self.env().agent.label().to_string()
            } else {
                t!("palette-cmd-an-agent").to_string()
            },
            failures: self.palette_failures(cx),
            clipboard: cx
                .read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|c| c.text()),
            hour: local_hour(),
            pilot: self
                .pilot
                .read(cx)
                .config()
                .map(|c| palette::cloud::PilotSeed {
                    pull: self.views.github.read(cx).own_open_pull(cx),
                    admin: c.admin_token.is_some(),
                }),
        }
    }

    fn palette_failures(&self, cx: &App) -> Vec<Failure> {
        if !self.has_projects() {
            return Vec::new();
        }
        let root = self.projects[self.active_project].path.clone();
        let ci = self.ci.read(cx);
        let Some(repo) = ci.repo(&root) else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for run in &repo.runs {
            if !seen.insert(run.head_branch.clone()) || run.state() != crate::ci::State::Failed {
                continue;
            }
            let log = match repo.detail(run.id) {
                Some(crate::ci::Load::Ready(d)) => d
                    .failure
                    .as_ref()
                    .map(|f| {
                        f.lines
                            .iter()
                            .rev()
                            .take(30)
                            .rev()
                            .map(|l| l.text.clone())
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            out.push(Failure {
                branch: run.head_branch.clone(),
                what: t!(
                    "palette-cmd-failure-what",
                    workflow = run.workflow_name.clone(),
                    number = run.number.to_string(),
                    ago = crate::ci::parse_time(&run.updated_at)
                        .map(|t| crate::memory::ago(t, crate::memory::now()).to_string())
                        .unwrap_or_default()
                )
                .to_string(),
                log,
                root: root.clone(),
                id: run.id,
            });
        }
        out
    }

    /// Everything the palette lists, before any typing.
    pub(super) fn palette_items(&self, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        self.palette_sessions(cx, &mut items);
        self.palette_github(cx, &mut items);
        self.palette_runs(cx, &mut items);
        self.palette_places(cx, &mut items);
        self.palette_views(&mut items, cx);
        self.palette_commands(&mut items, cx);
        self.palette_settings(&mut items);
        self.palette_look_items(&mut items);
        // CoderSpace tasks waiting on the person, as the old switcher listed them.
        #[cfg(feature = "coderlabs")]
        if self.has_projects() {
            let cs = self.coderspace.read(cx);
            for t in cs.pending() {
                items.push(
                    Item::new(
                        format!("task:{}", t.id),
                        Kind::Command,
                        format!("{} {}", t.key, t.title).trim().to_string(),
                        Target::Task(t.id.clone()),
                    )
                    .sub(format!(
                        "Task · {} · {}",
                        cs.project_name(&t.project).unwrap_or("CoderSpace"),
                        t.status.label()
                    ))
                    .icon("checkmark-circle02", Tint::Blue)
                    .section("Tasks"),
                );
            }
        }
        items
    }

    fn palette_sessions(&self, cx: &App, items: &mut Vec<Item>) {
        let now = crate::memory::now();
        let many = self.projects.len() > 1;
        for (pi, p) in self.projects.iter().enumerate() {
            for (ei, e) in p.environments.iter().enumerate() {
                let visible = pi == self.active_project && ei == p.active_env;
                for s in &e.sessions {
                    let thread = s.live.as_ref().map(|l| l.thread.read(cx));
                    let doing = thread
                        .and_then(|t| t.status_detail())
                        .map(|d| d.to_string());
                    let cost = thread.and_then(|t| t.usage().cost.clone()).map(|(c, cur)| {
                        if cur == "USD" {
                            format!("${c:.2}")
                        } else {
                            format!("{c:.2} {cur}")
                        }
                    });
                    let (lead, section, boost) = match s.status {
                        Status::Working => (Lead::Working, "Running", 40),
                        // l10n: a section id
                        Status::NeedsInput => (Lead::Dot(Tint::Amber, true), "Needs you", 80),
                        // l10n: a section id
                        Status::Error => (Lead::Dot(Tint::Red, false), "Needs you", 60),
                        Status::Idle => (Lead::Idle, "Sessions", 0),
                    };
                    let place = if e.is_checkout || e.name == p.name {
                        p.name.to_string()
                    } else {
                        format!("{} · {}", p.name, e.name)
                    };
                    let sub = match (s.status, &doing) {
                        (Status::Working, Some(d)) => d.clone(),
                        (Status::NeedsInput, _) => {
                            t!("palette-cmd-session-needs-decision").to_string()
                        }
                        _ if many || !visible => place.clone(),
                        _ => p.name.to_string(),
                    };
                    let old = now.saturating_sub(s.updated) > 3 * 86_400;
                    let mut item = Item::new(
                        format!("session:{}", s.id),
                        Kind::Session,
                        s.title.clone(),
                        Target::Session(pi, ei, s.id.clone()),
                    )
                    .sub(sub)
                    .meta(crate::model::age(s.updated).to_string())
                    .lead(lead)
                    .section(section)
                    .extra(format!(
                        "{} {} {} {}",
                        p.name,
                        e.name,
                        e.branch,
                        s.agent.label()
                    ))
                    .boost(boost + if visible { 15 } else { 0 })
                    .preview(Preview::Session {
                        place: [p.name.as_ref(), e.branch.as_ref(), s.agent.label()]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · "),
                        agent: s.agent.label().to_string(),
                        status: s.status,
                        age: crate::model::age(s.updated).to_string(),
                        doing: doing.clone(),
                        added: s.added,
                        removed: s.removed,
                        files: None,
                        cost,
                        quote: None,
                    });
                    item.dim = s.status == Status::Idle && old;
                    items.push(item);
                }
            }
        }
    }

    fn palette_github(&self, cx: &App, items: &mut Vec<Item>) {
        let gh = self.github.read(cx);
        let me = gh.me().unwrap_or("").to_string();
        let projects: std::collections::HashMap<String, String> = self
            .project_repos()
            .into_iter()
            .map(|(name, repo)| (repo.to_ascii_lowercase(), name))
            .collect();
        let project_of = |repo: &str| projects.get(&repo.to_ascii_lowercase()).map(String::as_str);
        let mut listed: std::collections::HashSet<String> = Default::default();
        let mut people: std::collections::BTreeMap<String, (usize, usize, usize)> =
            Default::default();
        for (entry, placed) in &gh.queue().rows {
            let Some(r) = entry.item.clone() else {
                continue;
            };
            if placed.group == Group::Done {
                continue;
            }
            let author = if placed.author.is_empty() {
                entry.author.clone()
            } else {
                placed.author.clone()
            };
            let on_you = placed.lane == Lane::OnYou;
            let pull = match gh.details(&r) {
                Some(crate::github::queue::Details::Pull(p)) => Some(p.as_ref().clone()),
                _ => None,
            };
            if !author.is_empty() && !author.eq_ignore_ascii_case(&me) {
                let e = people.entry(author.clone()).or_default();
                e.2 += 1;
                if on_you {
                    e.0 += 1;
                }
            }
            if let Some(p) = &pull
                && p.author.login.eq_ignore_ascii_case(&me)
                && let pr::WaitingOn::Reviewers(who) = pr::waiting_on(p, &me)
            {
                for w in who {
                    people.entry(w).or_default().1 += 1;
                }
            }
            let (pill, tint) = match (placed.group, placed.checks) {
                (Group::NeedsReview, _) => (Some(t!("palette-cmd-pull-pill-review")), Tint::Amber),
                (_, Some(pr::CheckState::Failed)) => {
                    (Some(t!("palette-cmd-pull-pill-checks-failed")), Tint::Red)
                }
                (Group::Ready, _) => (Some(t!("palette-cmd-pull-pill-ready")), Tint::Green),
                _ => (None, Tint::Neutral),
            };
            let preview = match &pull {
                Some(p) => {
                    let sum = pr::checks_summary(p);
                    let waiting = pr::waiting_on(p, &me);
                    let waiting_text = match &waiting {
                        pr::WaitingOn::You(_) => {
                            Some((t!("palette-cmd-pull-waiting-on-you").to_string(), true))
                        }
                        pr::WaitingOn::Nobody => None,
                        w => Some((crate::github::queue::waiting_text(w), false)),
                    };
                    Preview::Pull {
                        repo: r.repo.clone(),
                        number: r.number,
                        author: author.clone(),
                        avatar: gh.avatar(&author).map(Path::to_path_buf),
                        waiting: waiting_text,
                        checks: (sum.total() > 0).then(|| {
                            (
                                sum.passed,
                                sum.total(),
                                check_buckets(
                                    &sum.checks
                                        .iter()
                                        .map(|c| checks_tint(c.state))
                                        .collect::<Vec<_>>(),
                                    6,
                                ),
                            )
                        }),
                        merge: Some(match p.mergeable.as_str() {
                            "CONFLICTING" => (
                                t!(
                                    "palette-cmd-pull-conflicts",
                                    branch = p.base_ref_name.clone()
                                )
                                .to_string(),
                                Tint::Red,
                            ),
                            "MERGEABLE" if p.review_decision == "REVIEW_REQUIRED" => (
                                t!("palette-cmd-pull-needs-approval").to_string(),
                                Tint::Amber,
                            ),
                            "MERGEABLE" => {
                                (t!("palette-cmd-pull-can-merge").to_string(), Tint::Green)
                            }
                            _ => (t!("palette-cmd-pull-checking").to_string(), Tint::Neutral),
                        }),
                        changes: Some((p.additions, p.deletions, p.changed_files)),
                        opened: crate::ci::parse_time(&p.created_at)
                            .map(|t| crate::memory::ago(t, crate::memory::now()))
                            .unwrap_or_default(),
                        diff: p.files.iter().take(6).map(|f| f.path.clone()).collect(),
                    }
                }
                None => Preview::Pull {
                    repo: r.repo.clone(),
                    number: r.number,
                    author: author.clone(),
                    avatar: gh.avatar(&author).map(Path::to_path_buf),
                    waiting: on_you
                        .then(|| (t!("palette-cmd-pull-waiting-on-you").to_string(), true)),
                    checks: None,
                    merge: None,
                    changes: placed.changes.map(|(a, d)| (a, d, 0)),
                    opened: String::new(),
                    diff: Vec::new(),
                },
            };
            listed.insert(crate::github::queue::key_of(&r));
            let mut item = Item::new(
                format!("pull:{}", crate::github::queue::key_of(&r)),
                Kind::Pull,
                entry.title.clone(),
                Target::Pull(r.clone()),
            )
            .repo_tags(&r.repo, project_of(&r.repo))
            .meta(format!("#{}", r.number))
            .lead(if author.is_empty() {
                Lead::Icon("git-pull-request", Tint::Green)
            } else {
                Lead::Avatar(author.clone(), gh.avatar(&author).map(Path::to_path_buf))
            })
            // l10n: section ids
            .section(if on_you { "Needs you" } else { "Pull requests" })
            .extra(format!(
                "{} #{} {} {}",
                r.repo, r.number, author, placed.sub
            ))
            .boost(if on_you { 70 } else { 10 })
            .preview(preview);
            if let Some(p) = pill {
                item = item.pill(p, tint);
            }
            items.push(item);
        }
        // Everyone's open pull requests in the projects' repositories, and any
        // asked for by number, after the user's own queue.
        let mut others: Vec<(ItemRef, String, String, bool, String)> = gh
            .repo_pulls()
            .map(|(repo, p)| {
                let r = ItemRef {
                    repo: repo.to_string(),
                    number: p.number,
                    kind: pr::ItemKind::Pull,
                };
                (
                    r,
                    p.title.clone(),
                    p.author.login.clone(),
                    p.is_draft,
                    "open".to_string(),
                )
            })
            .collect();
        for (r, d) in gh.all_details() {
            if let crate::github::queue::Details::Pull(p) = d {
                let state = if p.merged() {
                    "merged"
                } else if p.open() {
                    "open"
                } else {
                    "closed"
                };
                others.push((
                    r,
                    p.title.clone(),
                    p.author.login.clone(),
                    p.is_draft,
                    state.into(),
                ));
            }
        }
        for (r, title, author, draft, state) in others {
            if !listed.insert(crate::github::queue::key_of(&r)) {
                continue;
            }
            let short = r.repo.rsplit('/').next().unwrap_or(&r.repo).to_string();
            let mut item = Item::new(
                format!("pull:{}", crate::github::queue::key_of(&r)),
                Kind::Pull,
                title,
                Target::Pull(r.clone()),
            )
            .repo_tags(&r.repo, project_of(&r.repo))
            .meta(format!("#{}", r.number))
            .sub(format!("{short} · {author}"))
            .lead(if author.is_empty() {
                Lead::Icon("git-pull-request", Tint::Green)
            } else {
                Lead::Avatar(author.clone(), gh.avatar(&author).map(Path::to_path_buf))
            })
            // l10n: a section id
            .section("Pull requests")
            .extra(format!("{} #{} {} {}", r.repo, r.number, author, short))
            .preview(Preview::Pull {
                repo: r.repo.clone(),
                number: r.number,
                author: author.clone(),
                avatar: gh.avatar(&author).map(Path::to_path_buf),
                waiting: None,
                checks: None,
                merge: None,
                changes: None,
                opened: String::new(),
                diff: Vec::new(),
            });
            item.dim = state != "open";
            if draft {
                item = item.pill(t!("palette-cmd-pull-pill-draft"), Tint::Neutral);
            } else if state == "merged" {
                item = item.pill(t!("palette-cmd-pull-pill-merged"), Tint::Violet);
            } else if state != "open" {
                item = item.pill(t!("palette-cmd-pull-pill-closed"), Tint::Neutral);
            }
            items.push(item);
        }
        for (login, (for_you, you_owe, theirs)) in people {
            let avatar = gh.avatar(&login).map(Path::to_path_buf);
            let mut item = Item::new(
                format!("person:{login}"),
                Kind::Person,
                login.clone(),
                Target::Nothing,
            )
            .lead(Lead::Avatar(login.clone(), avatar.clone()))
            .section("People")
            .meta(t!("palette-cmd-person-open", count = theirs))
            .preview(Preview::Person {
                login: login.clone(),
                avatar,
                for_you,
                you_owe,
                theirs,
            });
            if for_you > 0 {
                item = item.pill(
                    t!("palette-cmd-person-for-you", count = for_you),
                    Tint::Amber,
                );
            }
            items.push(item);
        }
    }

    fn palette_runs(&self, cx: &App, items: &mut Vec<Item>) {
        if !self.has_projects() {
            return;
        }
        let root = self.projects[self.active_project].path.clone();
        let ci = self.ci.read(cx);
        let Some(repo) = ci.repo(&root) else { return };
        let now = crate::memory::now();
        for run in repo.runs.iter().take(20) {
            let state = run.state();
            // `word` is for search, in English; `shown` is the preview's.
            let (tint, word) = match state {
                crate::ci::State::Failed => (Tint::Red, "failed"),
                crate::ci::State::Passed => (Tint::Green, "passed"),
                crate::ci::State::Running | crate::ci::State::Queued => (Tint::Amber, "running"),
                _ => (Tint::Neutral, state.label()),
            };
            let log: Vec<String> = match repo.detail(run.id) {
                Some(crate::ci::Load::Ready(d)) => d
                    .failure
                    .as_ref()
                    .map(|f| {
                        f.lines
                            .iter()
                            .rev()
                            .take(14)
                            .rev()
                            .map(|l| l.text.clone())
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let ago = crate::ci::parse_time(&run.updated_at)
                .map(|t| crate::memory::ago(t, now))
                .unwrap_or_default();
            let shown = match state {
                crate::ci::State::Failed => t!("palette-cmd-run-state-failed").to_string(),
                crate::ci::State::Passed => t!("palette-cmd-run-state-passed").to_string(),
                crate::ci::State::Running | crate::ci::State::Queued => {
                    t!("palette-cmd-run-state-running").to_string()
                }
                _ => state.label().to_string(),
            };
            let failed = state == crate::ci::State::Failed;
            let mut item = Item::new(
                format!("run:{}", run.id),
                Kind::Run,
                format!("{} · #{}", run.workflow_name, run.number),
                Target::Run {
                    root: root.clone(),
                    id: run.id,
                },
            )
            .sub(run.head_branch.clone())
            .meta(ago.clone())
            .icon(if failed { "alert-circle" } else { "activity01" }, tint)
            .section("Runs")
            .extra(format!(
                "{} {} {}",
                run.display_title, run.head_branch, word
            ))
            .boost(if failed { 5 } else { -20 })
            .preview(Preview::Run {
                title: run.display_title.clone(),
                place: t!(
                    "palette-cmd-run-place",
                    workflow = run.workflow_name.clone(),
                    number = run.number.to_string(),
                    branch = run.head_branch.clone()
                )
                .to_string(),
                state: shown,
                tint,
                ago,
                duration: run.duration().map(crate::ci::duration_label),
                commit: run.short_sha().to_string(),
                log,
            });
            if failed {
                item = item.pill(t!("palette-cmd-run-pill-failed"), Tint::Red);
            }
            items.push(item);
        }
    }

    fn palette_places(&self, cx: &App, items: &mut Vec<Item>) {
        let home = crate::platform::home();
        for (pi, p) in self.projects.iter().enumerate() {
            let path = p.path.display().to_string();
            let short = p
                .path
                .strip_prefix(&home)
                .map(|r| format!("~/{}", r.display()))
                .unwrap_or_else(|_| path.clone());
            let env = p.environments.get(p.active_env);
            items.push(
                Item::new(
                    format!("project:{}", p.path.display()),
                    Kind::Project,
                    p.name.clone(),
                    Target::Project(pi),
                )
                .sub(short.clone())
                .meta(env.map(|e| e.branch.to_string()).unwrap_or_default())
                .icon("folder01", Tint::Blue)
                .section("Projects")
                .boost(-10)
                .preview(Preview::Project {
                    path: short,
                    branch: env.map(|e| e.branch.to_string()).unwrap_or_default(),
                    envs: p.environments.len(),
                    sessions: p.environments.iter().map(|e| e.sessions.len()).sum(),
                }),
            );
            for (ei, e) in p.environments.iter().enumerate() {
                if e.is_checkout {
                    continue;
                }
                items.push(
                    Item::new(
                        format!("env:{}", e.path.display()),
                        Kind::Project,
                        format!("{} / {}", p.name, e.name),
                        Target::Env(pi, ei),
                    )
                    .sub(e.branch.to_string())
                    .icon("git-branch", Tint::Green)
                    .section("Projects")
                    .boost(-15)
                    .preview(Preview::Branch {
                        name: format!("{} / {}", p.name, e.name),
                        detail: match e.branch.as_ref() {
                            "" => t!("palette-cmd-env-detail", count = e.sessions.len()),
                            branch => t!(
                                "palette-cmd-env-detail-branch",
                                branch = branch.to_string(),
                                count = e.sessions.len()
                            ),
                        }
                        .to_string(),
                    }),
                );
            }
        }
        if !self.has_projects() {
            return;
        }
        let current = self.env().branch.to_string();
        let ahead: std::collections::HashMap<String, (u64, u64)> = self
            .views
            .branches
            .read(cx)
            .branch_ahead()
            .into_iter()
            .map(|(n, a, b)| (n, (a, b)))
            .collect();
        let ci = self.ci.read(cx);
        let ci_repo = ci.repo(&self.projects[self.active_project].path);
        for (name, pr) in self.views.branches.read(cx).branch_list() {
            let failed = ci_repo
                .and_then(|r| r.branch_state(&name))
                .is_some_and(|(s, _)| s == crate::ci::State::Failed);
            let is_current = name == current;
            let mut item = Item::new(
                format!("branch:{name}"),
                Kind::Branch,
                name.clone(),
                Target::Branch(name.clone()),
            )
            .icon(
                "git-branch",
                if is_current {
                    Tint::Green
                } else {
                    Tint::Violet
                },
            )
            .section("Branches")
            .boost(-25)
            .preview(Preview::Branch {
                name: name.clone(),
                detail: match &pr {
                    Some((n, t)) => t!(
                        "palette-cmd-branch-pull",
                        number = n.to_string(),
                        title = t.clone()
                    )
                    .to_string(),
                    None => t!("palette-cmd-branch-no-pull").to_string(),
                },
            });
            let mut facts: Vec<String> = Vec::new();
            if is_current {
                facts.push(t!("palette-cmd-branch-current").to_string());
            }
            match (&pr, ahead.get(&name)) {
                (Some((n, t)), _) => facts.push(format!("#{n} {}", head(t, 36))),
                (None, Some((a, _))) if *a > 0 => {
                    facts.push(t!("palette-cmd-branch-ahead", count = *a).to_string())
                }
                _ => {}
            }
            if failed {
                facts.push(t!("palette-cmd-branch-failed-run").to_string());
            }
            item.sub = facts.join(" · ").into();
            if is_current {
                item.boost = -20;
            }
            if let Some((n, t)) = &pr {
                item.extra = format!("#{n} {t}");
            }
            items.push(item);
        }
    }

    fn palette_views(&self, items: &mut Vec<Item>, cx: &App) {
        let has = self.has_projects();
        for &v in View::ALL {
            // Settings › Tabs decides for the palette too, so the two
            // never disagree on which tabs there are.
            if !self.rail_shows(&crate::sidebar::Piece::view(v), cx) {
                continue;
            }
            let target = match v {
                View::Inbox => continue,
                View::Runs => Target::Runs,
                View::Branches => Target::Branches,
                View::GitHub => Target::GitHub,
                #[cfg(feature = "coderlabs")]
                View::Tasks => Target::Tasks,
                #[cfg(feature = "canvas")]
                View::Canvas => Target::Canvas,
                v => Target::View(v),
            };
            // GitHub and Linear read a service, not a project, so they open without one.
            if !has
                && !matches!(
                    v,
                    View::Usage | View::Marketplace | View::Memory | View::GitHub | View::Linear
                )
            {
                continue;
            }
            let tint = match v {
                View::GitHub => Tint::Amber,
                View::Runs => Tint::Green,
                View::Branches => Tint::Violet,
                View::Memory => Tint::Amber,
                #[cfg(feature = "cloudflare")]
                View::Cloudflare => Tint::Amber,
                View::Phone => Tint::Teal,
                View::Servers => Tint::Teal,
                _ => Tint::Blue,
            };
            items.push(
                Item::new(
                    format!("view:{}", v.id().to_lowercase()),
                    Kind::View,
                    v.label(),
                    target,
                )
                .sub(v.blurb())
                .extra(v.id())
                .icon(v.icon(), tint)
                .section("Views")
                .boost(-5)
                .preview(Preview::View {
                    blurb: v.blurb().to_string(),
                    stats: Vec::new(),
                }),
            );
        }
    }

    fn palette_commands(&self, items: &mut Vec<Item>, cx: &App) {
        Self::command_rows(self.has_projects(), self.swarm_on(), items);
        // The settings pilot read last (every minute, off this thread's
        // drawing): the palette never waits on the disk.
        let p = self.pilot.read(cx);
        let pilot = p.config();
        // A settings file that can't be used is still one to fix or remove:
        // the form opens on it with Disconnect, as the tab's menu does.
        items.push(pilot_command(
            pilot.is_some() || p.config_problem().is_some(),
        ));
        items.extend(cloud_command(pilot));
    }

    /// The palette's command rows, keyed `command:<action>` as `pins.json`
    /// saves them. Their keys come from the keymap; `menu_keys` are the ones
    /// the macOS menu binds, which the keymap does not hold.
    fn command_rows(has_projects: bool, leads: bool, items: &mut Vec<Item>) {
        let mut add = |key: &str,
                       icon: &'static str,
                       label: Text,
                       menu_keys: &[&'static str],
                       blurb: Text,
                       target: Target| {
            let keys = crate::keymap::caps_for(key).unwrap_or_else(|| menu_keys.to_vec());
            items.push(
                Item::new(format!("command:{key}"), Kind::Command, label.get(), target)
                    .icon(icon, Tint::Amber)
                    .keys(&keys)
                    .section("Commands")
                    .boost(-5)
                    // Typing the English title finds it in every language.
                    .extra(label.english().to_string())
                    .preview(Preview::Command {
                        blurb: blurb.get().to_string(),
                        keys,
                        cli: None,
                    }),
            );
        };
        if has_projects {
            add(
                "new-session",
                "comment-add01",
                Text::Key("palette-cmd-new-session"),
                &[],
                Text::Key("palette-cmd-new-session-blurb"),
                Target::NewSession,
            );
            add(
                "new-env",
                "git-branch",
                Text::Key("palette-cmd-new-env"),
                &[],
                Text::Key("palette-cmd-new-env-blurb"),
                Target::NewEnvironment,
            );
            add(
                "new-env-options",
                "git-branch",
                Text::Key("palette-cmd-new-env-options"),
                &[],
                Text::Key("palette-cmd-new-env-options-blurb"),
                Target::NewEnvironmentWithOptions,
            );
            add(
                "new-terminal",
                "computer-terminal01",
                Text::Key("palette-cmd-new-terminal"),
                &[],
                Text::Key("palette-cmd-new-terminal-blurb"),
                Target::NewTerminal,
            );
            add(
                "new-browser",
                "globe",
                Text::Key("palette-cmd-new-browser"),
                &[],
                Text::Key("palette-cmd-new-browser-blurb"),
                Target::NewBrowserTab,
            );
            add(
                "toggle-dock",
                "layout-bottom",
                Text::Key("palette-cmd-toggle-dock"),
                &[],
                Text::Key("palette-cmd-toggle-dock-blurb"),
                Target::ToggleDock,
            );
            add(
                "toggle-sidebar",
                "sidebar-left",
                Text::Key("palette-cmd-toggle-sidebar"),
                &[],
                Text::Key("palette-cmd-toggle-sidebar-blurb"),
                Target::ToggleSidebar,
            );
            add(
                "toggle-panel",
                "layout-align-right",
                Text::Key("palette-cmd-toggle-panel"),
                &[],
                Text::Key("palette-cmd-toggle-panel-blurb"),
                Target::TogglePanel,
            );
            add(
                "toggle-subagents",
                "bot",
                Text::Key("palette-cmd-toggle-subagents"),
                &[],
                Text::Key("palette-cmd-toggle-subagents-blurb"),
                Target::ToggleSubagents,
            );
            add(
                "lead-swarm",
                "bot",
                // Each key in its own `Text::Key`: the test that every key in
                // `locales/en.arb` is used reads them there.
                if leads {
                    Text::Key("palette-cmd-stop-leading-swarm")
                } else {
                    Text::Key("palette-cmd-lead-swarm")
                },
                &[],
                Text::Key("palette-cmd-lead-swarm-blurb"),
                Target::LeadSwarm,
            );
            add(
                "close-tab",
                "cancel01",
                Text::Key("palette-cmd-close-tab"),
                &[],
                Text::Key("palette-cmd-close-tab-blurb"),
                Target::CloseTab,
            );
            add(
                "reopen-tab",
                "arrow-turn-backward",
                Text::Key("palette-cmd-reopen-tab"),
                &[],
                Text::Key("palette-cmd-reopen-tab-blurb"),
                Target::ReopenClosedTab,
            );
        }
        add(
            "new-chat",
            "message01",
            Text::Key("palette-cmd-new-chat"),
            &[],
            Text::Key("palette-cmd-new-chat-blurb"),
            Target::NewChat,
        );
        add(
            "add-project",
            "folder-add",
            Text::Key("palette-cmd-add-project"),
            &[],
            Text::Key("palette-cmd-add-project-blurb"),
            Target::AddProject,
        );
        add(
            "clean-up",
            "delete02",
            Text::Key("palette-cmd-clean-up"),
            &[],
            Text::Key("palette-cmd-clean-up-blurb"),
            Target::CleanUp,
        );
        add(
            "onboarding",
            "sparkles",
            Text::Key("palette-cmd-onboarding"),
            &[],
            Text::Key("palette-cmd-onboarding-blurb"),
            Target::Onboarding,
        );
        add(
            "more-agents",
            "bot",
            Text::Key("palette-cmd-more-agents"),
            &[],
            Text::Key("palette-cmd-more-agents-blurb"),
            Target::MoreAgents,
        );
        #[cfg(feature = "canvas")]
        add(
            "canvas-open",
            "artboard",
            Text::Key("palette-cmd-canvas-open"),
            &[],
            Text::Key("palette-cmd-canvas-open-blurb"),
            Target::CanvasOpen,
        );
        #[cfg(feature = "coderlabs")]
        add(
            "tasks",
            "checkmark-circle02",
            // l10n: the private coderlabs feature stays English (ADR 0003)
            Text::Plain("CoderSpace tasks"),
            &[],
            // l10n: the private coderlabs feature stays English (ADR 0003)
            Text::Plain("The tasks assigned to you."),
            Target::Tasks,
        );
        add(
            "customize",
            "paint-board",
            Text::Key("palette-cmd-customize"),
            &[],
            Text::Key("palette-cmd-customize-blurb"),
            Target::Customize,
        );
        add(
            "customize-sidebar",
            "sidebar-left",
            Text::Key("palette-cmd-customize-sidebar"),
            &[],
            Text::Key("palette-cmd-customize-sidebar-blurb"),
            Target::CustomizeSidebar,
        );
        if crate::island::enabled() {
            add(
                "show-island",
                "view",
                Text::Key("palette-cmd-show-island"),
                &[],
                Text::Key("palette-cmd-show-island-blurb"),
                Target::ShowIsland,
            );
        }
        add(
            "zoom-in",
            "add-square",
            Text::Key("palette-cmd-zoom-in"),
            &[],
            Text::Key("palette-cmd-zoom-in-blurb"),
            Target::ZoomIn,
        );
        add(
            "zoom-out",
            "minus-sign",
            Text::Key("palette-cmd-zoom-out"),
            &[],
            Text::Key("palette-cmd-zoom-out-blurb"),
            Target::ZoomOut,
        );
        add(
            "zoom-reset",
            "square",
            Text::Key("palette-cmd-zoom-reset"),
            &[],
            Text::Key("palette-cmd-zoom-reset-blurb"),
            Target::ZoomReset,
        );
        add(
            "minimize-window",
            "app-window",
            Text::Key("palette-cmd-minimize-window"),
            if cfg!(target_os = "macos") {
                &["Ctrl", "M"]
            } else {
                &[]
            },
            Text::Key("palette-cmd-minimize-window-blurb"),
            Target::MinimizeWindow,
        );
        add(
            "maximize-window",
            "app-window",
            if cfg!(target_os = "macos") {
                Text::Key("palette-cmd-zoom-window")
            } else {
                Text::Key("palette-cmd-maximize-window")
            },
            &[],
            Text::Key("palette-cmd-maximize-window-blurb"),
            Target::MaximizeWindow,
        );
        add(
            "full-screen",
            "arrow-expand01",
            Text::Key("palette-cmd-full-screen"),
            &[],
            Text::Key("palette-cmd-full-screen-blurb"),
            Target::ToggleFullScreen,
        );
        add(
            "settings",
            "settings01",
            Text::Key("palette-cmd-settings"),
            &[],
            Text::Key("palette-cmd-settings-blurb"),
            Target::Settings,
        );
        add(
            "send-feedback",
            "message01",
            Text::Key("palette-cmd-send-feedback"),
            &[],
            Text::Key("palette-cmd-send-feedback-blurb"),
            Target::SendFeedback,
        );
        add(
            "signin-claude",
            "square-lock02",
            Text::Key("palette-cmd-signin-claude"),
            &[],
            Text::Key("palette-cmd-signin-claude-blurb"),
            Target::SignIn(AgentKind::Claude),
        );
        add(
            "signin-droid",
            "square-lock02",
            Text::Key("palette-cmd-signin-droid"),
            &[],
            Text::Key("palette-cmd-signin-droid-blurb"),
            Target::SignIn(AgentKind::Droid),
        );
        add(
            "signin-opencode",
            "square-lock02",
            Text::Key("palette-cmd-signin-opencode"),
            &[],
            Text::Key("palette-cmd-signin-opencode-blurb"),
            Target::SignIn(AgentKind::OpenCode),
        );
        add(
            "signin-codex",
            "square-lock02",
            Text::Key("palette-cmd-signin-codex"),
            &[],
            Text::Key("palette-cmd-signin-codex-blurb"),
            Target::SignIn(AgentKind::Codex),
        );
        add(
            "signin-devin",
            "square-lock02",
            Text::Key("palette-cmd-signin-devin"),
            &[],
            Text::Key("palette-cmd-signin-devin-blurb"),
            Target::SignIn(AgentKind::Devin),
        );
        add(
            "signin-cursor",
            "square-lock02",
            Text::Key("palette-cmd-signin-grok-build"),
            &[],
            Text::Key("palette-cmd-signin-grok-build-blurb"),
            Target::SignIn(AgentKind::GrokBuild),
        );
        add(
            "signin-antigravity",
            "square-lock02",
            Text::Key("palette-cmd-signin-antigravity"),
            &[],
            Text::Key("palette-cmd-signin-antigravity-blurb"),
            Target::SignIn(AgentKind::Antigravity),
        );
        add(
            "quit",
            "cancel-circle",
            Text::Key("palette-cmd-quit"),
            if cfg!(target_os = "macos") {
                &["Ctrl", "Q"]
            } else {
                &[]
            },
            Text::Key("palette-cmd-quit-blurb"),
            Target::Quit,
        );
    }

    /// Every row of Settings under its name and place there, from the same
    /// registry the dialog draws. Switches turn in place; the rest open
    /// Settings on their row.
    fn palette_settings(&self, items: &mut Vec<Item>) {
        use crate::settings_registry as reg;
        for e in reg::ALL.iter().filter(|e| e.available()) {
            let on = e.on();
            // One a variable decides opens on its row, which says which.
            let target = match on {
                Some(_) if e.forced().is_none() => Target::Setting(Setting::Row(e.id)),
                _ => Target::OpenSetting(e.id),
            };
            let path = e.path();
            let mut item = Item::new(format!("setting:{}", e.key), Kind::Setting, e.label, target)
                .icon(e.section.icon(), Tint::Neutral)
                .section("Settings")
                .boost(-30)
                .extra(e.palette_words())
                .preview(Preview::Setting {
                    path,
                    blurb: e.hint.to_string(),
                    on,
                });
            item.toggle = on;
            items.push(item);
        }
        // Glass is Customize's, not a row of Settings.
        let path = Text::Key("palette-cmd-glass-path");
        let title = Text::Key("palette-cmd-glass");
        let on = theme::glass_chosen();
        let mut item = Item::new(
            "setting:glass",
            Kind::Setting,
            title.get(),
            Target::Setting(Setting::Glass),
        )
        .icon("paint-board", Tint::Neutral)
        .section("Settings")
        .boost(-30)
        // Its place in both languages, and its English title: typed in English, it is found.
        .extra(format!(
            "{} {} {}",
            path.get(),
            path.english(),
            title.english()
        ))
        .preview(Preview::Setting {
            path: path.get().to_string(),
            blurb: t!("palette-cmd-glass-blurb").to_string(),
            on: Some(on),
        });
        item.toggle = Some(on);
        items.push(item);
    }

    /// Runs `target` and returns the id of the action it ran, if it was one.
    pub(super) fn run_palette_target(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        match target {
            // Exempt from the action list: `act_for` says why.
            Target::Copy(text) => cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(text),
            ),
            Target::Nothing => {}
            #[cfg(feature = "coderlabs")]
            Target::Tasks => self.open_tasks_tab(window, cx),
            #[cfg(feature = "coderlabs")]
            Target::Task(id) => {
                self.open_tasks_tab(window, cx);
                self.tasks_view.update(cx, |v, cx| v.select_task(&id, cx));
            }
            target => {
                let projects = &self.projects;
                let act = act_for(
                    target,
                    |pi| projects.get(pi).map(|p| p.path.clone()),
                    |pi, ei| {
                        projects
                            .get(pi)
                            .and_then(|p| p.environments.get(ei))
                            .map(|e| e.path.clone())
                    },
                );
                // A person sees the result in the window; the reply is for commands.
                let act = act?;
                let name = act.name();
                let _ = self.run_action(act, Caller::Person, None, window, cx);
                return Some(name);
            }
        }
        None
    }

    pub(super) fn palette_ask(
        &mut self,
        prompt: String,
        model: Option<String>,
        branch: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_projects() {
            self.open_picker(window, cx);
            return;
        }
        let env = branch
            .as_deref()
            .and_then(|b| {
                self.projects[self.active_project]
                    .environments
                    .iter()
                    .find(|e| e.branch.as_ref() == b)
            })
            .map(|e| (e.path.clone(), e.agent));
        let (path, mut agent) = env.unwrap_or_else(|| (self.env().path.clone(), self.env().agent));
        if prompt.trim().is_empty() {
            // A branch with nothing typed: open a fresh session there.
            if let Some(pi) = Some(self.active_project)
                && let Some(ei) = self.projects[pi].env_index(&path)
            {
                self.select_env(pi, ei, window, cx);
            }
            self.new_session(window, cx);
            return;
        }
        let mut extra = Vec::new();
        if let Some(m) = model {
            agent = AgentKind::Claude;
            extra.push((crate::agent::Setting::Model, m));
        }
        let title: SharedString = head(prompt.lines().next().unwrap_or(""), 60).into();
        self.start_session_with(&path, agent, title, prompt, true, extra, window, cx);
    }

    pub(super) fn flip_setting(&mut self, s: Setting, window: &mut Window, cx: &mut Context<Self>) {
        match s {
            Setting::Row(id) => {
                let on = !crate::settings_registry::entry(id).on().unwrap_or(false);
                if crate::settings_registry::set(id, on).is_none() {
                    return;
                }
                self.after_setting(id, window, cx);
            }
            Setting::Glass => {
                theme::set_glass(!theme::glass_chosen());
                window.set_background_appearance(theme::window_background());
                self.save(cx);
                cx.refresh_windows();
            }
        }
        cx.notify();
    }

    // ---- rules ---------------------------------------------------------------------------

    /// What the rules check against, from GitHub's last poll, CI and the sessions.
    fn rule_facts(&self, cx: &App) -> palette::rules::Facts {
        let gh = self.github.read(cx);
        let me = gh.me().unwrap_or("").to_string();
        let mut facts = palette::rules::Facts::default();
        for rule in self.rules.waiting() {
            if let palette::rules::Trigger::PrChecksPass { repo, number }
            | palette::rules::Trigger::PrMerged { repo, number } = &rule.trigger
            {
                let r = ItemRef {
                    repo: repo.clone(),
                    number: *number,
                    kind: pr::ItemKind::Pull,
                };
                if let Some(crate::github::queue::Details::Pull(p)) = gh.details(&r) {
                    let checks = match pr::checks_summary(p).overall() {
                        Some(pr::CheckState::Passed) => palette::rules::Checks::Passed,
                        Some(pr::CheckState::Failed) => palette::rules::Checks::Failed,
                        Some(pr::CheckState::Running) => palette::rules::Checks::Running,
                        _ => palette::rules::Checks::Unknown,
                    };
                    facts.pulls.push(palette::rules::PullFacts {
                        repo: repo.clone(),
                        number: *number,
                        checks,
                        merged: p.merged(),
                        open: p.open(),
                        mergeable: p.mergeable.clone(),
                        review: p.review_decision.clone(),
                        reviewers: match pr::waiting_on(p, &me) {
                            pr::WaitingOn::Reviewers(w) => w,
                            _ => Vec::new(),
                        },
                        ..Default::default()
                    });
                }
            }
        }
        let ci = self.ci.read(cx);
        for p in &self.projects {
            if let Some(repo) = ci.repo(&p.path) {
                for run in &repo.runs {
                    if run.state() == crate::ci::State::Failed {
                        facts.failed_runs.push(palette::rules::FailedRun {
                            project: p.path.clone(),
                            branch: run.head_branch.clone(),
                            id: run.id,
                            at: crate::ci::parse_time(&run.updated_at).unwrap_or(0),
                            ..Default::default()
                        });
                    }
                }
            }
        }
        for e in self.projects.iter().flat_map(|p| p.environments.iter()) {
            for s in &e.sessions {
                facts.sessions.push(palette::rules::SessionFacts {
                    id: s.id.to_string(),
                    working: s.status == Status::Working,
                    by: None,
                });
            }
        }
        facts
    }

    /// Asks GitHub about the pull requests rules wait on, when it has not yet.
    fn fetch_rule_pulls(&mut self, cx: &mut Context<Self>) {
        let refs: Vec<ItemRef> = self
            .rules
            .waiting()
            .filter_map(|r| match &r.trigger {
                palette::rules::Trigger::PrChecksPass { repo, number }
                | palette::rules::Trigger::PrMerged { repo, number } => Some(ItemRef {
                    repo: repo.clone(),
                    number: *number,
                    kind: pr::ItemKind::Pull,
                }),
                _ => None,
            })
            .collect();
        for r in refs {
            self.github.update(cx, |g, cx| g.fetch_item(r, cx));
        }
    }

    /// Checks every waiting rule and runs those whose moment came.
    pub(super) fn check_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A save that failed earlier (a cancel, a finish) is tried again here.
        if self.rules.unsaved && self.save_rules(cx).is_ok() {
            self.refresh_automations(cx);
        }
        if self.rules.waiting().next().is_none() {
            return;
        }
        let facts = self.rule_facts(cx);
        let now = crate::memory::now();
        let mut fire = Vec::new();
        let mut failed = Vec::new();
        let mut changed = false;
        for rule in self.rules.items.iter_mut() {
            if rule.state != palette::rules::State::Waiting {
                continue;
            }
            let before = rule.note.clone();
            match palette::rules::check(rule, &facts, now) {
                palette::rules::Outcome::Fire => {
                    changed = true;
                    match palette::rules::workdir(rule, |d| d.exists()) {
                        Ok(dir) => {
                            // Done or Failed once its steps ended (`run_rule`);
                            // running, it isn't checked again.
                            rule.state = palette::rules::State::Running;
                            fire.push((rule.clone(), dir));
                        }
                        Err(why) => {
                            rule.note = why.clone();
                            rule.state = palette::rules::State::Failed(why);
                            failed.push(rule.clone());
                        }
                    }
                }
                palette::rules::Outcome::Expired => {
                    rule.state = palette::rules::State::Expired;
                    changed = true;
                }
                palette::rules::Outcome::Wait(_) => changed |= rule.note != before,
            }
        }
        self.rules.tidy(now);
        if changed {
            let ids: Vec<u64> = fire.iter().map(|(r, _)| r.id).collect();
            let was_unsaved = self.rules.unsaved;
            if let Err(why) = self.rules.save_fired(&ids) {
                // Running is not on disk, so nothing runs: after a restart the
                // file would say Waiting and run the steps a second time. The
                // rules stay waiting and the next check tries again.
                fire.clear();
                if !was_unsaved {
                    self.rules_not_saved(&why, cx);
                }
            }
            self.refresh_automations(cx);
        }
        for rule in failed {
            self.notify_from(
                AlertKind::Failure,
                &rule.title,
                &t!("palette-cmd-rule-did-not-run", reason = rule.note.clone()),
                None,
                None,
                "arakun",
                cx,
            );
        }
        for (rule, dir) in fire {
            self.run_rule(rule, dir, window, cx);
        }
    }

    /// Saves the rules, and says so the first time saving fails (the 15 s
    /// checks retry it and would repeat the alert).
    pub(super) fn save_rules(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let was_unsaved = self.rules.unsaved;
        let done = self.rules.save();
        if let Err(why) = &done
            && !was_unsaved
        {
            self.rules_not_saved(why, cx);
        }
        done
    }

    fn rules_not_saved(&self, why: &str, cx: &mut Context<Self>) {
        self.notify_from(
            AlertKind::Failure,
            &t!("palette-cmd-rules-not-saved"),
            &t!("palette-cmd-rules-not-saved-body", reason = why.to_string()),
            None,
            None,
            "arakun",
            cx,
        );
    }

    /// The head commit GitHub last showed for a pull request, if it was read.
    fn pull_head(&self, item: &ItemRef, cx: &App) -> Option<String> {
        match self.github.read(cx).details(item) {
            Some(crate::github::queue::Details::Pull(p)) if !p.head_ref_oid.is_empty() => {
                Some(p.head_ref_oid.clone())
            }
            _ => None,
        }
    }

    /// Runs a fired rule's steps in order. A merge is awaited before the
    /// next step starts, and a step that fails stops the rest: a command
    /// after a merge must not run when the merge didn't happen. The rule is
    /// marked done or failed from how the steps went.
    fn run_rule(
        &mut self,
        rule: palette::rules::Rule,
        // From `rules::workdir`: the rule's own folder, checked to exist.
        dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pull = match &rule.trigger {
            palette::rules::Trigger::PrChecksPass { repo, number }
            | palette::rules::Trigger::PrMerged { repo, number } => Some(ItemRef {
                repo: repo.clone(),
                number: *number,
                kind: pr::ItemKind::Pull,
            }),
            _ => None,
        };
        // The head whose checks just passed, read in the same moment as the
        // check: a push after that is not merged.
        let head = pull.as_ref().and_then(|p| self.pull_head(p, cx));
        cx.spawn_in(window, async move |this, cx| {
            // Err holds why it stopped, and whether that was already told.
            let mut result: Result<(), (String, bool)> = Ok(());
            for step in &rule.steps {
                let done = match step {
                    palette::rules::Step::Merge { method } => {
                        match (pull.clone(), head.clone()) {
                            (None, _) => Err((t!("palette-cmd-rule-no-pull").to_string(), false)),
                            (Some(_), None) => {
                                Err((t!("palette-cmd-rule-not-loaded").to_string(), false))
                            }
                            (Some(item), Some(head)) => {
                                let method = match method.as_str() {
                                    "merge" => pr::MergeMethod::Merge,
                                    "rebase" => pr::MergeMethod::Rebase,
                                    _ => pr::MergeMethod::Squash,
                                };
                                let it = item.clone();
                                let sent = cx
                                    .background_spawn(crate::guard::task(async move {
                                        pr::merge(&it, method, &head, None)
                                    }))
                                    .await;
                                // A merge that GitHub refused was already told.
                                this.update(cx, |this, cx| {
                                    this.merged_by_rule(&rule, &item, sent, cx)
                                })
                                .unwrap_or_else(|_| {
                                    Err(t!("palette-cmd-rule-app-closed").to_string())
                                })
                                .map_err(|why| (why, true))
                            }
                        }
                    }
                    step => this
                        .update_in(cx, |this, window, cx| {
                            this.run_rule_step(
                                &rule,
                                step,
                                dir.as_deref(),
                                pull.is_some(),
                                window,
                                cx,
                            )
                        })
                        .unwrap_or_else(|_| Err(t!("palette-cmd-rule-app-closed").to_string()))
                        .map_err(|why| (why, false)),
                };
                if let Err(stop) = done {
                    result = Err(stop);
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Err((why, false)) = &result {
                    this.notify_from(
                        AlertKind::Failure,
                        &rule.title,
                        &t!("palette-cmd-rule-stopped", reason = why.clone()),
                        pull.as_ref().map(|_| Open::GitHub(None)),
                        None,
                        "arakun",
                        cx,
                    );
                }
                if this.rules.finish(rule.id, result.map_err(|(why, _)| why)) {
                    // Unsaved, the file still says Running: after a restart the
                    // rule shows as cut short and is not run again.
                    let _ = this.save_rules(cx);
                    this.refresh_automations(cx);
                }
            });
        })
        .detach();
    }

    /// Says how a rule's merge went and reads the pull request again.
    /// Ok only when GitHub merged it; Err says why it didn't.
    fn merged_by_rule(
        &mut self,
        rule: &palette::rules::Rule,
        item: &ItemRef,
        sent: Result<pr::Merge, crate::github::Error>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let notify = rule
            .steps
            .iter()
            .any(|s| matches!(s, palette::rules::Step::Notify { .. }));
        let (kind, text, done) = rule_merge(sent, item);
        // A merge says how it went itself.
        if notify || kind != AlertKind::Success {
            self.notify_from(
                kind,
                &rule.title,
                &text,
                Some(Open::GitHub(None)),
                None,
                "github",
                cx,
            );
        }
        self.github
            .update(cx, |g, cx| g.fetch_item(item.clone(), cx));
        done
    }

    /// One step of a rule other than a merge. Err when it could not start.
    fn run_rule_step(
        &mut self,
        rule: &palette::rules::Rule,
        step: &palette::rules::Step,
        dir: Option<&Path>,
        has_pull: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match step {
            palette::rules::Step::Merge { .. } => Ok(()),
            palette::rules::Step::Notify { text } => {
                // A merge says how it went itself.
                if !rule
                    .steps
                    .iter()
                    .any(|s| matches!(s, palette::rules::Step::Merge { .. }))
                {
                    // A reminder's title already holds its text.
                    let title = match rule.trigger {
                        palette::rules::Trigger::At { at } => {
                            palette::rules::reminder_title(at, crate::memory::now())
                        }
                        _ => rule.title.clone(),
                    };
                    self.notify_from(
                        AlertKind::Info,
                        &title,
                        text,
                        has_pull.then_some(Open::GitHub(None)),
                        None,
                        "arakun",
                        cx,
                    );
                }
                Ok(())
            }
            palette::rules::Step::Run { command } => {
                let d = dir.ok_or_else(|| t!("palette-cmd-rule-no-folder-run").to_string())?;
                self.run_in_terminal(d, command, false, window, cx)
                    .map(|_| ())
                    .ok_or_else(|| {
                        t!("palette-cmd-rule-no-terminal", command = command.clone()).to_string()
                    })
            }
            palette::rules::Step::Agent { prompt } => {
                let d = dir.ok_or_else(|| t!("palette-cmd-rule-no-folder-agent").to_string())?;
                let agent = self
                    .find_env(d)
                    .map(|e| e.agent)
                    .unwrap_or(AgentKind::Claude);
                self.start_session_in(
                    d,
                    agent,
                    head(prompt, 60).into(),
                    prompt.clone(),
                    false,
                    window,
                    cx,
                )
                .map(|_| ())
                .ok_or_else(|| t!("palette-cmd-rule-agent-failed").to_string())
            }
        }
    }

    /// The rule ticker: rules wait on GitHub and CI, which poll on their own;
    /// this looks at what they found every few seconds.
    pub(super) fn start_rule_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut n = 0u32;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(15))
                    .await;
                n += 1;
                let ok = this
                    .update_in(cx, |this, window, cx| {
                        // Every two minutes, read the watched pull requests again.
                        if n % 8 == 1 && this.rules.waiting().next().is_some() {
                            this.fetch_rule_pulls(cx);
                        }
                        this.check_rules(window, cx);
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    /// The Pinned block at the top of the sidebar.
    pub(super) fn render_pinned_block(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use crate::ui::Typography as _;
        use gpui::prelude::FluentBuilder as _;
        use gpui::{
            InteractiveElement as _, IntoElement, ParentElement as _,
            StatefulInteractiveElement as _, Styled as _, div, px,
        };
        if self.rail_narrow() {
            return None;
        }
        // A pin keeps its shortcut index, but can't expose a gated view.
        let pins: Vec<_> = self
            .pins
            .items
            .iter()
            .enumerate()
            .filter(|(_, pin)| {
                pin.kind != "view"
                    || View::ALL.iter().any(|v| {
                        v.id().eq_ignore_ascii_case(&pin.id)
                            && self.rail_shows(&crate::sidebar::Piece::view(*v), cx)
                    })
            })
            .collect();
        if pins.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .px(crate::ui::sp(8.))
                .pb(crate::ui::sp(6.))
                .gap(crate::ui::sp(1.))
                .child(
                    div()
                        .px(crate::ui::sp(8.))
                        .pt(crate::ui::sp(4.))
                        .pb(crate::ui::sp(3.))
                        .ty(crate::ui::Type::Caption)
                        .text_color(theme::text_faint())
                        .child(t!("palette-cmd-pinned")),
                )
                .children(pins.into_iter().map(|(n, p)| {
                    let view = View::ALL
                        .iter()
                        .find(|v| v.id().eq_ignore_ascii_case(&p.id));
                    let icon = match p.kind.as_str() {
                        _ if p.own_icon().is_some() => p.own_icon().unwrap_or("pin"),
                        "view" if view.is_some() => view.map_or("pin", |v| v.icon()),
                        "session" => "message01",
                        "pull" => "git-pull-request",
                        "view" => "dashboard-square01",
                        "branch" => "git-branch",
                        "project" => "folder01",
                        "command" => "flash",
                        "run" => "activity01",
                        "memory" => "bot",
                        "person" => "user",
                        _ => "pin",
                    };
                    let row = div()
                        .id(("rail-pin", n))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(9.))
                        .h(px(28.))
                        .px(crate::ui::sp(9.))
                        .rounded(crate::ui::rad(8.))
                        .cursor_pointer()
                        .ty(crate::ui::Type::Label)
                        .text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::fill_hover()).text_color(theme::text()))
                        .child(crate::ui::icon(icon, 14.).text_color(theme::text_subtle()))
                        .child(div().flex_1().min_w_0().truncate().child(p.label.clone()))
                        .when(n < 9, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .ty(crate::ui::Type::Caption)
                                    .font_family(theme::FONT_MONO)
                                    .text_color(theme::text_faint())
                                    .child(format!("{}", n + 1)),
                            )
                        })
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.open_pinned(n, window, cx)),
                        );
                    crate::ui::labelled(row, gpui::Role::Button, p.label.clone())
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.menu = Some(ContextMenu {
                                    target: MenuTarget::Pin(n),
                                    at: ev.position,
                                });
                                cx.notify();
                            }),
                        )
                        .into_any_element()
                }))
                .into_any_element(),
        )
    }
}

/// "Connect arakun-pilot…", or its settings once it is connected.
fn pilot_command(connected: bool) -> Item {
    let (label, blurb) = if connected {
        (
            Text::Key("palette-cmd-pilot-settings"),
            Text::Key("palette-cmd-pilot-settings-blurb"),
        )
    } else {
        (
            Text::Key("palette-cmd-pilot-connect"),
            Text::Key("palette-cmd-pilot-connect-blurb"),
        )
    };
    Item::new(
        "command:pilot-connect",
        Kind::Command,
        label.get(),
        Target::PilotConnect,
    )
    .icon("link01", Tint::Violet)
    .section("Commands")
    .boost(-5)
    .extra(label.english().to_string())
    .preview(Preview::Command {
        blurb: blurb.get().to_string(),
        keys: Vec::new(),
        // l10n: a CLI command
        cli: Some("arakun github pilot connect <url> --token -".into()),
    })
}

/// "Send to the cloud agent…", offered only when arakun-pilot is set up.
fn cloud_command(config: Option<&pilot::Config>) -> Option<Item> {
    let config = config?;
    let blurb = if config.admin_token.is_some() {
        t!("palette-cmd-cloud-task-blurb")
    } else {
        t!("palette-cmd-cloud-task-needs-admin")
    };
    let label = Text::Key("palette-cmd-cloud-task");
    Some(
        Item::new(
            "command:cloud-task",
            Kind::Command,
            label.get(),
            Target::CloudTask,
        )
        .icon("cloud-upload", Tint::Violet)
        .section("Commands")
        .boost(-5)
        .extra(label.english().to_string())
        .preview(Preview::Command {
            blurb: blurb.to_string(),
            keys: Vec::new(),
            cli: None,
        }),
    )
}

/// The action a palette target runs. The window's positions in it
/// (`Project(0)`) are read here as the folders they name, through `project`
/// and `env`, as an action names things by what stays put. `None` for a
/// target whose place is gone, and for the exempt ones in `EXEMPT`, which
/// `run_palette_target` keeps on their own path. No wildcard: a new target
/// fails to compile until it runs an action or is exempt.
fn act_for(
    target: Target,
    project: impl Fn(usize) -> Option<PathBuf>,
    env: impl Fn(usize, usize) -> Option<PathBuf>,
) -> Option<Act> {
    Some(match target {
        Target::Project(pi) => Act::SelectProject { path: project(pi)? },
        Target::Env(pi, ei) => Act::SelectEnv { env: env(pi, ei)? },
        Target::Session(pi, ei, id) => Act::OpenSession {
            env: env(pi, ei)?,
            id,
        },
        Target::NewSession => Act::NewSession,
        Target::NewChat => Act::NewChat,
        Target::NewEnvironment => Act::NewEnv,
        Target::NewEnvironmentWithOptions => Act::NewEnvOptions,
        Target::NewTerminal => Act::NewTerminal,
        Target::NewBrowserTab => Act::NewBrowser,
        Target::AddProject => Act::AddProject,
        Target::CleanUp => Act::CleanUp,
        Target::Onboarding => Act::Onboarding,
        Target::MoreAgents => Act::MoreAgents,
        Target::ToggleDock => Act::ToggleDock,
        Target::ToggleSidebar => Act::ToggleSidebar,
        Target::TogglePanel => Act::TogglePanel,
        Target::Customize => Act::Customize,
        Target::CustomizeSidebar => Act::CustomizeSidebar,
        Target::ShowIsland => Act::ShowIsland,
        Target::ToggleSubagents => Act::ToggleSubagents,
        Target::LeadSwarm => Act::LeadSwarm,
        Target::CloseTab => Act::CloseTab,
        Target::ReopenClosedTab => Act::ReopenTab,
        Target::ZoomIn => Act::ZoomIn,
        Target::ZoomOut => Act::ZoomOut,
        Target::ZoomReset => Act::ZoomReset,
        Target::MinimizeWindow => Act::MinimizeWindow,
        Target::MaximizeWindow => Act::MaximizeWindow,
        Target::ToggleFullScreen => Act::FullScreen,
        Target::Quit => Act::Quit,
        Target::Profile(id) => Act::ShowProfile(id),
        Target::MoveProject { path, profile } => Act::MoveToProfile { path, profile },
        Target::Changes => Act::ShowChanges,
        Target::Stop => Act::Stop,
        Target::Settings => Act::Settings,
        Target::SendFeedback => Act::SendFeedback,
        Target::Runs => Act::OpenRuns { id: None },
        Target::Branches => Act::OpenBranches,
        Target::GitHub => Act::OpenGitHub,
        #[cfg(feature = "canvas")]
        Target::Canvas => Act::OpenCanvas(None),
        #[cfg(feature = "canvas")]
        Target::CanvasOpen => Act::CanvasOpen,
        Target::Branch(name) => Act::RevealBranch(name),
        Target::SignIn(kind) => Act::SignIn(kind),
        Target::View(v) => Act::OpenView(v),
        Target::Pull(item) => Act::OpenPull(item),
        Target::Todo(id) => Act::ToggleTodo(id),
        // The Runs tab lists every project's runs: the root only says whose.
        Target::Run { id, .. } => Act::OpenRuns { id: Some(id) },
        Target::File { path, line } => Act::OpenFile { path, line },
        Target::Url(url) => Act::OpenUrl(url),
        Target::Shell(command) => Act::RunInTerminal(command),
        Target::Setting(s) => Act::ToggleSetting(s),
        Target::OpenSetting(id) => Act::OpenSetting(id),
        Target::Memory => Act::OpenMemory,
        Target::Rerun { root, id } => Act::RerunCi { root, id },
        Target::FixRun { root, id } => Act::FixRun { root, id },
        Target::Ask {
            prompt,
            model,
            branch,
        } => Act::Ask {
            prompt,
            model,
            branch,
        },
        Target::FixError(e) => Act::Ask {
            prompt: fix_prompt(&e),
            model: None,
            branch: None,
        },
        // The palette asks first and sends the head it showed as
        // `PaletteEvent::Merge`. Unconfirmed there is no head, and
        // `merge_pull` merges nothing without one.
        Target::Merge(pull) => Act::MergePull {
            pull,
            head: String::new(),
        },
        Target::CloudTask => Act::CloudTask,
        Target::PilotConnect => Act::PilotConnect,
        Target::Copy(_) | Target::Nothing => return None,
        #[cfg(feature = "coderlabs")]
        Target::Tasks | Target::Task(_) => return None,
    })
}

/// The targets that run no action: the palette's row helpers (`Copy`, and
/// `Nothing` for rows that only show something) and the private features'
/// targets, which stay on their own path.
#[cfg(test)]
const EXEMPT: &[&str] = &["Copy", "Nothing", "Tasks", "Task"];

/// The merge the palette's confirm showed, at the head it showed.
fn confirmed_merge(item: &ItemRef, head: &str) -> Act {
    Act::MergePull {
        pull: item.clone(),
        head: head.to_string(),
    }
}

/// The prompt that asks an agent to fix an error from the clipboard.
fn fix_prompt(e: &palette::clip::ErrorText) -> String {
    let mut prompt = format!(
        // l10n: a prompt for the agent
        "Fix this {}:\n\n```\n{}\n```",
        e.language.trim_start_matches("a "),
        e.text
    );
    if let Some((p, l)) = &e.location {
        // l10n: a prompt for the agent
        prompt.push_str(&format!("\n\nIt points at {p}:{l}."));
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_read_once_at_a_time_however_often_it_is_asked() {
        let mut read = SlugsRead::default();
        assert!(read.ask());
        let started = (0..600).filter(|_| read.ask()).count();
        assert_eq!(started, 0, "a frame during a read starts no other");
        assert!(read.ended(), "all of them get one more, after it");
        assert!(read.ask());
        assert!(!read.ended(), "and no more than that one");
        assert!(!read.running());
    }

    fn alone(outcome: pr::MergeOutcome) -> pr::Merge {
        pr::Merge {
            outcome,
            stack: None,
        }
    }

    #[test]
    fn only_a_merged_pull_request_is_called_merged() {
        let pr = pull();
        assert_eq!(
            merge_text(&alone(pr::MergeOutcome::Merged), &pr),
            "Merged #7"
        );
        for waiting in [
            pr::MergeOutcome::Queued,
            pr::MergeOutcome::QueuedWhenChecksPass,
            pr::MergeOutcome::Sent,
        ] {
            assert!(
                !merge_text(&alone(waiting), &pr).starts_with("Merged"),
                "{waiting:?}"
            );
        }
        assert_eq!(
            merge_text(&alone(pr::MergeOutcome::Queued), &pr),
            "Added #7 to the merge queue"
        );
    }

    #[test]
    fn a_merge_names_the_stack_that_went_with_it() {
        let pr = pull();
        let stacked = |outcome, below| pr::Merge {
            outcome,
            stack: Some(pr::StackPlace {
                position: 3,
                size: 3,
                below,
                base: "main".into(),
            }),
        };
        assert_eq!(
            merge_text(&stacked(pr::MergeOutcome::Queued, 2), &pr),
            "Added #7 and the 2 pull requests below it to the merge queue"
        );
        assert_eq!(
            merge_text(&stacked(pr::MergeOutcome::Merged, 1), &pr),
            "Merged #7 with the pull request below it"
        );
        // The ones below already merged: only this one went.
        assert_eq!(
            merge_text(&stacked(pr::MergeOutcome::Queued, 0), &pr),
            "Added #7 to the merge queue"
        );
        let (kind, text, done) = rule_merge(Ok(stacked(pr::MergeOutcome::Queued, 2)), &pr);
        assert_eq!(kind, AlertKind::Info);
        assert!(text.contains("2 pull requests below it"));
        assert!(done.is_err());
    }

    #[test]
    fn a_rule_goes_on_only_after_a_real_merge() {
        let pr = pull();
        let merged = rule_merge(Ok(alone(pr::MergeOutcome::Merged)), &pr);
        assert_eq!((merged.0, merged.2), (AlertKind::Success, Ok(())));
        // A deploy step after the merge must not run while main lacks it.
        for waiting in [
            pr::MergeOutcome::Queued,
            pr::MergeOutcome::QueuedWhenChecksPass,
            pr::MergeOutcome::Sent,
        ] {
            let (kind, text, done) = rule_merge(Ok(alone(waiting)), &pr);
            assert_eq!(kind, AlertKind::Info);
            assert_eq!(text, merge_text(&alone(waiting), &pr));
            assert_eq!(done, Err("#7 is not merged yet".to_string()));
        }
        let refused = rule_merge(Err(crate::github::Error::Other("no".into())), &pr);
        assert_eq!(refused.0, AlertKind::Failure);
        assert!(refused.2.is_err());
    }

    fn pull() -> ItemRef {
        ItemRef {
            repo: "o/r".into(),
            number: 7,
            kind: pr::ItemKind::Pull,
        }
    }

    /// Position 0 of the window's lists, at fixed folders.
    fn act(target: Target) -> Option<Act> {
        act_for(
            target,
            |pi| (pi == 0).then(|| PathBuf::from("/p")),
            |pi, ei| (pi == 0 && ei == 0).then(|| PathBuf::from("/p/env")),
        )
    }

    /// One of each target, with its variant's name. The match has no
    /// wildcard, so a new target fails to compile here too.
    fn every_target() -> Vec<(Target, &'static str)> {
        let error = palette::clip::ErrorText {
            language: "a Rust error",
            title: Text::Plain("e"),
            headline: "e".into(),
            location: Some(("src/a.rs".into(), 3)),
            text: "boom".into(),
        };
        let all = vec![
            Target::Project(0),
            Target::Env(0, 0),
            Target::Session(0, 0, "s".into()),
            Target::NewSession,
            Target::NewChat,
            Target::NewEnvironment,
            Target::NewEnvironmentWithOptions,
            Target::NewTerminal,
            Target::NewBrowserTab,
            Target::AddProject,
            Target::CleanUp,
            Target::Onboarding,
            Target::MoreAgents,
            Target::ToggleDock,
            Target::ToggleSidebar,
            Target::TogglePanel,
            Target::Customize,
            Target::CustomizeSidebar,
            Target::ShowIsland,
            Target::ToggleSubagents,
            Target::LeadSwarm,
            Target::CloseTab,
            Target::ReopenClosedTab,
            Target::ZoomIn,
            Target::ZoomOut,
            Target::ZoomReset,
            Target::MinimizeWindow,
            Target::MaximizeWindow,
            Target::ToggleFullScreen,
            Target::Quit,
            Target::Profile(Some("p".into())),
            Target::MoveProject {
                path: "/p".into(),
                profile: None,
            },
            Target::Changes,
            Target::Stop,
            Target::Settings,
            Target::SendFeedback,
            #[cfg(feature = "coderlabs")]
            Target::Tasks,
            Target::Runs,
            Target::Branches,
            Target::GitHub,
            #[cfg(feature = "canvas")]
            Target::Canvas,
            #[cfg(feature = "canvas")]
            Target::CanvasOpen,
            Target::Branch("b".into()),
            #[cfg(feature = "coderlabs")]
            Target::Task("t".into()),
            Target::SignIn(AgentKind::Claude),
            Target::View(View::Inbox),
            Target::Pull(pull()),
            Target::Todo(1),
            Target::Run {
                root: "/p".into(),
                id: 1,
            },
            Target::File {
                path: "/p/a.rs".into(),
                line: Some(2),
            },
            Target::Url("https://example.com".into()),
            Target::Shell("ls".into()),
            Target::Setting(Setting::Glass),
            Target::OpenSetting(crate::settings_registry::Id::Language),
            Target::Memory,
            Target::Rerun {
                root: "/p".into(),
                id: 1,
            },
            Target::FixRun {
                root: "/p".into(),
                id: 1,
            },
            Target::Copy("x".into()),
            Target::Ask {
                prompt: "p".into(),
                model: None,
                branch: None,
            },
            Target::FixError(error),
            Target::Merge(pull()),
            Target::CloudTask,
            Target::PilotConnect,
            Target::Nothing,
        ];
        all.into_iter()
            .map(|t| {
                let name = match &t {
                    Target::Project(..) => "Project",
                    Target::Env(..) => "Env",
                    Target::Session(..) => "Session",
                    Target::NewSession => "NewSession",
                    Target::NewChat => "NewChat",
                    Target::NewEnvironment => "NewEnvironment",
                    Target::NewEnvironmentWithOptions => "NewEnvironmentWithOptions",
                    Target::NewTerminal => "NewTerminal",
                    Target::NewBrowserTab => "NewBrowserTab",
                    Target::AddProject => "AddProject",
                    Target::CleanUp => "CleanUp",
                    Target::Onboarding => "Onboarding",
                    Target::MoreAgents => "MoreAgents",
                    Target::ToggleDock => "ToggleDock",
                    Target::ToggleSidebar => "ToggleSidebar",
                    Target::TogglePanel => "TogglePanel",
                    Target::Customize => "Customize",
                    Target::CustomizeSidebar => "CustomizeSidebar",
                    Target::ShowIsland => "ShowIsland",
                    Target::ToggleSubagents => "ToggleSubagents",
                    Target::LeadSwarm => "LeadSwarm",
                    Target::CloseTab => "CloseTab",
                    Target::ReopenClosedTab => "ReopenClosedTab",
                    Target::ZoomIn => "ZoomIn",
                    Target::ZoomOut => "ZoomOut",
                    Target::ZoomReset => "ZoomReset",
                    Target::MinimizeWindow => "MinimizeWindow",
                    Target::MaximizeWindow => "MaximizeWindow",
                    Target::ToggleFullScreen => "ToggleFullScreen",
                    Target::Quit => "Quit",
                    Target::Profile(_) => "Profile",
                    Target::MoveProject { .. } => "MoveProject",
                    Target::Changes => "Changes",
                    Target::Stop => "Stop",
                    Target::Settings => "Settings",
                    Target::SendFeedback => "SendFeedback",
                    #[cfg(feature = "coderlabs")]
                    Target::Tasks => "Tasks",
                    Target::Runs => "Runs",
                    Target::Branches => "Branches",
                    Target::GitHub => "GitHub",
                    #[cfg(feature = "canvas")]
                    Target::Canvas => "Canvas",
                    #[cfg(feature = "canvas")]
                    Target::CanvasOpen => "CanvasOpen",
                    Target::Branch(_) => "Branch",
                    #[cfg(feature = "coderlabs")]
                    Target::Task(_) => "Task",
                    Target::SignIn(_) => "SignIn",
                    Target::View(_) => "View",
                    Target::Pull(_) => "Pull",
                    Target::Todo(_) => "Todo",
                    Target::Run { .. } => "Run",
                    Target::File { .. } => "File",
                    Target::Url(_) => "Url",
                    Target::Shell(_) => "Shell",
                    Target::Setting(_) => "Setting",
                    Target::OpenSetting(_) => "OpenSetting",
                    Target::Memory => "Memory",
                    Target::Rerun { .. } => "Rerun",
                    Target::FixRun { .. } => "FixRun",
                    Target::Copy(_) => "Copy",
                    Target::Ask { .. } => "Ask",
                    Target::FixError(_) => "FixError",
                    Target::Merge(_) => "Merge",
                    Target::CloudTask => "CloudTask",
                    Target::PilotConnect => "PilotConnect",
                    Target::Nothing => "Nothing",
                };
                (t, name)
            })
            .collect()
    }

    #[test]
    fn every_target_runs_a_listed_action_unless_exempt() {
        for (target, name) in every_target() {
            let mapped = act(target);
            if EXEMPT.contains(&name) {
                assert_eq!(mapped, None, "{name} is exempt but runs an action");
                continue;
            }
            let act = mapped.unwrap_or_else(|| panic!("{name} runs no action"));
            assert!(
                crate::actions::ACTIONS.iter().any(|d| d.name == act.name()),
                "{name} runs {}, which is not listed",
                act.name()
            );
        }
    }

    #[test]
    fn only_row_helpers_and_private_features_are_exempt() {
        assert_eq!(EXEMPT, ["Copy", "Nothing", "Tasks", "Task"]);
    }

    #[test]
    fn window_positions_become_folders_and_ids() {
        assert_eq!(
            act(Target::Project(0)),
            Some(Act::SelectProject { path: "/p".into() })
        );
        assert_eq!(
            act(Target::Env(0, 0)),
            Some(Act::SelectEnv {
                env: "/p/env".into()
            })
        );
        assert_eq!(
            act(Target::Session(0, 0, "s1".into())),
            Some(Act::OpenSession {
                env: "/p/env".into(),
                id: "s1".into()
            })
        );
        // Gone since the palette listed it: nothing runs.
        assert_eq!(act(Target::Project(3)), None);
        assert_eq!(act(Target::Env(0, 4)), None);
        assert_eq!(act(Target::Session(1, 0, "s1".into())), None);
    }

    #[test]
    fn targets_carry_their_arguments_over() {
        assert_eq!(
            act(Target::Run {
                root: "/p".into(),
                id: 4
            }),
            Some(Act::OpenRuns { id: Some(4) })
        );
        assert_eq!(act(Target::Runs), Some(Act::OpenRuns { id: None }));
        assert_eq!(act(Target::Todo(9)), Some(Act::ToggleTodo(9)));
        let Some(Act::Ask {
            prompt,
            model: None,
            branch: None,
        }) = act(Target::FixError(palette::clip::ErrorText {
            language: "a Rust error",
            title: Text::Plain("e"),
            headline: "e".into(),
            location: Some(("src/a.rs".into(), 3)),
            text: "boom".into(),
        }))
        else {
            panic!("a clipboard error asks an agent");
        };
        assert!(prompt.starts_with("Fix this Rust error:"), "{prompt}");
        assert!(prompt.contains("boom") && prompt.ends_with("It points at src/a.rs:3."));
    }

    #[test]
    fn a_pinned_command_still_runs_its_action() {
        let mut rows = Vec::new();
        Shell::command_rows(true, false, &mut rows);
        let pin = palette::pins::Pin {
            kind: "command".into(),
            id: "new-session".into(),
            label: "New session".into(),
        };
        let row = rows.into_iter().find(|i| i.key == pin.key()).unwrap();
        assert_eq!(act(row.target).map(|a| a.name()), Some("new-session"));
    }

    #[test]
    fn a_merge_runs_at_the_head_the_confirm_showed() {
        assert_eq!(
            confirmed_merge(&pull(), "abc123"),
            Act::MergePull {
                pull: pull(),
                head: "abc123".into()
            }
        );
        // Unconfirmed, it has no head, which never merges.
        assert_eq!(
            act(Target::Merge(pull())),
            Some(Act::MergePull {
                pull: pull(),
                head: String::new()
            })
        );
    }

    #[test]
    fn command_rows_show_the_keymaps_keys() {
        let mut rows = Vec::new();
        Shell::command_rows(true, false, &mut rows);
        let mut keyed = 0;
        for row in &rows {
            let action = row.key.trim_start_matches("command:");
            if let Some(caps) = crate::keymap::caps_for(action) {
                keyed += 1;
                assert_eq!(row.keys, caps, "{action}");
                assert!(
                    matches!(&row.preview, Preview::Command { keys, .. } if *keys == caps),
                    "{action}"
                );
            }
        }
        assert!(keyed >= 16, "only {keyed} rows have keys");
        // What the rows showed before their keys came from the keymap.
        let before: &[(&str, &[&str])] = &[
            ("new-session", &["Ctrl", "T"]),
            ("new-env", &["Ctrl", "⇧", "N"]),
            ("new-env-options", &["Ctrl", "Alt", "N"]),
            ("new-terminal", &["Ctrl", "⇧", "T"]),
            ("new-browser", &["Ctrl", "⇧", "B"]),
            ("toggle-dock", &["Ctrl", "J"]),
            ("toggle-sidebar", &["Ctrl", "B"]),
            ("toggle-panel", &["Ctrl", "Alt", "B"]),
            ("toggle-subagents", &["Ctrl", "Alt", "S"]),
            ("close-tab", &["Ctrl", "W"]),
            ("reopen-tab", &["Ctrl", "Alt", "T"]),
            ("add-project", &["Ctrl", "O"]),
            ("zoom-in", &["Ctrl", "="]),
            ("zoom-out", &["Ctrl", "-"]),
            ("zoom-reset", &["Ctrl", "0"]),
            ("settings", &["Ctrl", ","]),
            ("onboarding", &[]),
            ("full-screen", &[]),
        ];
        for (key, keys) in before {
            let row = rows
                .iter()
                .find(|r| r.key == format!("command:{key}"))
                .unwrap();
            assert_eq!(row.keys, *keys, "{key}");
        }
    }

    #[test]
    fn the_cloud_command_needs_pilot_set_up() {
        assert!(cloud_command(None).is_none());
        let cfg = pilot::parse_config(br#"{"url": "https://p.dev", "token": "t"}"#).unwrap();
        let item = cloud_command(Some(&cfg)).unwrap();
        assert_eq!(item.target, Target::CloudTask);
        assert!(
            matches!(&item.preview, Preview::Command { blurb, .. } if blurb.contains("admin token"))
        );
        let admin =
            pilot::parse_config(br#"{"url": "https://p.dev", "token": "t", "admin_token": "a"}"#)
                .unwrap();
        assert!(matches!(
            &cloud_command(Some(&admin)).unwrap().preview,
            Preview::Command { blurb, .. } if !blurb.contains("admin token")
        ));
    }

    #[test]
    fn the_pilot_command_connects_or_changes_the_settings() {
        let off = pilot_command(false);
        assert_eq!(off.target, Target::PilotConnect);
        assert!(off.title.starts_with("Connect"));
        assert!(pilot_command(true).title.contains("settings"));
    }

    #[test]
    fn checks_fold_into_bars_keeping_failures() {
        let mut t = vec![Tint::Green; 24];
        t[23] = Tint::Red;
        let b = check_buckets(&t, 6);
        assert_eq!(b.len(), 6);
        assert_eq!(b[5], Tint::Red);
        assert_eq!(check_buckets(&t[..3], 6).len(), 3);
    }
}
