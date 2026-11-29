//! Where a session's context goes, from the composer's "N% context": its
//! setup by kind, the tool results that filled it, and its findings, each
//! with a fix that can be undone. Claude Code sessions only, as only their
//! transcripts are read (`usage_where::session_report`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::*;
use crate::agent::context_fix::{self, Fix, FixRecord, Reach};
use crate::ui::{Tint, Type};
use crate::usage_where::{Kind, SessionReport, count};

/// Past this share of the window the context gets the attention color and
/// a new session is offered: each message sends all of it again.
const ATTENTION_PERCENT: u64 = 50;

/// Setup items named under each kind.
const TOP_ITEMS: usize = 3;
/// Tool results listed.
const TOP_TOOLS: usize = 5;

pub(in crate::shell) fn past_half(percent: u64) -> bool {
    percent > ATTENTION_PERCENT
}

/// Only Claude Code's transcripts are read, and only on this computer.
pub(in crate::shell) fn has_detail(agent: AgentKind, remote: bool, session: Option<&str>) -> bool {
    agent == AgentKind::Claude && !remote && session.is_some()
}

/// What was read for one session: its report, if its transcript is here,
/// and the fixes applied and not undone.
struct Read {
    report: Option<Arc<SessionReport>>,
    applied: Vec<FixRecord>,
    /// Reading it failed, so the panel stops saying it is reading.
    failed: bool,
    /// The main checkout of the session's repository, or its folder outside
    /// one: where its server fixes apply, for the whole project.
    root: Option<PathBuf>,
}

/// The main checkout of the repository `cwd` is in. Blocking: runs git.
fn repo_root(cwd: &Path) -> Option<PathBuf> {
    crate::git::worktrees(cwd)
        .ok()?
        .into_iter()
        .find(|w| w.is_main)
        .map(|w| w.path)
}

/// Where a fix applies and what else it covers: a server fix in the whole
/// project (its main checkout, with the session's own folder too, which may
/// be an environment or a subfolder); the rest where the session ran.
fn fix_folders(fix: &Fix, cwd: &Path, root: Option<&Path>) -> (PathBuf, Vec<PathBuf>) {
    match (fix, root) {
        (Fix::ServerOff { .. }, Some(root)) if root != cwd => {
            (root.to_path_buf(), vec![cwd.to_path_buf()])
        }
        _ => (cwd.to_path_buf(), Vec::new()),
    }
}

/// The shell's state for the popover. Reports are kept per Claude Code
/// session id and read again, off the main thread, each time it opens;
/// `session_report` only reads a transcript again when it changed.
#[derive(Default)]
pub(in crate::shell) struct Coach {
    reads: HashMap<String, Read>,
    /// Sessions whose report is being read.
    loading: HashSet<String>,
    /// The finding whose fix waits for its second click.
    confirm: Option<usize>,
    /// The finding whose fix is being applied or undone.
    working: Option<usize>,
    /// Why the last fix or undo failed, under its finding.
    error: Option<(usize, SharedString)>,
}

/// The context split into what the bar shows, in tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Split {
    setup: u64,
    messages: u64,
    tools: u64,
    free: u64,
}

/// `used` of `size` split into setup, tool results and the messages around
/// them. The report's numbers are estimates over the whole session, so each
/// is held to what is left of `used`.
fn split(used: u64, size: u64, setup: u64, tools: u64) -> Split {
    let setup = setup.min(used);
    let tools = tools.min(used - setup);
    Split {
        setup,
        messages: used - setup - tools,
        tools,
        free: size.saturating_sub(used),
    }
}

/// What a fix's button says.
fn fix_label(fix: &Fix) -> Option<String> {
    Some(match fix {
        Fix::PluginOff { .. } => "Turn plugin off".into(),
        Fix::ServerOff { .. } => "Turn server off here".into(),
        Fix::SkillsOff { names } if names.len() == 1 => "Turn skill off".into(),
        Fix::SkillsOff { names } => format!("Turn {} skills off", names.len()),
        Fix::None => return None,
    })
}

fn kind_label(kind: &Kind) -> &'static str {
    match kind {
        Kind::Skill => "Skills",
        Kind::Server => "MCP servers",
        Kind::File => "CLAUDE.md files",
        Kind::Hook => "Hooks",
    }
}

/// The largest items of one kind, as "name 1.2k · name 800". Hooks are
/// one item, already named by their line.
fn top_items(report: &SessionReport, kind: &Kind, home: &Path) -> String {
    if *kind == Kind::Hook {
        return String::new();
    }
    let mut items: Vec<_> = report.items.iter().filter(|s| &s.kind == kind).collect();
    items.sort_by_key(|s| std::cmp::Reverse(s.tokens));
    items
        .iter()
        .take(TOP_ITEMS)
        .map(|s| {
            let name = match kind {
                Kind::File => short_path(&s.name, &report.cwd, home),
                _ => s.name.clone(),
            };
            format!("{name} {}", count(s.tokens))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A CLAUDE.md's path from the session's folder, or from home with `~`.
fn short_path(path: &str, cwd: &Path, home: &Path) -> String {
    let p = Path::new(path);
    if let Ok(rest) = p.strip_prefix(cwd) {
        return rest.display().to_string();
    }
    match p.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.to_string(),
    }
}

fn line(label: impl Into<SharedString>, value: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(2.))
        .child(
            ui::text(Type::Label, theme::text(), label)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(ui::text(Type::Label, theme::text_muted(), value).flex_none())
}

fn note(content: impl Into<SharedString>) -> gpui::Div {
    ui::text(Type::Caption, theme::text_subtle(), content)
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(2.))
}

/// The popover's surface around its column.
fn wrap(body: gpui::Div) -> AnyElement {
    ui::menu_panel("context-coach", 340.)
        .role(gpui::Role::Dialog)
        .aria_label("Where this session's context goes")
        .min_h_0()
        .overflow_y_scroll()
        .child(body)
        .into_any_element()
}

impl Shell {
    /// The composer's session as the popover needs it: Claude Code's id for
    /// it and what it reported last.
    fn coach_target(&self, cx: &App) -> Option<(String, crate::agent::Usage)> {
        let thread = self.composer_thread()?;
        let t = thread.read(cx);
        Some((t.session_id()?.to_string(), t.usage().clone()))
    }

    /// Opens where this session's context goes from the composer's bar, and
    /// reads its report again behind what was read before.
    pub(super) fn open_context_coach(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.open_composer_menu(MenuTarget::Context, at, cx);
        self.coach.confirm = None;
        self.coach.error = None;
        if let Some((session, _)) = self.coach_target(cx) {
            self.read_context_report(session, cx);
        }
    }

    fn read_context_report(&mut self, session: String, cx: &mut Context<Self>) {
        if !self.coach.loading.insert(session.clone()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let id = session.clone();
            let read = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        let report = crate::usage_where::session_report(&id).map(Arc::new);
                        let root = report.as_ref().and_then(|r| repo_root(&r.cwd));
                        Some(Read {
                            report,
                            applied: context_fix::applied(),
                            failed: false,
                            root,
                        })
                    },
                    |_| None,
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.coach.loading.remove(&session);
                match read {
                    Some(read) => {
                        this.coach.reads.insert(session, read);
                    }
                    // What was read before stays; with nothing, say it failed.
                    None => {
                        this.coach.reads.entry(session).or_insert(Read {
                            report: None,
                            applied: Vec::new(),
                            failed: true,
                            root: None,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The first click on a fix asks again; the second applies it, in the
    /// session's folder, off the main thread.
    fn coach_fix(&mut self, finding: usize, cx: &mut Context<Self>) {
        if self.coach.working.is_some() {
            return;
        }
        if self.coach.confirm != Some(finding) {
            self.coach.confirm = Some(finding);
            self.coach.error = None;
            cx.notify();
            return;
        }
        let Some((session, _)) = self.coach_target(cx) else {
            return;
        };
        let Some(read) = self.coach.reads.get(&session) else {
            return;
        };
        let root = read.root.clone();
        let Some(report) = read.report.clone() else {
            return;
        };
        let Some(f) = report.findings.get(finding) else {
            return;
        };
        let fix = f.fix.clone();
        let (folder, also) = fix_folders(&fix, &report.cwd, root.as_deref());
        self.coach.confirm = None;
        self.coach.working = Some(finding);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        context_fix::apply_with(&fix, &folder, Reach::Folder, &also)
                            .map_err(|e| e.to_string())
                    },
                    |_| Err("Arakun hit an error.".to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.coach.working = None;
                match done {
                    Ok(record) => {
                        if let Some(read) = this.coach.reads.get_mut(&session) {
                            read.applied.insert(0, record);
                        }
                    }
                    Err(e) => {
                        this.coach.error =
                            Some((finding, format!("Could not apply it: {e}").into()))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Undoes an applied fix, off the main thread.
    fn coach_undo(&mut self, finding: usize, record: String, cx: &mut Context<Self>) {
        if self.coach.working.is_some() {
            return;
        }
        let Some((session, _)) = self.coach_target(cx) else {
            return;
        };
        self.coach.confirm = None;
        self.coach.error = None;
        self.coach.working = Some(finding);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let id = record.clone();
            let done = cx
                .background_spawn(crate::guard::task_or(
                    async move { context_fix::undo(&id).map_err(|e| e.to_string()) },
                    |_| Err("Arakun hit an error.".to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.coach.working = None;
                match done {
                    Ok(()) => {
                        if let Some(read) = this.coach.reads.get_mut(&session) {
                            read.applied.retain(|r| r.id != record);
                        }
                    }
                    Err(e) => {
                        this.coach.error = Some((finding, format!("Could not undo it: {e}").into()))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The popover: a bar of the context, setup by kind with its largest
    /// items, the largest tool results, the findings with their fixes and,
    /// past half the window, a new session.
    pub(in crate::shell) fn render_context_coach(&self, cx: &mut Context<Self>) -> AnyElement {
        let (session, usage) = self.coach_target(cx).unwrap_or_default();
        let read = self.coach.reads.get(&session);
        let report = read.and_then(|r| r.report.clone());
        let loading = self.coach.loading.contains(&session);
        let size = usage
            .context_size
            .or(report.as_ref().map(|r| r.window))
            .unwrap_or(0);
        let used = usage
            .context_used
            .or(report.as_ref().map(|r| r.peak))
            .unwrap_or(0);
        // From the numbers shown when the session reported none of its own.
        let percent = usage
            .context_percent()
            .unwrap_or_else(|| (used * 100).checked_div(size).unwrap_or(0));
        let (setup, tools) = report.as_ref().map_or((0, 0), |r| {
            (r.setup.total(), r.tools.iter().map(|t| t.tokens).sum())
        });
        let parts = split(used, size, setup, tools);
        let (blue, violet) = (Tint::Blue.color(), Tint::Violet.color());
        let messages = theme::text_faint();

        // Its own column that never shrinks, so the panel scrolls it whole
        // instead of squeezing its lines.
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(crate::ui::sp(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pr(crate::ui::sp(8.))
                    .child(ui::menu_heading("Context"))
                    .child(
                        ui::text(
                            Type::Caption,
                            if past_half(percent) {
                                theme::attention().into()
                            } else {
                                theme::text_muted()
                            },
                            format!("{} of {} · {percent}%", count(used), count(size)),
                        )
                        .pt(crate::ui::sp(3.)),
                    ),
            )
            .child(div().px(crate::ui::sp(8.)).child(ui::segment_bar(
                &[
                    (parts.setup as f32, blue),
                    (parts.messages as f32, messages),
                    (parts.tools as f32, violet),
                    (parts.free as f32, theme::fill_selected()),
                ],
                6.,
            )));
        if report.is_some() {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(crate::ui::sp(10.))
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(2.))
                    .child(ui::legend(format!("Setup {}", count(parts.setup)), blue))
                    .child(ui::legend(
                        format!("Messages {}", count(parts.messages)),
                        messages,
                    ))
                    .child(ui::legend(
                        format!("Tool results {}", count(parts.tools)),
                        violet,
                    )),
            );
        }
        if past_half(percent) {
            panel = panel
                .child(note(
                    "Past half the window, every message sends all of it again. A new session \
                     starts with only the setup.",
                ))
                .child(
                    div()
                        .flex()
                        .px(crate::ui::sp(8.))
                        .pb(crate::ui::sp(4.))
                        .child(
                            ui::button(
                                "context-coach-new",
                                "Start a new session",
                                ui::ButtonKind::Primary,
                                true,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.menu = None;
                                    window.dispatch_action(Box::new(NewSession), cx);
                                    cx.notify();
                                },
                            )),
                        ),
                );
        }
        let Some(report) = report else {
            let why = if loading || read.is_none() {
                "Reading this session's transcript…"
            } else if read.is_some_and(|r| r.failed) {
                "Could not read this session's transcript."
            } else {
                "This session's transcript is not on this computer yet."
            };
            return wrap(panel.child(note(why).pb(crate::ui::sp(4.))));
        };

        // Setup, by kind, with what is largest in each.
        let home = crate::platform::home();
        panel = panel.child(ui::menu_divider()).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pr(crate::ui::sp(8.))
                .child(ui::menu_heading("Setup, each message"))
                .child(
                    ui::text(Type::Caption, theme::text_muted(), count(setup))
                        .pt(crate::ui::sp(3.)),
                ),
        );
        for (kind, tokens) in [
            (Kind::Skill, report.setup.skills),
            (Kind::Server, report.setup.servers),
            (Kind::File, report.setup.files),
            (Kind::Hook, report.setup.hooks),
        ] {
            if tokens == 0 {
                continue;
            }
            let top = top_items(&report, &kind, &home);
            panel = panel
                .child(line(kind_label(&kind), count(tokens)))
                .when(!top.is_empty(), |d| d.child(note(top)));
        }

        if !report.tools.is_empty() {
            panel = panel
                .child(ui::menu_divider())
                .child(ui::menu_heading("Largest tool results"))
                .children(report.tools.iter().take(TOP_TOOLS).map(|t| {
                    let calls = if t.calls == 1 {
                        "1 call".to_string()
                    } else {
                        format!("{} calls", t.calls)
                    };
                    line(t.tool.clone(), format!("{} · {calls}", count(t.tokens)))
                }));
        }

        if !report.findings.is_empty() {
            panel = panel
                .child(ui::menu_divider())
                .child(ui::menu_heading("To fix"));
            let applied = read.map(|r| r.applied.as_slice()).unwrap_or_default();
            let root = read.and_then(|r| r.root.as_deref());
            for (i, f) in report.findings.iter().enumerate() {
                let record = applied
                    .iter()
                    .find(|r| r.fix == f.fix && fix_folders(&f.fix, &report.cwd, root).0 == r.cwd)
                    .map(|r| r.id.clone());
                panel = panel.child(self.render_coach_finding(i, f, record, cx));
            }
        }
        wrap(panel)
    }

    fn render_coach_finding(
        &self,
        i: usize,
        f: &crate::usage_where::Finding,
        record: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let working = self.coach.working == Some(i);
        let busy = self.coach.working.is_some();
        let action = fix_label(&f.fix).map(|label| {
            let row = div().flex().items_center().gap(crate::ui::sp(6.));
            match record {
                Some(id) => row.child(
                    ui::button(
                        ("context-coach-undo", i),
                        if working { "Undoing…" } else { "Undo" },
                        ui::ButtonKind::Outline,
                        !busy,
                    )
                    .when(!busy, |d| {
                        d.on_click(
                            cx.listener(move |this, _, _, cx| this.coach_undo(i, id.clone(), cx)),
                        )
                    }),
                ),
                None if self.coach.confirm == Some(i) => row
                    .child(
                        ui::button(
                            ("context-coach-confirm", i),
                            format!("Confirm: {}", label.to_lowercase()),
                            ui::ButtonKind::Danger,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.coach_fix(i, cx))),
                    )
                    .child(
                        ui::button(
                            ("context-coach-cancel", i),
                            "Cancel",
                            ui::ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.coach.confirm = None;
                            cx.notify();
                        })),
                    ),
                None => row.child(
                    ui::button(
                        ("context-coach-fix", i),
                        if working {
                            "Applying…".to_string()
                        } else {
                            label
                        },
                        ui::ButtonKind::Outline,
                        !busy,
                    )
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| this.coach_fix(i, cx)))
                    }),
                ),
            }
        });
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(3.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(4.))
            .child(ui::text(Type::Label, theme::text(), f.title.clone()))
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                f.suggestion.clone(),
            ))
            .when_some(action, |d, a| d.child(a))
            .when_some(
                self.coach
                    .error
                    .as_ref()
                    .filter(|(at, _)| *at == i)
                    .map(|(_, e)| e.clone()),
                |d, e| d.child(ui::text(Type::Caption, theme::error().into(), e)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_wants_attention_past_half_the_window() {
        assert!(!past_half(50));
        assert!(past_half(51));
    }

    #[test]
    fn only_claude_code_sessions_here_have_a_breakdown() {
        assert!(has_detail(AgentKind::Claude, false, Some("s")));
        assert!(!has_detail(AgentKind::Claude, true, Some("s")));
        assert!(!has_detail(AgentKind::Claude, false, None));
        assert!(!has_detail(AgentKind::Codex, false, Some("s")));
    }

    #[test]
    fn the_split_never_counts_more_than_is_used() {
        assert_eq!(
            split(100_000, 200_000, 20_000, 30_000),
            Split {
                setup: 20_000,
                messages: 50_000,
                tools: 30_000,
                free: 100_000,
            }
        );
        // Compacted: the session's tool results are more than its context holds now.
        assert_eq!(
            split(40_000, 200_000, 25_000, 90_000),
            Split {
                setup: 25_000,
                messages: 0,
                tools: 15_000,
                free: 160_000,
            }
        );
        assert_eq!(split(10, 5, 50, 0).free, 0);
    }

    #[test]
    fn instruction_files_are_named_from_the_session_folder_or_home() {
        let (cwd, home) = (Path::new("/w/app"), Path::new("/h"));
        assert_eq!(short_path("/w/app/CLAUDE.md", cwd, home), "CLAUDE.md");
        assert_eq!(
            short_path("/h/.claude/CLAUDE.md", cwd, home),
            "~/.claude/CLAUDE.md"
        );
        assert_eq!(short_path("/etc/CLAUDE.md", cwd, home), "/etc/CLAUDE.md");
    }

    #[test]
    fn a_server_fix_covers_the_whole_project_and_the_session_folder() {
        let server = Fix::ServerOff {
            name: "figma".into(),
            plugin: None,
        };
        let skills = Fix::SkillsOff {
            names: vec!["a".into()],
        };
        let (env, root) = (Path::new("/w/app-env"), Path::new("/w/app"));
        assert_eq!(
            fix_folders(&server, env, Some(root)),
            (root.to_path_buf(), vec![env.to_path_buf()])
        );
        assert_eq!(
            fix_folders(&server, root, Some(root)),
            (root.to_path_buf(), vec![])
        );
        assert_eq!(fix_folders(&server, env, None), (env.to_path_buf(), vec![]));
        assert_eq!(
            fix_folders(&skills, env, Some(root)),
            (env.to_path_buf(), vec![])
        );
    }

    #[test]
    fn each_fix_says_what_it_turns_off() {
        let skills = |n: usize| Fix::SkillsOff {
            names: (0..n).map(|i| format!("s{i}")).collect(),
        };
        assert_eq!(fix_label(&skills(1)).as_deref(), Some("Turn skill off"));
        assert_eq!(fix_label(&skills(3)).as_deref(), Some("Turn 3 skills off"));
        assert_eq!(fix_label(&Fix::None), None);
    }
}
