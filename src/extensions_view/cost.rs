//! What each installed plugin, MCP server and skill costs: the tokens it adds
//! to every message of Claude Code and when a session last used it, from the
//! report the Usage tab reads (`usage_where`). The Installed pages and the
//! details show it in a quiet line, sort and filter by it, and turn an item
//! off with Undo (`agent::context_fix`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::agent::context_fix::{self, Reach, SkillScope};
use crate::usage_where::{self, Fix as CostFix, ItemCost, ItemKind as CostKind};

/// The days of sessions the Marketplace reads when the Usage tab has not
/// read any lately: the Usage tab's own default.
const WINDOW_DAYS: u64 = 30;
const DAY: u64 = 24 * 60 * 60;

/// Each item's cost, by kind and the name `usage_where` gives it.
pub(super) struct Costs {
    items: BTreeMap<(CostKind, String), ItemCost>,
    /// How many days of sessions it covers.
    pub(super) days: u64,
    /// Unix seconds when it was read, so "3 days ago" stays put.
    now: u64,
    /// Each project's root, and the folders its sessions ran in.
    folders: BTreeMap<PathBuf, Vec<PathBuf>>,
}

impl Costs {
    fn new(items: Vec<ItemCost>, since: u64, now: u64) -> Self {
        Self {
            items: items
                .into_iter()
                .map(|c| ((c.kind.clone(), c.name.clone()), c))
                .collect(),
            days: (now.saturating_sub(since) + DAY / 2) / DAY,
            now,
            folders: BTreeMap::new(),
        }
    }

    fn of(report: &usage_where::Report, since: u64, now: u64) -> Self {
        let mut c = Self::new(usage_where::item_costs(report), since, now);
        c.folders = report
            .projects
            .iter()
            .map(|p| (p.cwd.clone(), report.folders_of(&p.cwd).to_vec()))
            .collect();
        c
    }

    /// For each project `c` comes from, its root and its sessions' folders.
    fn projects_of(&self, c: &ItemCost) -> Vec<(PathBuf, Vec<PathBuf>)> {
        c.projects
            .iter()
            .map(|p| (p.clone(), self.folders.get(p).cloned().unwrap_or_default()))
            .collect()
    }

    fn get(&self, kind: CostKind, name: &str) -> Option<&ItemCost> {
        self.items
            .get(&(kind, name.to_string()))
            .filter(|c| c.tokens_a_message > 0)
    }

    /// A plugin by its id; its short name when the report could not find
    /// the install.
    pub(super) fn plugin(&self, id: &str) -> Option<&ItemCost> {
        self.get(CostKind::Plugin, id).or_else(|| {
            let short = id.split('@').next().unwrap_or(id);
            self.get(CostKind::Plugin, short)
        })
    }

    pub(super) fn server(&self, name: &str) -> Option<&ItemCost> {
        self.get(CostKind::Server, name)
    }

    pub(super) fn skill(&self, name: &str) -> Option<&ItemCost> {
        self.get(CostKind::Skill, name)
    }

    /// "~22k tokens a message · not used in 30 days".
    pub(super) fn line(&self, c: &ItemCost) -> String {
        cost_line(c, self.days, self.now)
    }

    /// Not used by any session it covers.
    pub(super) fn unused(c: Option<&ItemCost>) -> bool {
        c.is_some_and(|c| c.last_used.is_none())
    }
}

fn cost_line(c: &ItemCost, days: u64, now: u64) -> String {
    let used = match c.last_used {
        None => format!("not used in {days} days"),
        Some(at) => match now.saturating_sub(at) / DAY {
            0 => "used today".to_string(),
            1 => "used yesterday".to_string(),
            n => format!("used {n} days ago"),
        },
    };
    format!(
        "~{} tokens a message · {used}",
        usage_where::count(c.tokens_a_message)
    )
}

/// The project a server's "In this project" covers: its root, the folders
/// its sessions ran in, and the name of the folder Claude Code keeps its
/// settings under, which every environment of it shares.
#[derive(Clone)]
struct Project {
    root: PathBuf,
    also: Vec<PathBuf>,
    name: String,
}

/// What a Turn off reaches, worked out before the confirm shows.
#[derive(Clone)]
enum Scope {
    Project(Project),
    Skill(SkillScope),
}

/// The project of `cwd` among `projects` (each root with its sessions'
/// folders): the one it is, is under, ran a session in, or shares Claude
/// Code's project with (an environment of it). The most specific one wins,
/// so a repository inside another is its own project. `cwd` itself when
/// none is. Blocking, but only reads files.
fn project_for(cwd: &Path, projects: Vec<(PathBuf, Vec<PathBuf>)>) -> Project {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let here = canon(cwd);
    // How closely a project holds `cwd`: the length of the root it is under,
    // or of the session folder it is.
    let near = |(root, also): &(PathBuf, Vec<PathBuf>)| {
        let root = canon(root);
        let under = here.starts_with(&root).then(|| root.components().count());
        let ran = also
            .iter()
            .any(|f| canon(f) == here)
            .then(|| here.components().count());
        under.max(ran)
    };
    let key = |dir: &Path| context_fix::project_folders(dir, &[]).into_iter().next();
    let found = projects
        .iter()
        .filter_map(|p| Some((near(p)?, p)))
        .max_by_key(|(n, _)| *n)
        .map(|(_, p)| p.clone())
        .or_else(|| {
            let mine = key(cwd)?;
            projects
                .into_iter()
                .find(|(root, _)| key(root).as_ref() == Some(&mine))
        });
    let (root, also) = found.unwrap_or_else(|| (cwd.to_path_buf(), Vec::new()));
    let main = key(&root).unwrap_or_else(|| root.clone());
    let name = main.file_name().map_or_else(
        || main.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    Project { root, also, name }
}

/// A fix that was applied here, for its Undo.
pub(super) struct Done {
    record: String,
    what: String,
}

#[derive(Default)]
pub(super) struct CostState {
    pub(super) costs: Loadable<Costs, Infallible>,
    at: Option<Instant>,
    /// Installed lists the largest first.
    pub(super) by_cost: bool,
    /// Installed lists only what no session used.
    pub(super) unused: bool,
    /// The item whose Turn off was clicked once, and where it would apply.
    confirm: Option<(String, Reach)>,
    /// What the confirmed Turn off reaches (a server's project, a skill's
    /// scope), None while it is being worked out.
    scope: Option<Scope>,
    /// The item being turned off, or the fix being undone.
    busy: Option<String>,
    /// The last fix applied here.
    pub(super) done: Option<Done>,
}

impl CostState {
    pub(super) fn clear_confirm(&mut self) {
        self.confirm = None;
        self.scope = None;
    }

    pub(super) fn get(&self) -> Option<&Costs> {
        self.costs.data.as_ref()
    }
}

/// What an item is called in the confirm and the notice.
fn what(c: &ItemCost) -> String {
    match c.kind {
        CostKind::Plugin => format!("the {} plugin", c.name.split('@').next().unwrap_or(&c.name)),
        CostKind::Server => format!("the {} server", display_name(&c.name)),
        _ => skill_short(&c.name).to_string(),
    }
}

/// What turning `c` off at `reach` does, said before it happens. `scope`
/// is what it reaches, when known.
fn confirm_text(c: &ItemCost, reach: Reach, scope: Option<&Scope>) -> String {
    let saves = format!(
        "about {} tokens a message",
        usage_where::count(c.tokens_a_message)
    );
    let what = what(c);
    let body = match (&c.fix, reach, scope) {
        (CostFix::ServerOff { .. }, Reach::Folder, Some(Scope::Project(p))) => format!(
            "Turn off {what} in {} (and all its environments)? Claude Code stops loading it there, which saves {saves}.",
            p.name
        ),
        (CostFix::ServerOff { .. }, Reach::Folder, _) => format!(
            "Turn off {what} in this project? Claude Code stops loading it there, which saves {saves}."
        ),
        (
            CostFix::ServerOff {
                plugin: Some(p), ..
            },
            Reach::Everywhere,
            _,
        ) => format!(
            "Turn off {what} everywhere? Claude Code can't drop one server of a plugin, so this turns the {} plugin off, which saves {saves}.",
            p.split('@').next().unwrap_or(p)
        ),
        (CostFix::ServerOff { .. }, Reach::Everywhere, _) => format!(
            "Turn off {what} everywhere? It leaves ~/.claude.json and Arakun keeps its config, which saves {saves}."
        ),
        (CostFix::SkillsOff { .. }, _, Some(Scope::Skill(SkillScope::Plugin))) => {
            return format!("{what} comes with a plugin: only turning the plugin off removes it.");
        }
        (CostFix::SkillsOff { .. }, _, Some(Scope::Skill(SkillScope::Unknown))) => {
            return format!(
                "{what} is built into Claude Code or is not in a skills folder, so it can't be turned off here."
            );
        }
        (CostFix::SkillsOff { .. }, _, Some(Scope::Skill(SkillScope::User))) => format!(
            "Turn off {what}? It is your own skill, in ~/.claude/skills, so it turns off in every project. Its folder moves to skills-off next to skills, which saves {saves}."
        ),
        (CostFix::SkillsOff { .. }, _, Some(Scope::Skill(SkillScope::Project))) => format!(
            "Turn off {what} in this project? It is the project's skill, in .claude/skills. Its folder moves to skills-off next to skills, which saves {saves}."
        ),
        (CostFix::SkillsOff { .. }, _, _) => format!(
            "Turn off {what}? Its folder moves to skills-off next to skills, which saves {saves}."
        ),
        _ => format!("Turn off {what}? Claude Code stops loading it, which saves {saves}."),
    };
    format!("{body} New sessions see the change. You can undo it.")
}

/// Whether a Turn off with this scope can go ahead: a plugin's skill and
/// one not found can't.
fn can_go(scope: Option<&Scope>) -> bool {
    !matches!(
        scope,
        Some(Scope::Skill(SkillScope::Plugin | SkillScope::Unknown))
    )
}

impl ExtensionsView {
    /// Reads what each item costs, off the main thread: the Usage tab's
    /// report when it read one lately, else a scan of its own.
    pub(super) fn load_costs(&mut self, force: bool, cx: &mut Context<Self>) {
        let fresh = self.cs.at.is_some_and(|t| t.elapsed() < STALE);
        if (fresh && !force) || self.cs.costs.loading() {
            return;
        }
        self.cs.costs.start(
            cx,
            |this| &mut this.cs.costs,
            async move {
                let now = crate::model::unix_now();
                let last = if force {
                    None
                } else {
                    usage_where::recent(STALE)
                };
                let (since, report) = match last {
                    Some(last) => last,
                    None => {
                        let since = now.saturating_sub(WINDOW_DAYS * DAY);
                        (since, std::sync::Arc::new(usage_where::scan(since)))
                    }
                };
                Some(Costs::of(&report, since, now))
            },
            |this, costs, _| {
                // None: the scan panicked; keep what shows.
                if let Some(costs) = costs {
                    this.cs.costs.settle(Ok(costs));
                }
                this.cs.at = Some(Instant::now());
            },
        );
    }

    /// Sorts and filters an Installed list's `rows` as Sort and Unused ask.
    /// `cost` finds a row's item in the report.
    pub(super) fn arrange_rows<T>(
        &self,
        rows: &mut Vec<T>,
        cost: impl for<'a> Fn(&'a Costs, &T) -> Option<&'a ItemCost>,
    ) {
        let costs = self.cs.get();
        let find = |r: &T| costs.and_then(|c| cost(c, r));
        arrange(
            rows,
            self.cs.by_cost,
            self.cs.unused,
            |r| find(r).map(|c| c.tokens_a_message),
            |r| !Costs::unused(find(r)),
        );
    }

    /// What an Installed list says when Unused leaves nothing in it.
    pub(super) fn unused_empty(&self) -> Option<String> {
        self.cs.unused.then(|| match self.cs.get() {
            Some(c) => format!(
                "Everything here was used in the last {} days, or Claude Code never loaded it.",
                c.days
            ),
            None => "Reading Claude Code's sessions…".to_string(),
        })
    }

    /// Whether the details of `c` are open below its row: its Turn off was
    /// clicked, or it is being turned off.
    pub(super) fn cost_open(&self, c: Option<&ItemCost>) -> bool {
        let Some(c) = c else { return false };
        let key = format!("{:?}:{}", c.kind, c.name);
        self.cs.busy.as_ref() == Some(&key)
            || self.cs.confirm.as_ref().is_some_and(|(k, _)| k == &key)
    }

    /// Turn off in a skill's row: the confirm opens below it.
    pub(super) fn skill_off_button(
        &self,
        c: Option<&ItemCost>,
        id: SharedString,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let c = c.filter(|c| matches!(c.fix, CostFix::SkillsOff { .. }))?;
        self.cwd.as_ref()?;
        let item = c.clone();
        let label = format!("Turn off {}", skill_short(&c.name));
        Some(
            ui::button(id, "Turn off", ButtonKind::Ghost, self.cs.busy.is_none())
                .aria_label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_turn_off(&item, Reach::Folder, cx);
                })),
        )
    }

    /// The quiet line under an item's name, when the report has it.
    pub(super) fn cost_text(&self, c: Option<&ItemCost>) -> Option<String> {
        Some(self.cs.get()?.line(c?))
    }

    /// Sort Cost and the Unused filter, over an Installed list.
    pub(super) fn render_cost_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !matches!(self.kind, Kind::Servers | Kind::Plugins | Kind::Skills) {
            return None;
        }
        let days = self.cs.get().map(|c| c.days);
        let mut sort = ui::segmented();
        for (i, (by_cost, label)) in [(false, "Default"), (true, "Cost")].into_iter().enumerate() {
            sort = sort.child(
                ui::segment(
                    ("ext-cost-sort", i),
                    None,
                    label,
                    self.cs.by_cost == by_cost,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.cs.by_cost = by_cost;
                    cx.notify();
                })),
            );
        }
        let unused = self.cs.unused;
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(crate::ui::sp(8.))
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child("Sort"),
                )
                .child(sort)
                .child(
                    ui::chip("ext-cost-unused", "Unused", unused)
                        .tooltip(ui::tip_text(match days {
                            Some(d) => format!("Only what no Claude Code session used in {d} days"),
                            None => "Only what no Claude Code session used lately".to_string(),
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cs.unused = !unused;
                            cx.notify();
                        })),
                )
                .child(div().flex_1())
                .when(self.cs.costs.loading() && days.is_none(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(ui::spinner(12., theme::text_faint()))
                            .child("Reading Claude Code's sessions…"),
                    )
                })
                .when_some(days, |d, days| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(format!(
                                "Token costs from the last {days} days of Claude Code"
                            )),
                    )
                }),
        )
    }

    /// The cost line and Turn off, in an item's details. Nothing when the
    /// report does not have it; no Turn off when nothing can change or
    /// `off` says it is off already.
    pub(super) fn render_cost(
        &self,
        c: Option<&ItemCost>,
        off: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let c = c?;
        let line = self.cost_text(Some(c))?;
        let key = format!("{:?}:{}", c.kind, c.name);
        let id = |s: &str| SharedString::from(format!("ext-cost-{s}-{key}"));
        let can = !off && c.fix != CostFix::None && self.cwd.is_some();
        let busy = self.cs.busy.as_ref() == Some(&key);
        let confirming = self
            .cs
            .confirm
            .as_ref()
            .filter(|(k, _)| k == &key)
            .map(|(_, r)| *r);
        // A server in this project and a skill wait for what they reach.
        let waits = confirming.is_some_and(|r| needs_scope(c, r));
        let scope = self.cs.scope.as_ref().filter(|_| confirming.is_some());
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(8.));
        if busy {
            actions = actions.child(busy_line("Turning it off…"));
        } else if let Some(reach) = confirming {
            let item = c.clone();
            let ready = self.cs.busy.is_none() && (!waits || scope.is_some()) && can_go(scope);
            actions = actions
                .child(
                    ui::button(id("yes"), "Turn off", ButtonKind::Danger, ready).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.turn_off(item.clone(), reach, cx)
                        }),
                    ),
                )
                .child(
                    ui::button(id("no"), "Cancel", ButtonKind::Ghost, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            cx.stop_propagation();
                            this.cs.clear_confirm();
                            cx.notify();
                        },
                    )),
                );
        } else if can {
            let reaches: &[(Reach, &str)] = match c.fix {
                CostFix::ServerOff { .. } => &[
                    (Reach::Folder, "In this project"),
                    (Reach::Everywhere, "Everywhere"),
                ],
                _ => &[(Reach::Folder, "Turn off")],
            };
            if matches!(c.fix, CostFix::ServerOff { .. }) {
                actions = actions.child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child("Turn off"),
                );
            }
            for (i, (reach, label)) in reaches.iter().copied().enumerate() {
                let item = c.clone();
                actions = actions.child(
                    ui::button(id(&i.to_string()), label, ButtonKind::Outline, true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.ask_turn_off(&item, reach, cx);
                        }),
                    ),
                );
            }
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .child(ui::overline("Context"))
                .child(
                    div()
                        .ty(Type::Body)
                        .text_color(theme::text_muted())
                        .child(line),
                )
                .when_some(confirming, |d, reach| {
                    d.child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text())
                            .child(confirm_text(c, reach, scope)),
                    )
                })
                .when(waits && scope.is_none(), |d| {
                    d.child(busy_line("Finding what it reaches…"))
                })
                .when(busy || confirming.is_some() || can, |d| d.child(actions)),
        )
    }

    /// Opens the confirm for turning `c` off at `reach`. A server's "In
    /// this project" first finds the project, and a skill where it lives,
    /// off the main thread, so the confirm can say what it reaches.
    pub(super) fn ask_turn_off(&mut self, c: &ItemCost, reach: Reach, cx: &mut Context<Self>) {
        let key = format!("{:?}:{}", c.kind, c.name);
        self.cs.confirm = Some((key.clone(), reach));
        self.cs.scope = None;
        cx.notify();
        if !needs_scope(c, reach) {
            return;
        }
        let (Some(cwd), Some(costs)) = (self.cwd.clone(), self.cs.get()) else {
            return;
        };
        let projects = costs.projects_of(c);
        let skills = match &c.fix {
            CostFix::SkillsOff { names } => Some(names.clone()),
            _ => None,
        };
        cx.spawn(async move |this, cx| {
            let dir = cwd.clone();
            let scope = cx
                .background_spawn(crate::guard::task(async move {
                    Some(match skills {
                        Some(names) => Scope::Skill(skill_scope(&names, &dir)),
                        None => Scope::Project(project_for(&dir, projects)),
                    })
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                // Still the same confirm, in the same folder.
                let same = this.cs.confirm.as_ref() == Some(&(key, reach));
                if same && this.cwd.as_ref() == Some(&cwd) {
                    // None: it panicked. The plain wording and fix still work.
                    this.cs.scope = Some(scope.unwrap_or(Scope::Project(Project {
                        name: "this project".into(),
                        root: cwd,
                        also: Vec::new(),
                    })));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn turn_off(&mut self, c: ItemCost, reach: Reach, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        if self.cs.busy.is_some() {
            return;
        }
        // A server in this project: the project the confirm named.
        let project = match &self.cs.scope {
            Some(Scope::Project(p)) if reach == Reach::Folder && is_server(&c) => Some(p.clone()),
            _ if needs_scope(&c, reach) && self.cs.scope.is_none() => return,
            _ => None,
        };
        let key = format!("{:?}:{}", c.kind, c.name);
        self.cs.busy = Some(key);
        self.cs.clear_confirm();
        self.error = None;
        let fix = c.fix.clone();
        let what = what(&c);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    match project {
                        Some(p) => context_fix::apply_with(&fix, &p.root, Reach::Folder, &p.also),
                        None => context_fix::apply(&fix, &cwd, reach),
                    }
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cs.busy = None;
                match result {
                    Ok(record) => {
                        this.notice = None;
                        this.cs.done = Some(Done {
                            record: record.id,
                            what,
                        });
                        this.load_claude(cx);
                    }
                    // Core's errors name the file and what to do instead.
                    Err(e) => this.error = Some(format!("{e:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn undo_fix(&mut self, cx: &mut Context<Self>) {
        let Some(done) = &self.cs.done else { return };
        if self.cs.busy.is_some() {
            return;
        }
        let record = done.record.clone();
        let what = done.what.clone();
        self.cs.busy = Some(format!("undo:{record}"));
        self.error = None;
        cx.spawn(async move |this, cx| {
            let id = record.clone();
            let result = cx
                .background_spawn(crate::guard::task(async move { context_fix::undo(&id) }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cs.busy = None;
                match result {
                    Ok(()) => {
                        this.cs.done = None;
                        this.notice = Some(format!("Turned {what} back on.").into());
                        this.load_claude(cx);
                    }
                    Err(e) => this.error = Some(format!("Could not undo: {e:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What the last Turn off did, and its Undo.
    pub(super) fn render_undo(&self, cx: &mut Context<Self>) -> Option<Div> {
        let done = self.cs.done.as_ref()?;
        let busy = self
            .cs
            .busy
            .as_ref()
            .is_some_and(|b| b == &format!("undo:{}", done.record));
        let tone = Tone::Success;
        Some(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(12.))
                .px(crate::ui::sp(12.))
                .py(crate::ui::sp(6.))
                .rounded(crate::ui::rad(ui::RADIUS))
                .bg(tone.color().opacity(0.1))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ty(Type::Body)
                        .text_color(tone.color())
                        .child(format!(
                            "Turned off {}. New sessions of Claude Code no longer load it.",
                            done.what
                        )),
                )
                .child(if busy {
                    ui::spinner(14., theme::text_faint()).into_any_element()
                } else {
                    ui::button("ext-cost-undo", "Undo", ButtonKind::Ghost, true)
                        .on_click(cx.listener(|this, _, _, cx| this.undo_fix(cx)))
                        .into_any_element()
                })
                .child(
                    ui::icon_button("ext-cost-undo-close", "cancel01", 12., "Dismiss").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.cs.done = None;
                            cx.notify();
                        }),
                    ),
                ),
        )
    }

    /// A key that changes when the Undo row comes or goes.
    pub(super) fn undo_key(&self) -> Option<&str> {
        self.cs.done.as_ref().map(|d| d.record.as_str())
    }
}

fn is_server(c: &ItemCost) -> bool {
    matches!(c.fix, CostFix::ServerOff { .. })
}

/// Whether the confirm for turning `c` off at `reach` waits for its scope.
fn needs_scope(c: &ItemCost, reach: Reach) -> bool {
    match c.fix {
        CostFix::ServerOff { .. } => reach == Reach::Folder,
        CostFix::SkillsOff { .. } => true,
        _ => false,
    }
}

/// Where the skills of a fix live: yours when any is (it reaches every
/// project), else the first one's. Blocking, but only reads folders.
fn skill_scope(names: &[String], cwd: &Path) -> SkillScope {
    let scopes: Vec<SkillScope> = context_fix::skill_scopes(names, cwd)
        .into_iter()
        .map(|(_, s)| s)
        .collect();
    if scopes.contains(&SkillScope::User) {
        SkillScope::User
    } else {
        scopes.first().copied().unwrap_or(SkillScope::Unknown)
    }
}

fn busy_line(text: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .ty(Type::Body)
        .text_color(theme::text_subtle())
        .child(ui::spinner(14., theme::text_faint()))
        .child(text.to_string())
}

/// Puts the largest first when sorting by cost, and keeps only what no
/// session used under Unused. `cost` finds each row's.
pub(super) fn arrange<T>(
    rows: &mut Vec<T>,
    by_cost: bool,
    unused: bool,
    cost: impl Fn(&T) -> Option<u64>,
    used: impl Fn(&T) -> bool,
) {
    if unused {
        rows.retain(|r| cost(r).is_some() && !used(r));
    }
    if by_cost {
        // Stable: rows with the same cost, and those without one, keep their order.
        rows.sort_by_key(|r| std::cmp::Reverse(cost(r).unwrap_or(0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: CostKind, name: &str, tokens: u64, last_used: Option<u64>) -> ItemCost {
        ItemCost {
            kind,
            name: name.into(),
            plugin: None,
            tokens_a_message: tokens,
            sessions_loaded: 3,
            last_used,
            fix: CostFix::None,
            projects: Vec::new(),
        }
    }

    #[test]
    fn the_line_says_tokens_and_the_last_use() {
        let now = 100 * DAY;
        let c = item(CostKind::Skill, "a", 22_000, None);
        assert_eq!(
            cost_line(&c, 14, now),
            "~22k tokens a message · not used in 14 days"
        );
        let c = item(CostKind::Skill, "a", 1_500, Some(now - 3 * DAY - 5));
        assert_eq!(
            cost_line(&c, 30, now),
            "~1.5k tokens a message · used 3 days ago"
        );
        let c = item(CostKind::Skill, "a", 900, Some(now - 60));
        assert_eq!(cost_line(&c, 30, now), "~900 tokens a message · used today");
        let c = item(CostKind::Skill, "a", 900, Some(now - DAY - 60));
        assert_eq!(
            cost_line(&c, 30, now),
            "~900 tokens a message · used yesterday"
        );
    }

    #[test]
    fn items_are_found_by_the_marketplaces_names() {
        let now = 40 * DAY;
        let costs = Costs::new(
            vec![
                item(CostKind::Plugin, "posthog@official", 5_000, None),
                item(CostKind::Plugin, "linear", 3_000, None),
                item(CostKind::Server, "plugin:linear:linear", 3_000, Some(now)),
                item(CostKind::Skill, "ship-pr", 0, None),
            ],
            now - 30 * DAY,
            now,
        );
        assert_eq!(costs.days, 30);
        assert!(costs.plugin("posthog@official").is_some());
        // A plugin the report knew only by its short name.
        assert!(costs.plugin("linear@official").is_some());
        assert!(costs.server("plugin:linear:linear").is_some());
        assert!(costs.server("linear").is_none());
        // Nothing to say about an item that adds nothing.
        assert!(costs.skill("ship-pr").is_none());
        assert!(Costs::unused(costs.plugin("posthog@official")));
        assert!(!Costs::unused(costs.server("plugin:linear:linear")));
        assert!(!Costs::unused(None));
    }

    #[test]
    fn cost_sorts_largest_first_and_unused_keeps_the_unused() {
        let rows = vec![
            ("a", Some(10), true),
            ("b", None, false),
            ("c", Some(30), false),
            ("d", Some(20), false),
        ];
        let mut by = rows.clone();
        arrange(&mut by, true, false, |r| r.1, |r| r.2);
        assert_eq!(
            by.iter().map(|r| r.0).collect::<Vec<_>>(),
            ["c", "d", "a", "b"]
        );
        let mut unused = rows.clone();
        arrange(&mut unused, false, true, |r| r.1, |r| r.2);
        assert_eq!(unused.iter().map(|r| r.0).collect::<Vec<_>>(), ["c", "d"]);
    }

    #[test]
    fn the_confirm_says_what_happens_and_that_it_undoes() {
        let mut c = item(CostKind::Server, "plugin:linear:linear", 3_000, None);
        c.fix = CostFix::ServerOff {
            name: c.name.clone(),
            plugin: Some("linear@official".into()),
        };
        let everywhere = confirm_text(&c, Reach::Everywhere, None);
        assert!(
            everywhere.contains("turns the linear plugin off"),
            "{everywhere}"
        );
        assert!(everywhere.ends_with("You can undo it."));
        let project = Scope::Project(Project {
            root: "/r/arakun".into(),
            also: Vec::new(),
            name: "arakun".into(),
        });
        let here = confirm_text(&c, Reach::Folder, Some(&project));
        assert!(
            here.contains("in arakun (and all its environments)"),
            "{here}"
        );
        let mut skill = item(CostKind::Skill, "ship-pr", 3_000, None);
        skill.fix = CostFix::SkillsOff {
            names: vec!["ship-pr".into()],
        };
        let mine = confirm_text(&skill, Reach::Folder, Some(&Scope::Skill(SkillScope::User)));
        assert!(mine.contains("turns off in every project"), "{mine}");
        let plugin = Some(Scope::Skill(SkillScope::Plugin));
        assert!(
            confirm_text(&skill, Reach::Folder, plugin.as_ref())
                .contains("only turning the plugin off")
        );
        assert!(!can_go(plugin.as_ref()));
        assert!(can_go(Some(&Scope::Skill(SkillScope::Project))));
    }

    #[test]
    fn the_project_is_the_one_the_folder_is_in() {
        let root = std::env::temp_dir().join(format!("arakun-cost-{}", std::process::id()));
        let (a, b, elsewhere) = (root.join("a"), root.join("b"), root.join("c"));
        let session = root.join("a-env");
        for d in [&a.join("src"), &b, &elsewhere, &session] {
            std::fs::create_dir_all(d).unwrap();
        }
        let projects = vec![
            (b.clone(), vec![b.clone()]),
            (a.clone(), vec![a.clone(), session.clone()]),
        ];
        // Under a project's root.
        let p = project_for(&a.join("src"), projects.clone());
        assert_eq!(p.root, a);
        assert_eq!(p.also, [a.clone(), session.clone()]);
        // A folder a session of it ran in, outside its root.
        let p = project_for(&session, projects.clone());
        assert_eq!((p.root.as_path(), p.name.as_str()), (a.as_path(), "a"));
        // A repository inside another is its own project, whatever the order.
        let inner = a.join("src");
        let nested = vec![
            (a.clone(), vec![a.clone()]),
            (inner.clone(), vec![inner.clone()]),
        ];
        assert_eq!(project_for(&inner, nested).root, inner);
        // None of them: the folder alone.
        let p = project_for(&elsewhere, projects);
        assert_eq!(
            (p.root.as_path(), p.name.as_str()),
            (elsewhere.as_path(), "c")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
