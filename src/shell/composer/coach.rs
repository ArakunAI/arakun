//! Where a session's context goes, from the composer's "N% context": a
//! dialog with its setup by kind, the tool results that filled it, and its
//! findings, each with a fix that can be undone. Claude Code sessions only,
//! as only their transcripts are read (`usage_where::session_report`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::*;
use crate::agent::context_fix::{self, Fix, FixRecord, Reach, SkillScope};
use crate::ui::{Tint, Type};
use crate::usage_where::{Finding, Kind, SessionReport, count};

/// Past this share of the window the context gets the attention color and
/// a new session is offered: each message sends all of it again.
const ATTENTION_PERCENT: u64 = 50;

/// Setup items named under each kind.
const TOP_ITEMS: usize = 3;
/// Tool results listed.
const TOP_TOOLS: usize = 6;
/// From this window width the dialog sets its two lists side by side.
const TWO_COLUMNS_FROM: f32 = 920.;
const WIDE: f32 = 820.;
const NARROW: f32 = 520.;

pub(in crate::shell) fn past_half(percent: u64) -> bool {
    percent > ATTENTION_PERCENT
}

/// Only Claude Code's transcripts are read, and only on this computer.
pub(in crate::shell) fn has_detail(agent: AgentKind, remote: bool, session: Option<&str>) -> bool {
    agent == AgentKind::Claude && !remote && session.is_some()
}

/// What was read for one session: its report, if its transcript is here,
/// and the fixes applied and not undone.
#[derive(Clone)]
struct Read {
    report: Option<Arc<SessionReport>>,
    applied: Vec<FixRecord>,
    /// Reading it failed, so the dialog stops saying it is reading.
    failed: bool,
    /// The main checkout of the session's repository, or its folder outside
    /// one: where its server fixes apply, for the whole project.
    root: Option<PathBuf>,
    /// When it was last changed, on `Coach::clock`: when its read started,
    /// or when a fix in it was applied or undone. An older read never
    /// replaces it.
    stamp: u64,
    /// Where the skills of each skills finding live, by finding.
    scopes: HashMap<usize, Vec<(String, SkillScope)>>,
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
/// project, from its main checkout (Claude Code's project, which its
/// environments share) with the session's own folder too; the rest where
/// the session ran.
fn fix_folders(fix: &Fix, cwd: &Path, root: Option<&Path>) -> (PathBuf, Vec<PathBuf>) {
    match fix {
        Fix::ServerOff { .. } => (root.unwrap_or(cwd).to_path_buf(), vec![cwd.to_path_buf()]),
        _ => (cwd.to_path_buf(), Vec::new()),
    }
}

/// What turning these skills off reaches: "2 are yours and turn off in every
/// project; 1 only here; plugin skills: turn the plugin off".
fn scope_note(scopes: &[(String, SkillScope)]) -> Option<String> {
    let n = |want: SkillScope| scopes.iter().filter(|(_, s)| *s == want).count();
    let (user, project, plugin, unknown) = (
        n(SkillScope::User),
        n(SkillScope::Project),
        n(SkillScope::Plugin),
        n(SkillScope::Unknown),
    );
    let mut parts = Vec::new();
    if user > 0 {
        parts.push(if user == 1 {
            "1 is yours and turns off in every project".to_string()
        } else {
            format!("{user} are yours and turn off in every project")
        });
    }
    if project > 0 {
        parts.push(format!("{project} only here"));
    }
    if plugin > 0 {
        parts.push("plugin skills: turn the plugin off".to_string());
    }
    if unknown > 0 {
        parts.push(format!("{unknown} can't be turned off here"));
    }
    let note = parts.join("; ");
    (!note.is_empty()).then(|| {
        let mut c = note.chars();
        c.next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
            + "."
    })
}

/// The reports read so far, by Claude Code session id. The shell keeps them
/// across dialogs, so one opened again shows the last report at once while
/// it is read again; `session_report` only reads a changed transcript.
#[derive(Default)]
pub(in crate::shell) struct Coach {
    reads: Rc<RefCell<HashMap<String, Read>>>,
    clock: Rc<Cell<u64>>,
}

/// The next tick of `clock`.
fn tick(clock: &Cell<u64>) -> u64 {
    let n = clock.get() + 1;
    clock.set(n);
    n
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
        Fix::ServerOff { .. } => "Turn server off in this project".into(),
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

/// The largest items of one kind, name and tokens. Hooks are one item,
/// already named by their line.
fn top_items(report: &SessionReport, kind: &Kind, home: &Path) -> Vec<(String, u64)> {
    if *kind == Kind::Hook {
        return Vec::new();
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
            (name, s.tokens)
        })
        .collect()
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

/// Figures that line up in a column.
fn tabular(d: gpui::Div) -> gpui::Div {
    d.font_features(gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
}

/// A name and its number, the number right-aligned.
fn row(name: impl Into<SharedString>, value: impl Into<SharedString>, strong: bool) -> gpui::Div {
    let (t, color) = if strong {
        (Type::Body, theme::text())
    } else {
        (Type::Caption, theme::text_muted())
    };
    div()
        .flex()
        .items_baseline()
        .gap(crate::ui::sp(12.))
        .child(ui::text(t, color, name).flex_1().min_w_0().truncate())
        .child(tabular(ui::text(t, color, value)).flex_none())
}

/// A column's heading with its total on the right.
fn section_head(title: &'static str, total: Option<String>) -> gpui::Div {
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(crate::ui::sp(12.))
        .pb(crate::ui::sp(4.))
        .child(ui::text(Type::Heading, theme::text(), title))
        .when_some(total, |d, t| {
            d.child(tabular(ui::text(Type::Label, theme::text_muted(), t)))
        })
}

/// A column of the dialog: a quiet card.
fn card() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .p(crate::ui::sp(16.))
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::fill_raised())
}

/// What the dialog asks of the shell.
pub(in crate::shell) enum ContextEvent {
    Dismissed,
    NewSession,
}

/// Where one session's context goes.
pub(in crate::shell) struct ContextDialog {
    focus: FocusHandle,
    /// Claude Code's id for the session.
    session: String,
    /// The live session, for its title and what it reports.
    thread: Entity<crate::agent::Thread>,
    reads: Rc<RefCell<HashMap<String, Read>>>,
    clock: Rc<Cell<u64>>,
    loading: bool,
    /// The finding whose fix waits for its second click.
    confirm: Option<usize>,
    /// The finding whose fix is being applied or undone.
    working: Option<usize>,
    /// Why the last fix or undo failed, under its finding.
    error: Option<(usize, SharedString)>,
    _thread: Subscription,
}

impl EventEmitter<ContextEvent> for ContextDialog {}

impl Focusable for ContextDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ContextDialog {
    fn new(
        session: String,
        thread: Entity<crate::agent::Thread>,
        coach: &Coach,
        cx: &mut Context<Self>,
    ) -> Self {
        // What the session reports (its context, its title) shows as it changes.
        let sub = cx.observe(&thread, |_, _, cx| cx.notify());
        let mut d = Self {
            focus: cx.focus_handle(),
            session,
            thread,
            reads: coach.reads.clone(),
            clock: coach.clock.clone(),
            loading: false,
            confirm: None,
            working: None,
            error: None,
            _thread: sub,
        };
        d.read_report(cx);
        d
    }

    fn read(&self) -> Option<Read> {
        self.reads.borrow().get(&self.session).cloned()
    }

    /// Reads the report off the main thread, behind what was read before.
    fn read_report(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let started = tick(&self.clock);
        let id = self.session.clone();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        let report = crate::usage_where::session_report(&id).map(Arc::new);
                        let root = report.as_ref().and_then(|r| repo_root(&r.cwd));
                        let scopes = report
                            .as_ref()
                            .map(|r| {
                                r.findings
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(i, f)| match &f.fix {
                                        Fix::SkillsOff { names } => {
                                            Some((i, context_fix::skill_scopes(names, &r.cwd)))
                                        }
                                        _ => None,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(Read {
                            report,
                            applied: context_fix::applied(),
                            failed: false,
                            root,
                            stamp: started,
                            scopes,
                        })
                    },
                    |_| None,
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                let mut reads = this.reads.borrow_mut();
                match read {
                    // A read that started before the last change is stale.
                    Some(read) => {
                        if reads
                            .get(&this.session)
                            .is_none_or(|r| r.stamp < read.stamp)
                        {
                            reads.insert(this.session.clone(), read);
                        }
                    }
                    // What was read before stays; with nothing, say it failed.
                    None => {
                        reads.entry(this.session.clone()).or_insert(Read {
                            report: None,
                            applied: Vec::new(),
                            failed: true,
                            root: None,
                            stamp: started,
                            scopes: HashMap::new(),
                        });
                    }
                }
                drop(reads);
                cx.notify();
            });
        })
        .detach();
    }

    /// The first click on a fix asks again; the second applies it off the
    /// main thread.
    fn fix(&mut self, finding: usize, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        if self.confirm != Some(finding) {
            self.confirm = Some(finding);
            self.error = None;
            cx.notify();
            return;
        }
        let Some(read) = self.read() else {
            return;
        };
        let Some(report) = read.report.clone() else {
            return;
        };
        let Some(f) = report.findings.get(finding) else {
            return;
        };
        let fix = f.fix.clone();
        let (folder, also) = fix_folders(&fix, &report.cwd, read.root.as_deref());
        self.confirm = None;
        self.working = Some(finding);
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
                this.working = None;
                match done {
                    Ok(record) => {
                        if let Some(read) = this.reads.borrow_mut().get_mut(&this.session) {
                            read.applied.insert(0, record);
                            read.stamp = tick(&this.clock);
                        }
                    }
                    Err(e) => this.error = Some((finding, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Undoes an applied fix off the main thread.
    fn undo(&mut self, finding: usize, record: String, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        self.confirm = None;
        self.error = None;
        self.working = Some(finding);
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
                this.working = None;
                match done {
                    Ok(()) => {
                        if let Some(read) = this.reads.borrow_mut().get_mut(&this.session) {
                            read.applied.retain(|r| r.id != record);
                            read.stamp = tick(&this.clock);
                        }
                    }
                    Err(e) => this.error = Some((finding, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_finding(
        &self,
        i: usize,
        f: &Finding,
        record: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let working = self.working == Some(i);
        let busy = self.working.is_some();
        let action = fix_label(&f.fix).map(|label| {
            let actions = div().flex().items_center().gap(crate::ui::sp(8.));
            match record {
                Some(id) => actions
                    .child(ui::text(
                        Type::Caption,
                        theme::success().into(),
                        "Turned off",
                    ))
                    .child(
                        ui::button(
                            ("context-undo", i),
                            if working { "Undoing…" } else { "Undo" },
                            ui::ButtonKind::Outline,
                            !busy,
                        )
                        .when(!busy, |d| {
                            d.on_click(
                                cx.listener(move |this, _, _, cx| this.undo(i, id.clone(), cx)),
                            )
                        }),
                    ),
                None if self.confirm == Some(i) => actions
                    .child(
                        ui::button(
                            ("context-confirm", i),
                            format!("Confirm: {}", label.to_lowercase()),
                            ui::ButtonKind::Danger,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.fix(i, cx))),
                    )
                    .child(
                        ui::button(("context-cancel", i), "Cancel", ui::ButtonKind::Ghost, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm = None;
                                cx.notify();
                            })),
                    ),
                None => actions.child(
                    ui::button(
                        ("context-fix", i),
                        if working {
                            "Applying…".to_string()
                        } else {
                            label
                        },
                        ui::ButtonKind::Outline,
                        !busy,
                    )
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| this.fix(i, cx)))
                    }),
                ),
            }
        });
        let scope = self
            .read()
            .and_then(|r| r.scopes.get(&i).and_then(|s| scope_note(s)));
        let error = self
            .error
            .as_ref()
            .filter(|(at, _)| *at == i)
            .map(|(_, e)| e.clone());
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(6.))
            .p(crate::ui::sp(14.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(crate::ui::sp(12.))
                    .child(ui::text(Type::Label, theme::text(), f.title.clone()).flex_1())
                    .child(tabular(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        format!("{} tokens", count(f.tokens)),
                    ))),
            )
            .child(ui::text(
                Type::Caption,
                theme::text_muted(),
                f.suggestion.clone(),
            ))
            .when_some(scope, |d, note| {
                d.child(ui::text(Type::Caption, theme::text_subtle(), note))
            })
            .when_some(action, |d, a| d.child(div().pt(crate::ui::sp(4.)).child(a)))
            .when_some(error, |d, e| {
                d.child(ui::text(Type::Caption, theme::error().into(), e))
            })
    }
}

impl Render for ContextDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, usage) = {
            let t = self.thread.read(cx);
            (t.title(), t.usage().clone())
        };
        let read = self.read();
        let report = read.as_ref().and_then(|r| r.report.clone());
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
        let vw = window.viewport_size().width.as_f32();
        let wide = vw >= TWO_COLUMNS_FROM;

        // The number first, then where it goes.
        let mut summary = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(10.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(crate::ui::sp(8.))
                    .child(tabular(ui::text(Type::Display, theme::text(), count(used))))
                    .child(tabular(ui::text(
                        Type::Body,
                        theme::text_muted(),
                        format!("of {} · {percent}%", count(size)),
                    ))),
            )
            .child(ui::segment_bar(
                &[
                    (parts.setup as f32, blue),
                    (parts.messages as f32, messages),
                    (parts.tools as f32, violet),
                    (parts.free as f32, theme::fill_selected()),
                ],
                8.,
            ));
        if report.is_some() {
            summary = summary.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(crate::ui::sp(16.))
                    .child(ui::legend(format!("Setup {}", count(parts.setup)), blue))
                    .child(ui::legend(
                        format!("Messages {}", count(parts.messages)),
                        messages,
                    ))
                    .child(ui::legend(
                        format!("Tool results {}", count(parts.tools)),
                        violet,
                    ))
                    .child(ui::legend(
                        format!("Free {}", count(parts.free)),
                        theme::fill_selected(),
                    )),
            );
        }

        let mut body = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(crate::ui::sp(20.))
            .px(crate::ui::sp(20.))
            .pt(crate::ui::sp(16.))
            .pb(crate::ui::sp(20.));
        if past_half(percent) {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(12.))
                    .p(crate::ui::sp(12.))
                    .rounded(crate::ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::fill_hover())
                    .child(icon("alert-circle", 16.).text_color(theme::attention()))
                    .child(
                        ui::text(
                            Type::Body,
                            theme::text_muted(),
                            "Past half the window, every message sends all of this again. A new \
                             session starts with only the setup.",
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        ui::button(
                            "context-new-session",
                            "Start a new session",
                            ui::ButtonKind::Primary,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ContextEvent::NewSession))),
                    ),
            );
        }
        body = body.child(summary);

        match &report {
            None => {
                let why = if self.loading || read.is_none() {
                    "Reading this session's transcript…"
                } else if read.as_ref().is_some_and(|r| r.failed) {
                    "Could not read this session's transcript."
                } else {
                    "This session's transcript is not on this computer yet."
                };
                body = body.child(ui::text(Type::Body, theme::text_subtle(), why));
            }
            Some(report) => {
                let home = crate::platform::home();
                let mut loaded = card().child(section_head(
                    "Loaded with every message",
                    Some(count(setup)),
                ));
                for (kind, tokens) in [
                    (Kind::Skill, report.setup.skills),
                    (Kind::Server, report.setup.servers),
                    (Kind::File, report.setup.files),
                    (Kind::Hook, report.setup.hooks),
                ] {
                    if tokens == 0 {
                        continue;
                    }
                    loaded = loaded.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(2.))
                            .pt(crate::ui::sp(4.))
                            .child(row(kind_label(&kind), count(tokens), true))
                            .children(top_items(report, &kind, &home).into_iter().map(
                                |(name, tokens)| {
                                    row(name, count(tokens), false).pl(crate::ui::sp(12.))
                                },
                            )),
                    );
                }
                let mut filled = card().child(section_head(
                    "What filled this session",
                    (tools > 0).then(|| count(tools)),
                ));
                if report.tools.is_empty() {
                    filled = filled.child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        "No tool results yet.",
                    ));
                }
                for t in report.tools.iter().take(TOP_TOOLS) {
                    let calls = if t.calls == 1 {
                        "1 call".to_string()
                    } else {
                        format!("{} calls", t.calls)
                    };
                    filled = filled.child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(crate::ui::sp(12.))
                            .pt(crate::ui::sp(4.))
                            .child(
                                ui::text(Type::Body, theme::text(), t.tool.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(tabular(ui::text(
                                Type::Caption,
                                theme::text_subtle(),
                                calls,
                            )))
                            .child(
                                tabular(ui::text(Type::Body, theme::text(), count(t.tokens)))
                                    .w(px(48.))
                                    .flex_none()
                                    .flex()
                                    .justify_end(),
                            ),
                    );
                }
                body = body.child(
                    div()
                        .flex()
                        .when(!wide, |d| d.flex_col())
                        .items_start()
                        .gap(crate::ui::sp(16.))
                        .child(loaded.flex_1().min_w_0().when(!wide, |d| d.w_full()))
                        .child(filled.flex_1().min_w_0().when(!wide, |d| d.w_full())),
                );
                if !report.findings.is_empty() {
                    let applied = read.as_ref().map(|r| r.applied.clone()).unwrap_or_default();
                    let root = read.as_ref().and_then(|r| r.root.clone());
                    let mut fixes = div()
                        .flex()
                        .flex_col()
                        .gap(crate::ui::sp(10.))
                        .child(section_head("To fix", None));
                    for (i, f) in report.findings.iter().enumerate() {
                        let at = fix_folders(&f.fix, &report.cwd, root.as_deref()).0;
                        let record = applied
                            .iter()
                            .find(|r| r.fix == f.fix && r.cwd == at)
                            .map(|r| r.id.clone());
                        fixes = fixes.child(self.render_finding(i, f, record, cx));
                    }
                    body = body.child(fixes);
                }
            }
        }

        ui::modal_panel(
            "context-dialog",
            if wide { WIDE } else { NARROW.min(vw - 24.) },
            "Where this session's context goes",
        )
        .track_focus(&self.focus)
        .on_key_down(cx.listener(|_, ev: &gpui::KeyDownEvent, _, cx| {
            if ev.keystroke.key == "escape" {
                cx.emit(ContextEvent::Dismissed)
            }
        }))
        .child(
            ui::modal_header(
                title,
                Some("Where this session's context goes. Every number is an estimate.".into()),
                ui::close_button("context-dialog-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ContextEvent::Dismissed))),
            )
            .pb(crate::ui::sp(12.))
            .border_b_1()
            .border_color(theme::border_subtle()),
        )
        .child(
            div()
                .id("context-dialog-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
    }
}

impl Shell {
    /// Opens where the composer's session's context goes.
    pub(super) fn open_context_coach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.composer_thread() else {
            return;
        };
        let Some(session) = thread.read(cx).session_id().map(str::to_string) else {
            return;
        };
        self.menu = None;
        let dialog = cx.new(|cx| ContextDialog::new(session, thread, &self.coach, cx));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, ev: &ContextEvent, window, cx| match ev {
                ContextEvent::Dismissed => this.close_modal(window, cx),
                ContextEvent::NewSession => {
                    this.close_modal(window, cx);
                    window.dispatch_action(Box::new(NewSession), cx);
                }
            },
        );
        window.focus(&dialog.focus_handle(cx), cx);
        self.modal = Some((Modal::Context(dialog), sub));
        cx.notify();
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
            (root.to_path_buf(), vec![root.to_path_buf()])
        );
        assert_eq!(
            fix_folders(&server, env, None),
            (env.to_path_buf(), vec![env.to_path_buf()])
        );
        assert_eq!(
            fix_folders(&skills, env, Some(root)),
            (env.to_path_buf(), vec![])
        );
    }

    #[test]
    fn a_skills_card_says_how_far_each_skill_turns_off() {
        let of = |s: &[SkillScope]| -> Vec<(String, SkillScope)> {
            s.iter().map(|s| ("x".to_string(), *s)).collect()
        };
        use SkillScope::*;
        assert_eq!(
            scope_note(&of(&[User, User, Project, Plugin])).as_deref(),
            Some(
                "2 are yours and turn off in every project; 1 only here; plugin skills: turn \
                 the plugin off."
            )
        );
        assert_eq!(
            scope_note(&of(&[User])).as_deref(),
            Some("1 is yours and turns off in every project.")
        );
        assert_eq!(
            scope_note(&of(&[Unknown])).as_deref(),
            Some("1 can't be turned off here.")
        );
        assert_eq!(scope_note(&[]), None);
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
