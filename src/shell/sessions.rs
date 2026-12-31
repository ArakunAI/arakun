//! Agent sessions: starting, reviving and retiring the ACP threads behind the
//! session tabs. An agent process only runs while its session is open in a tab
//! or still busy; everything else lives in its saved transcript.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, SharedString, WeakEntity, Window};

use super::Shell;
use crate::agent::catalog;
use crate::agent::{
    AgentKind, FailedAt, NativeSettings, Restored, Setting, SettingOption, Thread, ThreadEvent,
    ThreadStatus, ThreadView, ThreadViewEvent,
};
use crate::model::{self, LiveSession, Session, Status, Tab, TabKind};
use crate::model_default;
use crate::phone::notify::{self, Kind};
use crate::state;
use crate::t;

/// How long a session in an open tab keeps its agent off screen with nothing to do.
const IDLE_LIMIT: Duration = Duration::from_secs(15 * 60);

/// A session: its environment's path and its id.
pub(super) type SessionKey = (PathBuf, SharedString);

/// Sends an agent's error to crash reports with where it failed. The folder
/// check tells a deleted project apart from a broken agent.
fn report_agent_error(t: &Thread, at: FailedAt, msg: &str) -> Option<String> {
    use serde_json::Value;
    let mut props = vec![
        ("agent", Value::from(t.kind().id())),
        ("cwd_exists", t.cwd().is_dir().into()),
    ];
    if let Some(version) = t.agent_title().and_then(agent_version) {
        props.push(("agent_version", version.into()));
    }
    props.push(("stage", at.stage().into()));
    if let Some(code) = at.code() {
        props.push(("code", code.into()));
    }
    crate::telemetry::error("AgentError", msg, &props)
}

/// Sends `thread`'s failure if crash reports have not had it yet. `closing`
/// sends a disconnect that still waits for its exit, which a thread about to
/// shut down will never hear.
pub(super) fn report_failure(thread: &Entity<Thread>, closing: bool, cx: &mut App) {
    let Some(at) = thread.update(cx, |t, _| t.take_failure_report(closing)) else {
        return;
    };
    if let ThreadStatus::Error(msg) = thread.read(cx).status() {
        let event = report_agent_error(thread.read(cx), at, &msg);
        thread.update(cx, |t, _| t.set_error_event(event));
    }
}

impl Shell {
    /// Opens the error survey for `thread`'s failure, from the footer button
    /// of the session's view or of a subagent's.
    pub(super) fn tell_us(
        &mut self,
        thread: &Entity<Thread>,
        error_event: Option<String>,
        agent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The category, never the message: see `telemetry::error`.
        let category = match thread.read(cx).status() {
            ThreadStatus::Error(m) => Some(crate::telemetry::category(&m).to_string()),
            _ => None,
        };
        self.open_error_feedback(error_event, Some(agent), category, window, cx)
    }
}

/// The version at the end of an agent's title ("Factory Droid 0.240.1"), and
/// nothing else of it: the title is the agent's own text.
fn agent_version(title: &str) -> Option<&str> {
    let v = title.rsplit(' ').next()?.trim_start_matches('v');
    (v.starts_with(|c: char| c.is_ascii_digit())
        && v.len() <= 32
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c)))
    .then_some(v)
}

/// The session list's status; see [`Status::listed`].
fn listed_status(t: &Thread) -> Status {
    status_of(t).listed(t.in_background())
}

/// How the turn ended, when `ev` ends one: a turn that waits for the usage
/// limit to reset has not, until its wait is dropped.
fn turn_end(ev: &ThreadEvent, waiting: bool) -> Option<&str> {
    match ev {
        ThreadEvent::Finished { stop_reason } if !waiting => Some(stop_reason),
        ThreadEvent::LimitWaitDropped => Some("end_turn"),
        _ => None,
    }
}

/// The end and failure of a turn that waits for the usage limit are not news
/// yet: the desktop, the phone and Linear hear of the turn it continues.
fn quiet_while_waiting(ev: &ThreadEvent, waiting: bool) -> bool {
    waiting
        && matches!(
            ev,
            ThreadEvent::Finished { .. } | ThreadEvent::StatusChanged
        )
}

/// The agent's last words in `t`, handed to the sessions chained after it.
pub(super) fn last_reply(t: &Thread) -> String {
    t.entries()
        .iter()
        .rev()
        .find_map(|e| match &**e {
            crate::agent::Entry::Agent { text } if !text.trim().is_empty() => {
                Some(text.trim().to_string())
            }
            _ => None,
        })
        .unwrap_or_default()
}

pub fn status_of(t: &Thread) -> Status {
    match t.status() {
        ThreadStatus::NeedsInput => Status::NeedsInput,
        // Waits for the user to agree to install its adapter, not broken.
        ThreadStatus::Error(_) if t.needs_install().is_some() => Status::NeedsInput,
        ThreadStatus::Working | ThreadStatus::Connecting if t.is_busy() => Status::Working,
        ThreadStatus::Working => Status::Working,
        _ if t.is_starting() => Status::Working,
        ThreadStatus::Error(_) => Status::Error,
        ThreadStatus::Connecting | ThreadStatus::Idle => Status::Idle,
    }
}

/// The saved transcript at `path`, ready to show; `None` when the session has none yet.
pub(super) fn read_restored(path: &Path) -> anyhow::Result<Option<Restored>> {
    if !path.exists() {
        return Ok(None);
    }
    Thread::read_restored(path).map(Some)
}

fn new_session_id() -> SharedString {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{millis:x}-{n}").into()
}

/// A first prompt waiting for the worktree it will start in.
#[derive(Clone)]
pub(super) struct QueuedPrompt {
    text: String,
    /// Where it was written: what it mentions is found there.
    from: PathBuf,
    /// The blank New session tab it was written in: the session's own tab
    /// takes its place once the worktree is made.
    tab: Option<u64>,
    agent: AgentKind,
    focus: Option<crate::agent::Focus>,
    /// Swarm was on in the composer: the session it starts leads one.
    captain: bool,
    draft_settings: Vec<(Setting, String)>,
    claude_settings: Vec<(Setting, String)>,
    opencode_settings: Vec<(Setting, String)>,
    codex_settings: Vec<(Setting, String)>,
    devin_settings: Vec<(Setting, String)>,
    cursor_settings: Vec<(Setting, String)>,
    antigravity_settings: Vec<(Setting, String)>,
    workers_ai_settings: Vec<(Setting, String)>,
}

impl QueuedPrompt {
    /// Where it was written.
    pub(super) fn from(&self) -> &Path {
        &self.from
    }

    pub(super) fn set_from(&mut self, from: PathBuf) {
        self.from = from;
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn set_text(&mut self, text: String) {
        self.text = text;
    }

    pub(super) fn agent(&self) -> AgentKind {
        self.agent
    }

    pub(super) fn tab(&self) -> Option<u64> {
        self.tab
    }

    /// What was picked for the session it starts.
    fn picks(&self) -> &[(Setting, String)] {
        match self.agent {
            AgentKind::Droid => &self.draft_settings,
            AgentKind::Claude => &self.claude_settings,
            AgentKind::OpenCode => &self.opencode_settings,
            AgentKind::Codex => &self.codex_settings,
            AgentKind::Devin => &self.devin_settings,
            AgentKind::GrokBuild => &self.cursor_settings,
            AgentKind::Antigravity => &self.antigravity_settings,
            AgentKind::WorkersAi => &self.workers_ai_settings,
            AgentKind::Registry(_) | AgentKind::Unknown(_) => &[],
        }
    }

    /// Makes `env` use the agent and settings this was written with. Gives
    /// back the text and where it was written.
    pub(super) fn settle_in(self, env: &mut model::Environment) -> (String, PathBuf) {
        env.agent = self.agent;
        env.focus = self.focus;
        env.captain_next = self.captain;
        env.draft_settings = self.draft_settings;
        env.claude_settings = self.claude_settings;
        env.opencode_settings = self.opencode_settings;
        env.codex_settings = self.codex_settings;
        env.devin_settings = self.devin_settings;
        env.cursor_settings = self.cursor_settings;
        env.antigravity_settings = self.antigravity_settings;
        env.workers_ai_settings = self.workers_ai_settings;
        (self.text, self.from)
    }
}

/// A session's new title from what the user typed: `None` leaves it as it was.
fn session_title(typed: &str) -> Option<SharedString> {
    let t = typed.trim();
    (!t.is_empty()).then(|| t.to_string().into())
}

/// Whether a session restored under `agent`'s title still has to pass on
/// `saved`, a rename made while its agent was not running.
fn rename_due(saved: &str, agent: &str) -> bool {
    !saved.is_empty() && saved != agent
}

pub(super) fn summary(text: &str) -> SharedString {
    crate::agent::attach::title(text, 80).into()
}

impl Shell {
    pub(super) fn session_mut(&mut self, env_path: &Path, id: &str) -> Option<&mut Session> {
        let env = self.find_env_mut(env_path)?;
        let i = env.session_index(id)?;
        Some(&mut env.sessions[i])
    }

    /// Marks a session as started for a Linear issue. The mark outlives the
    /// title, which the agent may replace with its own.
    pub(super) fn mark_session_linear(
        &mut self,
        env_path: &Path,
        session_id: &SharedString,
        identifier: &str,
        cx: &mut Context<Self>,
    ) {
        let link = model::linear_mark(identifier).map(|id| {
            crate::issue_link::IssueLink::start(crate::issue_link::IssueRef::Linear {
                id: id.to_string(),
            })
        });
        if let Some(s) = self.session_mut(env_path, session_id)
            && s.issue != link
        {
            s.issue = link;
            self.save(cx);
            cx.notify();
        }
    }

    /// The sessions in the panes on screen: the active tab and the split's other ones.
    pub(super) fn sessions_on_screen(&self) -> Vec<(PathBuf, SharedString)> {
        let others = self
            .strip
            .split_others()
            .into_iter()
            .filter_map(|i| self.strip.tabs.get(i));
        self.strip
            .active()
            .into_iter()
            .chain(others)
            .filter_map(|t| match (&t.kind, &t.env) {
                (TabKind::Session { id, .. }, Some(env)) => Some((env.clone(), id.clone())),
                _ => None,
            })
            .collect()
    }

    /// The person sees the sessions on screen: their phone notices that
    /// wait for the person to leave are moot.
    pub(super) fn phone_seen_on_screen(&mut self) {
        for (env, id) in self.sessions_on_screen() {
            self.phone_seen(&env, &id);
        }
    }

    /// What the user has on screen is read: it no longer waits on them, and
    /// its phone notices that wait for the user to leave are moot.
    pub(super) fn mark_on_screen_read(&mut self, cx: &mut Context<Self>) {
        self.phone_seen_on_screen();
        let mut changed = false;
        for (env, id) in self.sessions_on_screen() {
            if let Some(s) = self.session_mut(&env, &id)
                && s.unread
            {
                s.unread = false;
                changed = true;
            }
        }
        if changed {
            self.save(cx);
            cx.notify();
        }
    }

    pub(super) fn active_session_id(&self) -> Option<SharedString> {
        if !self.has_projects() {
            return None;
        }
        match self.strip.active().map(|t| &t.kind) {
            Some(TabKind::Session { id, .. }) => Some(id.clone()),
            _ => None,
        }
    }

    pub(super) fn active_thread(&self, _cx: &gpui::App) -> Option<Entity<Thread>> {
        let id = self.active_session_id()?;
        let env = self.env();
        env.sessions[env.session_index(&id)?]
            .live
            .as_ref()
            .map(|l| l.thread.clone())
    }

    pub(super) fn active_thread_view(&self) -> Option<Entity<crate::agent::ThreadView>> {
        let id = self.active_session_id()?;
        let env = self.env();
        env.sessions[env.session_index(&id)?]
            .live
            .as_ref()
            .map(|l| l.view.clone())
    }

    /// Makes sure the sessions on screen (active tab and other pane) have their agent running.
    /// Their transcripts are read off the main thread; the tab says "Connecting…" until then.
    pub(super) fn ensure_active_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_projects() {
            return;
        }
        let ids: Vec<(std::path::PathBuf, SharedString)> = self
            .visible_tabs()
            .into_iter()
            .filter_map(|i| {
                let tab = self.strip.tabs.get(i)?;
                match &tab.kind {
                    TabKind::Session { id, .. } => Some((tab.env.clone()?, id.clone())),
                    _ => None,
                }
            })
            .collect();
        for (path, id) in &ids {
            self.ensure_live_soon(path, id, window, cx);
        }
        // A server sends every change of one session: the one in front.
        if self.env().remote.is_some()
            && let Some(id) = self.active_session_id()
        {
            let path = self.env().path.clone();
            self.servers_follow(&path, &id, super::servers::Watcher::Desktop, cx);
        }
    }

    /// Whether session `id` still needs its agent started here. A session another
    /// process runs is shown from there instead.
    fn needs_live(
        &mut self,
        env_path: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let remote = self.find_env(env_path).is_some_and(|e| e.remote.is_some());
        let Some(session) = self.session_mut(env_path, id) else {
            return false;
        };
        if session.live.is_some() {
            return false;
        }
        if remote {
            self.view_remote(env_path, id, window, cx);
            return false;
        }
        if crate::headless::shown(id) {
            self.view_headless(env_path, id, window, cx);
            return false;
        }
        true
    }

    /// Starts session `id`'s agent now, for callers that use its thread right away.
    pub(super) fn ensure_live(
        &mut self,
        env_path: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.needs_live(env_path, id, window, cx) {
            return;
        }
        let restored = read_restored(&state::transcript_path(id));
        // A read ensure_live_soon started is stale now: it ends after this
        // one, and installing it would put the older transcript back.
        if self.restoring.contains(id) {
            self.restoring_stale.insert(id.into());
        }
        self.go_live(env_path, id, restored, window, cx);
    }

    /// Like [`Self::ensure_live`], but the transcript is read off the main thread:
    /// a long one takes a while to parse, and older diffs take git calls to rebuild.
    pub(super) fn ensure_live_soon(
        &mut self,
        env_path: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restoring.contains(id) || !self.needs_live(env_path, id, window, cx) {
            return;
        }
        // Read while the pointer rested on its row: shown in this frame.
        if let Some(restored) = self.take_ahead(id) {
            self.go_live(env_path, id, restored, window, cx);
            return;
        }
        let sid = SharedString::from(id.to_string());
        self.restoring.insert(sid.clone());
        let (env, transcript) = (env_path.to_path_buf(), state::transcript_path(id));
        cx.spawn_in(window, async move |this, cx| {
            let restored = cx
                .background_spawn(crate::guard::task(
                    async move { read_restored(&transcript) },
                ))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.restoring.remove(&sid);
                // An `ensure_live` started it meanwhile; dropping the older
                // read also covers that live thread having retired since.
                if this.restoring_stale.remove(&sid) {
                    return;
                }
                // An `ensure_live` may have started it meanwhile, or another process taken it.
                if this.needs_live(&env, &sid, window, cx) {
                    this.go_live(&env, &sid, restored, window, cx);
                }
            });
        })
        .detach();
    }

    /// Shows session `id` with its saved transcript (`None`: it has none yet)
    /// and starts its agent.
    fn go_live(
        &mut self,
        env_path: &Path,
        id: &str,
        restored: anyhow::Result<Option<Restored>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Whatever was read ahead is older than what goes live now.
        self.ahead.remove(id);
        let Some(session) = self.session_mut(env_path, id) else {
            return;
        };
        let (kind, title) = (session.agent, session.title.clone());
        // A session that ended before its agent named it has no meta, but has a focus.
        let meta = Some(match session.meta.clone() {
            Some(meta) => crate::agent::SessionMeta {
                focus: session.focus,
                ..meta
            },
            None => crate::agent::SessionMeta::new(kind, env_path.to_path_buf(), session.focus),
        });
        let thread = match restored {
            Ok(Some(r)) => Thread::restored(r, cx),
            Ok(None) => Thread::start(kind, env_path.to_path_buf(), meta, cx),
            Err(e) => {
                eprintln!("arakun: transcript {id}: {e:#}");
                // The session starts over on screen, and its next save would
                // replace what the file still holds.
                let problem = e
                    .downcast()
                    .unwrap_or_else(|e| crate::stored::Problem::Unreadable(format!("{e:#}")));
                crate::stored::turn_away(&state::transcript_path(id), &problem);
                self.report_unreadable(cx);
                Thread::start(kind, env_path.to_path_buf(), meta, cx)
            }
        };
        // A rename made while the agent was not running reaches it now.
        if rename_due(&title, &thread.read(cx).title()) {
            thread.update(cx, |t, cx| t.rename(&title, cx));
        }
        // So does a change of its bot's model.
        #[cfg(feature = "bots")]
        self.home_chat_catches_up(env_path, id, &thread, cx);
        // Counts saved by older versions may be off; the transcript has the truth.
        let t = thread.read(cx);
        if !t.entries().is_empty() {
            let (added, removed) = t.diff_stats();
            if let Some(s) = self.session_mut(env_path, id) {
                (s.added, s.removed) = (added, removed);
            }
        }
        self.attach(env_path, id, thread, window, cx);
    }

    pub(super) fn attach(
        &mut self,
        env_path: &Path,
        id: &str,
        thread: Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Before its agent starts: `connect` resolves the launch off the
        // main thread, so the process is spawned after this.
        let (lean, captain, held) = self
            .session_mut(env_path, id)
            .map_or((false, false, false), |s| (s.lean, s.captain, s.held));
        thread.update(cx, |t, _| {
            t.set_arakun_id(id);
            t.set_lean(lean);
            t.set_captain(captain);
            t.set_on_hold(held);
        });
        let view = cx.new(|cx| ThreadView::new(thread.clone(), window, cx));
        view.update(cx, |v, _| {
            v.set_can_tell_us(!crate::telemetry::blocked());
            v.set_block_scope(id.to_string());
        });
        let (path, sid): (PathBuf, SharedString) = (env_path.to_path_buf(), id.to_string().into());
        let events = cx.subscribe_in(&thread, window, move |this, thread, ev, window, cx| {
            this.thread_event(&path, &sid, thread, ev, window, cx)
        });
        let env = env_path.to_path_buf();
        let sid_for_notes: SharedString = id.to_string().into();
        let thread_for_feedback = thread.clone();
        let view_events = cx.subscribe_in(
            &view,
            window,
            move |this, view, ev: &ThreadViewEvent, window, cx| match ev {
                ThreadViewEvent::OpenFile(file, line) => {
                    this.open_file_beside(&env, file, *line, window, cx)
                }
                ThreadViewEvent::OpenArtifact(file) => {
                    this.open_artifact_beside(&env, file, window, cx)
                }
                ThreadViewEvent::OpenSubagent(subagent) => {
                    this.open_subagent(sid_for_notes.clone(), subagent.clone(), window, cx)
                }
                ThreadViewEvent::OpenSession(id) => this.open_session_anywhere(id, window, cx),
                ThreadViewEvent::Connect { service } => this.connect_service(
                    &env,
                    Some(thread_for_feedback.clone()),
                    service.clone(),
                    window,
                    cx,
                ),
                ThreadViewEvent::TellUs { error_event, agent } => this.tell_us(
                    &thread_for_feedback,
                    error_event.clone(),
                    agent.clone(),
                    window,
                    cx,
                ),
                ThreadViewEvent::Keychain(step) => this.open_the_keychain(step, window, cx),
                ThreadViewEvent::EditUnsent => this.call_off(&env, &sid_for_notes, window, cx),
                ThreadViewEvent::Recap {
                    from,
                    agent,
                    model,
                    prompt,
                    stop,
                } => write_recap(
                    view.downgrade(),
                    *from,
                    (*agent, model.clone()),
                    prompt.clone(),
                    stop.clone(),
                    cx,
                ),
                ThreadViewEvent::AddNote {
                    surface,
                    range,
                    quote,
                    note,
                } => {
                    let n = crate::agent::notes::ChatNote {
                        kind: crate::agent::notes::NoteKind::Annotation,
                        quote: quote.clone(),
                        note: note.clone(),
                        path: None,
                        lines: None,
                        mark: Some((sid_for_notes.to_string(), *surface, range.clone())),
                    };
                    this.add_note(&env, n, window, cx);
                }
            },
        );
        if let Some(session) = self.session_mut(env_path, id) {
            // Each new agent process of the session answers its permissions the same way.
            if session.auto_allow {
                thread.update(cx, |t, _| t.set_auto_allow(true));
            }
            #[cfg(feature = "bots")]
            if let Some(bot) = &session.bot {
                thread.update(cx, |t, _| t.set_works_for(bot));
            }
            session.status = listed_status(thread.read(cx));
            session.live = Some(LiveSession {
                thread,
                view,
                _events: events,
                _view_events: view_events,
            });
        }
        cx.notify();
    }

    /// Shows a file beside the chat in `env_path`, at `line`; files arakun
    /// cannot show open in their default app.
    pub(super) fn open_file_beside(
        &mut self,
        env_path: &Path,
        file: &Path,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::explorer::file_kind(file) == crate::explorer::FileKind::External {
            cx.open_with_system(file);
            return;
        }
        let kind = TabKind::File {
            path: file.to_path_buf(),
        };
        if let Some(id) = self.open_doc_in(env_path, kind, false, cx) {
            if let Some(line) = line {
                self.reveal_line(env_path, id, line, cx);
            }
            self.show_beside(env_path, id, window, cx);
        }
    }

    /// "Open artifact" in a chat: the Artifacts tab beside it, on that page.
    /// The tab follows the environment on screen, so another environment's
    /// chat opens nothing.
    pub(super) fn open_artifact_beside(
        &mut self,
        env_path: &Path,
        file: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_projects() || self.env().path != env_path {
            return;
        }
        let strip = &mut self.strip;
        let index = match strip
            .tabs
            .iter()
            .position(|t| matches!(t.kind, TabKind::Artifacts))
        {
            Some(i) => i,
            None => {
                crate::telemetry::capture(
                    crate::telemetry::events::VIEW_OPENED,
                    &[("view", "Artifacts")],
                );
                strip.add(Tab::new("Artifacts", TabKind::Artifacts))
            }
        };
        let id = strip.tabs[index].id;
        let (root, on_server) = self.artifacts_root(env_path);
        let file = self.artifact_in_tab(env_path, file);
        self.views.artifacts.update(cx, |v, cx| {
            v.set_root(root, on_server, cx);
            v.show_file(&file, cx);
        });
        self.show_beside(env_path, id, window, cx);
        cx.notify();
    }

    fn thread_event(
        &mut self,
        env_path: &Path,
        id: &SharedString,
        thread: &Entity<Thread>,
        ev: &ThreadEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Streaming text chunks only matter to connected phone viewers, and
        // to the issue of a delegated session, which hears its steps.
        if matches!(ev, ThreadEvent::EntriesChanged { .. }) && self.phone.is_none() {
            self.linear_thread_event(id, thread, ev, window, cx);
            return;
        }
        // The agent finished or asked while the user looked elsewhere: what
        // came since they left gets the unread divider.
        if matches!(
            ev,
            ThreadEvent::Finished { .. } | ThreadEvent::NeedsPermission | ThreadEvent::Settled
        ) {
            let on_screen = self
                .sessions_on_screen()
                .iter()
                .any(|(p, sid)| p.as_path() == env_path && sid.as_ref() == id.as_ref());
            if (!on_screen || !window.is_window_active())
                && let Some(view) = self
                    .session_mut(env_path, id)
                    .and_then(|s| s.live.as_ref())
                    .map(|l| l.view.clone())
            {
                view.update(cx, |v, cx| v.mark_unread(cx));
            }
        }
        // A server's session: what the user did goes there; the rest (checks,
        // transcripts, the phone) is the server's to do.
        let pid = self.phone_id(env_path, id);
        self.phone_thread_event(&pid, ev, cx);
        if self.find_env(env_path).is_some_and(|e| e.remote.is_some()) {
            if let ThreadEvent::Remote(action) = ev {
                self.servers_remote_action(env_path, id, action, cx);
            }
            return;
        }
        // The hold outlives the agent: the session keeps it.
        let on_hold = thread.read(cx).on_hold();
        if let Some(s) = self.session_mut(env_path, id)
            && s.held != on_hold
        {
            s.held = on_hold;
            self.save(cx);
        }
        // A turn whose check is about to run is announced once the check is done.
        #[cfg(feature = "voice")]
        self.speak_question(env_path, id, thread, cx);
        let waiting = thread.read(cx).limit_due().is_some();
        let ended = turn_end(ev, waiting);
        #[cfg(feature = "bots")]
        self.bot_chat_event(env_path, id, thread, ev, window, cx);
        let checking =
            ended.is_some_and(|r| self.check_for_turn(env_path, thread, r, cx).is_some());
        if !checking && !quiet_while_waiting(ev, waiting) {
            // A dropped wait ends the turn the limit stopped.
            let end;
            let ev = match ended {
                Some(r) if matches!(ev, ThreadEvent::LimitWaitDropped) => {
                    end = ThreadEvent::Finished {
                        stop_reason: r.to_string(),
                    };
                    &end
                }
                _ => ev,
            };
            self.notify_desktop(env_path, id, thread, ev, window, cx);
            self.linear_thread_event(id, thread, ev, window, cx);
            self.automation_thread_event(id, thread, ev, window, cx);
        }
        match ev {
            ThreadEvent::Forked(meta) => {
                let meta = meta.clone();
                self.add_forked_session(env_path, meta, window, cx);
            }
            ThreadEvent::ShellChanges => {
                let stats = thread.read(cx).diff_stats();
                if let Some(s) = self.session_mut(env_path, id) {
                    (s.added, s.removed) = stats;
                }
                self.save_transcript(env_path, id, cx);
                self.save(cx);
                cx.notify();
            }
            ThreadEvent::SecretsSaved(saved) => {
                let project = self
                    .projects
                    .iter_mut()
                    .find(|p| p.env_index(env_path).is_some());
                match project {
                    Some(p) => {
                        p.secrets.extend(saved.iter().cloned());
                        self.save(cx);
                    }
                    // Nothing lists them, so nothing could use or remove them.
                    None => saved.iter().for_each(crate::agent::saved_secret::remove),
                }
                cx.notify();
            }
            ThreadEvent::KeychainAllowed => {
                let project = self
                    .projects
                    .iter_mut()
                    .find(|p| p.env_index(env_path).is_some());
                if let Some(p) = project {
                    p.keychain = true;
                    self.save(cx);
                }
            }
            ThreadEvent::KeychainSaved => {
                self.keychain.update(cx, |k, cx| k.refresh(cx));
            }
            ThreadEvent::WatchOffer { url, watch } => {
                if *watch {
                    self.set_watch(env_path, id, Some(url.clone()), cx);
                }
            }
            ThreadEvent::CheckOffer { command, answer } => {
                self.check_offer_answered(
                    env_path,
                    id,
                    thread,
                    command.clone(),
                    *answer,
                    window,
                    cx,
                );
            }
            ThreadEvent::SubagentsChanged { spawned } => {
                if spawned.is_some() {
                    crate::telemetry::count(crate::telemetry::Counter::SubagentStarted);
                    self.subagent_spawned(id, cx);
                }
                // The thread stays idle while subagents come and go, so no
                // other event says the session works again or is done now.
                let status = listed_status(thread.read(cx));
                let away = !self
                    .sessions_on_screen()
                    .iter()
                    .any(|(p, sid)| p.as_path() == env_path && sid.as_ref() == id.as_ref());
                if let Some(s) = self.session_mut(env_path, id)
                    && s.status != status
                {
                    // Done while the user looked elsewhere: it waits on them until opened.
                    s.unread |= away && s.status == Status::Working && status == Status::Idle;
                    s.status = status;
                    s.updated = model::unix_now();
                    self.feed_island(window, cx);
                }
                // The background work is done: keep what it did, and let the agent go if hidden.
                if !thread.read(cx).in_background() {
                    self.save_transcript(env_path, id, cx);
                    self.retire_if_hidden(env_path, id, cx);
                }
                cx.notify();
            }
            ThreadEvent::LoginRequested => {
                let t = thread.read(cx);
                let (kind, on_server) = (t.kind(), t.remote_sign_in().map(str::to_string));
                match on_server {
                    // The agent runs on the server, so the sign-in does too.
                    Some(line) => {
                        self.spawn_server_terminal(env_path, Some(line), true, window, cx);
                    }
                    None => self.sign_in(kind, window, cx),
                }
            }
            ThreadEvent::FolderWanted => self.make_folder(env_path, window, cx),
            ThreadEvent::TerminalSignIn { command, env } => {
                let (command, env) = (command.clone(), env.clone());
                self.spawn_terminal_with_env(env_path, Some(command), env, true, window, cx);
            }
            ThreadEvent::Rewound { meta, prompt } => {
                let meta = meta.clone();
                self.add_forked_session(env_path, meta, window, cx);
                self.edit_draft(env_path, cx, |d| d.set(prompt.clone()));
                self.focus_composer(window, cx);
                self.save(cx);
                cx.notify();
            }
            ThreadEvent::RewoundInPlace { prompt } => {
                self.edit_draft(env_path, cx, |d| d.set(prompt.clone()));
                self.composer_changed(cx);
                self.focus_composer(window, cx);
                self.save_transcript(env_path, id, cx);
                self.save(cx);
                cx.notify();
            }
            ThreadEvent::TitleChanged => {
                let title = thread.read(cx).title();
                if title.is_empty() {
                    return;
                }
                if let Some(env) = self.find_env_mut(env_path)
                    && let Some(i) = env.session_index(id)
                {
                    env.sessions[i].title = title.clone();
                }
                if let Some(i) = self.strip.session_tab(id) {
                    self.strip.tabs[i].title = title.clone();
                }
                self.save(cx);
                cx.notify();
            }
            ThreadEvent::StatusChanged | ThreadEvent::NeedsPermission => {
                let status = listed_status(thread.read(cx));
                if !thread.read(cx).is_opening() {
                    self.openings.retain(|o| o.id != *id);
                }
                if status == Status::Error {
                    report_failure(thread, false, cx);
                    // It failed before the stop asked of it ended its turn.
                    self.stops.remove(id);
                }
                // A failure with no finished turn (it never connected, or its
                // process ended) still cancels the sessions queued after it,
                // unless the turn waits for the usage limit to reset.
                if status == Status::Error && !quiet_while_waiting(ev, waiting) {
                    self.run_chains_after(id, status, "", window, cx);
                    if let ThreadStatus::Error(e) = thread.read(cx).status()
                        && self
                            .session_mut(env_path, id)
                            .is_some_and(|s| s.status != status)
                    {
                        self.report_to_opener(env_path, id, Err(&e), window, cx);
                    }
                }
                let failed = (status == Status::Error)
                    .then(|| SharedString::from(error_text(thread.read(cx))));
                if let Some(s) = self.session_mut(env_path, id)
                    && s.status != status
                {
                    s.status = status;
                    s.failed = failed;
                    s.updated = model::unix_now();
                    // Used again after its merge: back in the list.
                    if status == Status::Working {
                        s.settled = false;
                        s.stopped = None;
                    }
                    self.feed_island(window, cx);
                    // An opener that stopped working answers nothing now.
                    self.release_questions(window, cx);
                    cx.notify();
                }
            }
            ThreadEvent::LimitWaitDropped => {
                let t = thread.read(cx);
                let (status, last_reply) = (listed_status(t), last_reply(t));
                if let Some(r) = ended {
                    self.check_after_turn(env_path, id, thread, r, window, cx);
                }
                self.run_chains_after(id, status, &last_reply, window, cx);
                self.retire_if_hidden(env_path, id, cx);
            }
            ThreadEvent::Finished { stop_reason } => {
                let t = thread.read(cx);
                let seconds = t.last_turn_ms().map(|ms| ("seconds", ms / 1000));
                crate::telemetry::capture_with(
                    crate::telemetry::events::TURN_FINISHED,
                    &[("agent", t.kind().id()), ("stop_reason", stop_reason)],
                    seconds.as_slice(),
                );
                let last_reply = last_reply(t);
                let (status, (added, removed), meta) = (listed_status(t), t.diff_stats(), t.meta());
                let transcript = t.transcript(cx);
                let mut turns: Vec<crate::memory::Turn> = Vec::new();
                let mut since = None;
                for e in t.entries() {
                    match &**e {
                        crate::agent::Entry::User { text, at, .. } => {
                            since.get_or_insert(*at);
                            turns.push(crate::memory::Turn {
                                asked: text.clone(),
                                reply: String::new(),
                            });
                        }
                        crate::agent::Entry::Agent { text } if !text.trim().is_empty() => {
                            if let Some(turn) = turns.last_mut() {
                                turn.reply = text.clone();
                            }
                        }
                        _ => {}
                    }
                }
                let since = since.unwrap_or_else(model::unix_now);
                // Counted by entries, not prompts: a turn the agent starts
                // by itself adds no prompt but does add its reply.
                let turn = t.entries().len();
                let (asked, reply) = turns
                    .last()
                    .map(|t| (t.asked.clone(), t.reply.clone()))
                    .unwrap_or_default();
                let agent = t.kind();
                let record = (
                    t.cwd().to_path_buf(),
                    t.title().to_string(),
                    turns,
                    t.edited_files(),
                    since,
                );
                // Done while the user looked elsewhere: it waits on them until opened.
                let away = !self
                    .sessions_on_screen()
                    .iter()
                    .any(|(p, sid)| p.as_path() == env_path && sid.as_ref() == id.as_ref());
                let mut linked = false;
                // A bot's run that had nothing to tell waits on nobody.
                #[cfg(feature = "bots")]
                let away =
                    away && !self.bot_run_is_quiet(env_path, id, stop_reason, thread.read(cx));
                // A stop nobody claimed (`Shell::stop_session`) was the
                // person's: Stop or Esc in the session itself, or the phone.
                let by = (self.stops.remove(id)).unwrap_or(crate::agent::swarm::StoppedBy::You);
                if let Some(s) = self.session_mut(env_path, id) {
                    linked = meta.pr.is_some()
                        && s.meta.as_ref().and_then(|m| m.pr.as_ref()) != meta.pr.as_ref();
                    s.unread = away && status == Status::Idle;
                    s.stopped = (stop_reason == "cancelled").then_some(by);
                    s.status = status;
                    s.added = added;
                    s.removed = removed;
                    s.meta = Some(meta);
                    s.updated = model::unix_now();
                }
                if linked {
                    self.session_connected(id, cx);
                    self.offer_watch(env_path, id, thread, cx);
                }
                let path = state::transcript_path(id);
                let key = id.to_string();
                let saving = cx.background_spawn(crate::guard::task(async move {
                    if let Err(e) = write_transcript(&path, &transcript) {
                        eprintln!("arakun: could not save {}: {e}", path.display());
                    }
                    let (cwd, title, turns, files, since) = record;
                    if let Err(e) =
                        crate::memory::record_session(&cwd, &key, &title, &turns, &files, since)
                    {
                        eprintln!("arakun: could not remember the session: {e}");
                    }
                }));
                // A memory store it could not read was set aside: say so.
                cx.spawn(async move |this, cx| {
                    saving.await;
                    let _ = this.update(cx, |this, cx| this.report_unreadable(cx));
                })
                .detach();
                self.headline_after_turn(
                    (env_path, id),
                    (turn, stop_reason.as_str()),
                    agent,
                    (asked, reply),
                    cx,
                );
                self.save(cx);
                self.release_questions(window, cx);
                // A turn waiting for the usage limit to reset is not over: the
                // check and the chained sessions wait for the turn it continues.
                if ended.is_some() {
                    self.check_after_turn(env_path, id, thread, stop_reason, window, cx);
                    self.run_chains_after(id, status, &last_reply, window, cx);
                    // Whoever stopped it knows, and work left running reports later.
                    if status == Status::Idle && stop_reason != "cancelled" {
                        self.report_to_opener(env_path, id, Ok(&last_reply), window, cx);
                    }
                }
                // The island keeps how the turn ended, for after the thread is retired.
                self.feed_island(window, cx);
                self.retire_if_hidden(env_path, id, cx);
                // Edits show up in Changes without waiting for the next poll.
                self.refresh_status(env_path, cx);
                if thread.read(cx).kind() == AgentKind::Droid {
                    self.account.update(cx, |a, cx| {
                        a.refresh_if_stale(std::time::Duration::from_secs(30), cx)
                    });
                }
                cx.notify();
            }
            _ => {}
        }
        // A worker that stopped working gave its place in its swarm back.
        if matches!(
            ev,
            ThreadEvent::SubagentsChanged { .. }
                | ThreadEvent::StatusChanged
                | ThreadEvent::NeedsPermission
                | ThreadEvent::LimitWaitDropped
                | ThreadEvent::Finished { .. }
        ) {
            self.swarm_changed(window, cx);
        }
    }

    /// Stops the agent of a session nobody is looking at once it has nothing to do.
    pub(super) fn retire_if_hidden(&mut self, env_path: &Path, id: &str, cx: &mut Context<Self>) {
        if self.strip.session_tab(id).is_none() {
            self.retire_if_done(env_path, id, cx);
        }
    }

    /// Stops the agents of open tabs that were off screen with nothing to do for
    /// [`IDLE_LIMIT`]: each keeps hundreds of megabytes. Showing the tab brings
    /// the session back from its transcript.
    pub(super) fn retire_idle(&mut self, now: Instant, cx: &mut Context<Self>) {
        let shown = self.sessions_on_screen();
        let mut live = Vec::new();
        for env in self.projects.iter().flat_map(|p| &p.environments) {
            for s in &env.sessions {
                let Some(l) = &s.live else { continue };
                let in_use = matches!(s.status, Status::Working | Status::NeedsInput)
                    || !l.thread.read(cx).can_rest()
                    || shown.iter().any(|(p, id)| *p == env.path && *id == s.id);
                live.push(((env.path.clone(), s.id.clone()), in_use));
            }
        }
        for (path, id) in idle_past_limit(&mut self.idle_since, live, now) {
            self.retire_if_done(&path, &id, cx);
        }
    }

    /// Saves a session's transcript, stops its agent and drops its view, unless
    /// it works, waits on something or a phone watches it.
    fn retire_if_done(&mut self, env_path: &Path, id: &str, cx: &mut Context<Self>) {
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        let Some(i) = env.session_index(id) else {
            return;
        };
        // A command left in the background keeps the agent, whose turn its end
        // may start, unless the session was archived: then it goes with it. So
        // does a turn waiting for the usage limit to reset.
        let archived = env.sessions[i].settled;
        // Reopened, it would start its agent in a folder that is not there yet.
        let making = env.making;
        let busy = matches!(env.sessions[i].status, Status::Working | Status::NeedsInput)
            || env.sessions[i].live.as_ref().is_some_and(|l| {
                let t = l.thread.read(cx);
                if archived {
                    t.in_background()
                } else {
                    t.keeps_agent() || t.limit_due().is_some()
                }
            });
        if busy || making || self.check_running(id) || self.phone_watching(env_path, id) {
            return;
        }
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        let remote = env.remote.as_ref().map(|r| r.server.clone());
        let session = &mut env.sessions[i];
        if let Some(live) = session.live.take() {
            // A server's transcript stays on the server.
            if remote.is_none() {
                let t = live.thread.read(cx);
                let transcript = t.transcript(cx);
                session.meta = Some(t.meta());
                let path = state::transcript_path(id);
                cx.background_spawn(crate::guard::task(async move {
                    let _ = write_transcript(&path, &transcript);
                }))
                .detach();
            }
            report_failure(&live.thread, true, cx);
            // A note no prompt took yet goes back to the environment, or
            // reopening the session would lose it.
            let note = live.thread.update(cx, |t, _| {
                t.shutdown();
                t.take_notes().pop()
            });
            if let Some(note) = note {
                self.rename_notes
                    .entry(env_path.to_path_buf())
                    .or_insert(note);
            }
            if let Some(server) = remote {
                self.servers_unfollow(&server, id);
            }
        }
    }

    /// A first prompt that waits for its worktree, with the agent and settings
    /// picked where it was written.
    pub(super) fn queue_prompt(&mut self, text: String) -> QueuedPrompt {
        let mut prompt = queued_from(self.env(), text);
        prompt.tab = self
            .strip
            .active()
            .filter(|t| matches!(t.kind, TabKind::NewSession) && t.is_in(&prompt.from))
            .map(|t| t.id);
        // They went with the prompt.
        let env = self.env_mut();
        spend_picks(env, prompt.agent);
        env.captain_next = false;
        prompt
    }

    /// Starts the session a queued prompt waited for, in the new worktree.
    pub(super) fn start_queued(
        &mut self,
        env_path: &Path,
        p: QueuedPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (agent, tab) = (p.agent, p.tab);
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        let (text, from) = p.settle_in(env);
        let text = crate::agent::attach::move_mentions(&text, &from, env_path);
        let title = summary(&text);
        if self
            .start_session_in(env_path, agent, title, text, true, window, cx)
            .is_some()
        {
            self.close_written_tab(tab, &from, window, cx);
        }
    }

    /// Closes the blank New session tab a queued prompt was written in, now
    /// that its session shows in a tab of its own. It stays when something
    /// was typed there since, or when it is a pane of a split.
    pub(super) fn close_written_tab(
        &mut self,
        tab: Option<u64>,
        from: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = tab.and_then(|id| self.strip.position(id)) else {
            return;
        };
        let t = &self.strip.tabs[index];
        let blank = matches!(t.kind, TabKind::NewSession) && !self.strip.in_split(t.id);
        let typed = self
            .composer
            .read(cx)
            .draft(from)
            .is_some_and(|d| !d.text.trim().is_empty());
        if blank && !typed {
            self.discard_tab(index, window, cx);
        }
    }

    /// The worktree a queued prompt waited for could not be made: the text
    /// goes back into the composer it was written in, before anything typed since.
    pub(super) fn unqueue(&mut self, p: QueuedPrompt, cx: &mut Context<Self>) {
        let here = self.has_projects() && self.env().path == p.from;
        let Some(env) = self.find_env_mut(&p.from) else {
            return;
        };
        // What was picked for it comes back too, unless picked again since.
        env.captain_next |= p.captain;
        if model_default::picks_are_spent(env, p.agent) {
            let picks = agent_draft_mut(env, p.agent);
            if !picks.iter().any(|(s, _)| *s == Setting::Model) {
                model_default::drop_picks(picks);
                picks.extend(
                    p.picks()
                        .iter()
                        .filter(|(s, _)| matches!(s, Setting::Model | Setting::Effort))
                        .cloned(),
                );
            }
        }
        self.edit_draft(&p.from, cx, |draft| {
            let typed = draft.trim().to_string();
            if typed.is_empty() {
                draft.set(&p.text);
            } else {
                draft.set(format!("{}\n\n{typed}", p.text));
            }
        });
        if here {
            self.composer_changed(cx);
        }
        cx.notify();
    }

    /// Sends the composer text: to the open session, or as the first prompt of a new one.
    pub(super) fn send_prompt(
        &mut self,
        text: String,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "bots")]
        if self.bot_new_home_chat(&text, window, cx) {
            return;
        }
        // On a server: the session runs there, and nothing here is renamed,
        // staged or checked for it.
        if self.env().remote.is_some() {
            let path = self.env().path.clone();
            let agent = self.env().agent;
            // `/stage` runs git on the server, where the files are.
            if let Some(id) = self.active_session_id()
                && text.trim() == "/stage"
            {
                self.ensure_live(&path, &id, window, cx);
                self.servers_stage(&path, &id, cx);
                cx.notify();
                return;
            }
            // One session per worktree there too: a first prompt in the main
            // folder, or where a session already is, waits for a worktree
            // the server makes for it.
            let env = self.env();
            if self.active_session_id().is_none()
                && (env.is_checkout || !env.sessions.is_empty())
                && !self.servers_start_in_place(&path)
            {
                let prompt = self.queue_prompt(text);
                self.quick_create_env_then(self.active_project, Some(prompt), window, cx);
                return;
            }
            // The rename note goes to the agent only; it stays for the next
            // prompt when this one does not go.
            let note = self.rename_notes.remove(&path);
            let prompt = match &note {
                Some(note) => format!("{text}{}", crate::agent::chart::hint(note)),
                None => text.clone(),
            };
            // A remote thread hands the prompt on without saying whether it
            // went: whether it can go is asked first. One for a sleeping
            // cloud environment waits for it to wake.
            let reachable = self.env().remote.as_ref().is_some_and(|r| {
                self.server_reach(&r.server) == Some(crate::servers_view::Reach::Connected)
                    || self.servers_sleeping(&r.server).is_some()
            });
            let sent = match self.active_session_id() {
                Some(id) => {
                    self.ensure_live(&path, &id, window, cx);
                    let thread = self.active_thread(cx);
                    if let Some(thread) = &thread {
                        thread.update(cx, |t, cx| {
                            if reachable && now {
                                t.interrupt_with(prompt, cx);
                            } else if reachable {
                                t.send(prompt, cx);
                            } else {
                                t.post_notice(t!("session-server-not-connected"), true, cx);
                            }
                        });
                    }
                    reachable && thread.is_some()
                }
                None => {
                    let picks = server_picks(self.env(), agent);
                    let from = self.mention_sources.remove(&path);
                    let first = super::servers::FirstPrompt {
                        env: path.clone(),
                        text: text.clone(),
                        agent,
                        note: note.clone(),
                        mentions_from: from.clone(),
                        desktop: true,
                    };
                    if self.servers_start_first(first, agent, &picks, cx) {
                        self.composer_changed(cx);
                        cx.notify();
                        return;
                    }
                    if let Some(from) = from {
                        self.mention_sources.insert(path.clone(), from);
                    }
                    false
                }
            };
            if sent {
                // The branch is named after the first prompt that went, there
                // as here, by the agent of the session it went to.
                let session_agent = self.active_session_id().and_then(|id| {
                    let env = self.find_env(&path)?;
                    Some(env.sessions[env.session_index(&id)?].agent)
                });
                let agent = session_agent.unwrap_or(agent);
                self.name_after_first_prompt(&path, &text, agent, cx);
            } else {
                // Not sent: back into the composer, as the user wrote it.
                self.edit_draft(&path, cx, |d| d.set(&text));
                self.composer_changed(cx);
                if let Some(note) = note {
                    self.rename_notes.insert(path, note);
                }
            }
            cx.notify();
            return;
        }
        if let Some(id) = self.active_session_id() {
            let path = self.env().path.clone();
            let agent = self
                .find_env(&path)
                .and_then(|e| e.sessions.iter().find(|s| s.id == id))
                .map_or(self.env().agent, |s| s.agent);
            self.name_after_first_prompt(&path, &text, agent, cx);
            if text.trim() == "/stage" {
                self.stage_session(&path, &id, window, cx, |this, staged, path, id, _, cx| {
                    let (text, error) = crate::agent::staged_notice(staged);
                    if let Some(thread) = this
                        .session_mut(&path, &id)
                        .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()))
                    {
                        thread.update(cx, |t, cx| t.post_notice(text, error, cx));
                    }
                });
                return;
            }
            // This session started on the branch's old name.
            let note = self.rename_notes.remove(&path);
            if crate::headless::shown(&id) {
                let text = match &note {
                    Some(note) => format!("{text}{}", crate::agent::chart::hint(note)),
                    None => text.clone(),
                };
                if !self.adopt_headless(&path, &id, &text, window, cx) {
                    return;
                }
            }
            self.ensure_live(&path, &id, window, cx);
            self.user_took_over(&id);
            self.watch_took_over(&path, &id);
            if let Some(thread) = self.active_thread(cx) {
                thread.update(cx, |t, cx| {
                    if let Some(note) = note {
                        t.add_note(note);
                    }
                    if now {
                        t.interrupt_with(text, cx)
                    } else {
                        t.send(text, cx)
                    }
                });
            }
            if let Some(s) = self.session_mut(&path, &id) {
                s.updated = model::unix_now();
            }
            cx.notify();
            return;
        }

        // One session per worktree: a first prompt in the main checkout, or
        // in a New session tab left where a session already is, starts its
        // session in a worktree of its own. Not on a server, which makes the
        // worktree without a prompt to start there: the text would be lost.
        let env = self.env();
        if self.project().new_session_needs_worktree(env) && env.remote.is_none() {
            let prompt = self.queue_prompt(text);
            self.quick_create_env_then(self.active_project, Some(prompt), window, cx);
            return;
        }
        let (env_path, agent) = (self.env().path.clone(), self.env().agent);
        self.start_session_in(&env_path, agent, summary(&text), text, true, window, cx);
    }

    /// Asks the server of `first`'s environment to start an `agent` session
    /// there with its text, its note for the agent only, and `settings`. What the text
    /// mentions is also looked for where it was written. The server's answer
    /// opens it and names the branch; the island says why when it could not
    /// be asked.
    pub(super) fn servers_start_first(
        &mut self,
        first: super::servers::FirstPrompt,
        agent: AgentKind,
        settings: &[(String, String)],
        cx: &mut Context<Self>,
    ) -> bool {
        let prompt = match &first.note {
            Some(note) => format!("{}{}", first.text, crate::agent::chart::hint(note)),
            None => first.text.clone(),
        };
        let sent = self.servers_start(
            &first.env,
            agent,
            &prompt,
            settings,
            super::servers::Asker::Desktop,
            first.mentions_from.as_deref(),
            cx,
        );
        if let Some(notice) = self.servers_too_large() {
            self.notify(
                crate::island::AlertKind::Warning,
                &t!("session-server-file-left-out"),
                &notice,
                None,
                cx,
            );
        }
        // Until the server answers: it names the branch once the session
        // started, and the prompt comes back if it did not.
        if let Some(reference) = sent {
            // Held while its cloud environment wakes: the composer says so.
            if let Some(server) = self
                .find_env(&first.env)
                .and_then(|e| e.remote.as_ref())
                .map(|r| r.server.clone())
                .filter(|s| self.servers_waking(s))
            {
                let machine = self.server_machine(&server);
                self.flash(t!("servers-waking-prompt", machine = machine), cx);
            }
            self.servers_first_prompt(reference, first);
            return true;
        }
        let why = self
            .servers_refusal()
            .unwrap_or_else(|| t!("session-server-unreachable").into());
        self.notify(
            crate::island::AlertKind::Warning,
            &t!("session-server-prompt-failed"),
            &why,
            None,
            cx,
        );
        false
    }

    /// Starts the session a queued prompt waited for, in the worktree a
    /// server made for it. When it cannot be asked, the text waits in that
    /// worktree's composer.
    pub(super) fn start_queued_on_server(
        &mut self,
        env_path: &Path,
        p: QueuedPrompt,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        // Its model and reasoning go with it, as in `start_queued`; with none
        // picked, the server starts it on its own.
        env.agent = p.agent;
        env.draft_settings = p.draft_settings;
        env.claude_settings = p.claude_settings;
        env.opencode_settings = p.opencode_settings;
        env.codex_settings = p.codex_settings;
        env.devin_settings = p.devin_settings;
        env.cursor_settings = p.cursor_settings;
        env.antigravity_settings = p.antigravity_settings;
        env.workers_ai_settings = p.workers_ai_settings;
        let picks = server_picks(env, p.agent);
        let note = self.rename_notes.remove(env_path);
        let first = super::servers::FirstPrompt {
            env: env_path.to_path_buf(),
            text: p.text.clone(),
            agent: p.agent,
            note: note.clone(),
            mentions_from: Some(p.from.clone()),
            desktop: true,
        };
        if !self.servers_start_first(first, p.agent, &picks, cx) {
            if self.find_env(env_path).is_some() {
                self.edit_draft(env_path, cx, |d| d.set(&p.text));
            }
            if let Some(note) = note {
                self.rename_notes.insert(env_path.to_path_buf(), note);
            }
            self.mention_sources.insert(env_path.to_path_buf(), p.from);
        }
        self.composer_changed(cx);
        cx.notify();
    }

    /// Stages, with `git add`, only the files session `id` changed, then calls
    /// `then` with the paths staged (relative to the environment).
    pub(super) fn stage_session(
        &mut self,
        env_path: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(
            &mut Self,
            Result<Vec<String>, String>,
            PathBuf,
            SharedString,
            &mut Window,
            &mut Context<Self>,
        ) + 'static,
    ) {
        self.ensure_live(env_path, id, window, cx);
        let thread = self
            .session_mut(env_path, id)
            .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()));
        // What the last turn's shell commands changed may still be worked out.
        let pending = thread.as_ref().and_then(|t| t.read(cx).shell_pending());
        let (dir, id) = (env_path.to_path_buf(), SharedString::from(id.to_string()));
        cx.spawn_in(window, async move |this, cx| {
            if let Some(pending) = pending {
                pending.await;
            }
            let Ok(edited) = cx.update(|_, cx| {
                thread
                    .map(|t| t.read(cx).edited_files())
                    .unwrap_or_default()
            }) else {
                return;
            };
            let files: Vec<String> = edited
                .into_iter()
                .filter_map(|p| Some(p.strip_prefix(&dir).ok()?.to_string_lossy().into_owned()))
                .filter(|p| !p.is_empty())
                .collect();
            let d = dir.clone();
            let staged = cx
                .background_spawn(crate::guard::task(async move {
                    crate::git::stage_only(&d, &files).map_err(|e| e.to_string())
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.refresh_status(&dir, cx);
                then(this, staged, dir.clone(), id, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends `text` to a session of any environment, starting its agent if it isn't running.
    pub(super) fn send_to_session(
        &mut self,
        env_path: &Path,
        id: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ensure_live(env_path, id, window, cx);
        let Some(s) = self.session_mut(env_path, id) else {
            return false;
        };
        let Some(thread) = s.live.as_ref().map(|l| l.thread.clone()) else {
            return false;
        };
        s.updated = model::unix_now();
        s.status = Status::Working;
        // The status handler sees no change after this, so it can't clear it.
        s.settled = false;
        // This session may have started on the branch's old name, as in
        // `send_prompt`.
        let note = self.rename_notes.remove(env_path);
        thread.update(cx, |t, cx| {
            if let Some(note) = note {
                t.add_note(note);
            }
            t.send(text, cx)
        });
        self.save(cx);
        cx.notify();
        true
    }

    /// Puts a session's tab in the strip: in place of its environment's blank
    /// New session tab when that one is in front there, else after its other
    /// tabs. It comes to the front when the environment is `visible`; otherwise
    /// it is what the environment shows the next time.
    fn open_session_tab(
        &mut self,
        env_path: &Path,
        tab: Tab,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let id = tab.id;
        let strip = &mut self.strip;
        let front = strip.front_of(env_path);
        let index = match front.filter(|i| matches!(strip.tabs[*i].kind, TabKind::NewSession)) {
            Some(i) => {
                strip.tabs[i] = tab;
                i
            }
            None => strip.add(tab),
        };
        if visible {
            strip.active_tab = index;
            self.note_active_tab(cx);
        } else {
            strip.front.insert(env_path.to_path_buf(), id);
        }
    }

    /// Starts a session with `text` in the environment in front, shown in a
    /// tab: what an action elsewhere (the GitHub tab, the palette) hands an
    /// agent. On a server it starts there, as a prompt typed in its composer would.
    pub(super) fn ask_agent(
        &mut self,
        title: SharedString,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (path, agent) = (self.env().path.clone(), self.env().agent);
        if self.env().remote.is_none() {
            self.start_session_in(&path, agent, title, text, true, window, cx);
            return;
        }
        // One session per worktree, as in `send_prompt`: the server makes one
        // for it unless this folder takes sessions in place.
        let env = self.env();
        if (env.is_checkout || !env.sessions.is_empty()) && !self.servers_start_in_place(&path) {
            let prompt = self.queue_prompt(text);
            self.quick_create_env_then(self.active_project, Some(prompt), window, cx);
            return;
        }
        let picks = server_picks(self.env(), agent);
        let first = super::servers::FirstPrompt {
            env: path,
            text,
            agent,
            note: None,
            mentions_from: None,
            // When the server does not start it, it waits in the composer.
            desktop: true,
        };
        self.servers_start_first(first, agent, &picks, cx);
        cx.notify();
    }

    /// Starts a session in any environment with `text` as its first prompt; `show`
    /// opens it in a tab (the active one of that environment).
    pub(super) fn start_session_in(
        &mut self,
        env_path: &Path,
        agent: AgentKind,
        title: SharedString,
        text: String,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        self.start_session_with(env_path, agent, title, text, show, Vec::new(), window, cx)
    }

    /// [`Self::start_session_in`], with `extra` settings over the ones the
    /// environment remembers, for this session only.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_session_with(
        &mut self,
        env_path: &Path,
        agent: AgentKind,
        title: SharedString,
        text: String,
        show: bool,
        extra: Vec<(Setting, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        // Its folder is going away this moment (`shell::cleanup`).
        if self.being_cleaned_up(env_path) {
            return None;
        }
        // A server's folder is not on this machine: an agent started here
        // would fail as if it were not installed. `ask_agent` starts it there.
        if model::Remote::is_path(env_path) {
            return None;
        }
        let visible = self.has_projects() && self.env().path == env_path;
        let id = new_session_id();
        let focus = {
            let project = self.project_of_env(env_path)?;
            project.next_focus(&project.environments[project.env_index(env_path)?])
        };
        // A bot's chat starts on the bot's settings, where none were picked.
        #[cfg(feature = "bots")]
        self.seed_bot_picks(env_path, agent);
        #[cfg(feature = "bots")]
        let mut extra = extra;
        #[cfg(feature = "bots")]
        if !show {
            self.bot_background_picks(env_path, agent, &mut extra);
        }
        let env = self.find_env_mut(env_path)?;
        let mut session = Session::new(id.clone(), title.clone(), agent);
        session.status = Status::Working;
        session.focus = focus;
        env.sessions.insert(0, session);
        #[cfg(feature = "bots")]
        self.bot_chat_started(env_path, &id);
        let env = self.find_env_mut(env_path)?;
        let making = env.making;
        // Read before the start takes the Swarm pick: called off, the prompt
        // goes back to the composer with it.
        let written = show.then(|| queued_from(env, text.clone()));
        let leads = take_swarm_pick(env, show);
        if let Some(prompt) = written {
            self.openings.push(super::preparing::Opening {
                env: env_path.to_path_buf(),
                id: id.clone(),
                prompt,
            });
            let tab = Tab::of(
                env_path,
                title,
                TabKind::Session {
                    agent,
                    id: id.clone(),
                },
            );
            self.open_session_tab(env_path, tab, visible, cx);
        }
        crate::telemetry::capture(
            crate::telemetry::events::SESSION_STARTED,
            &[("agent", agent.id())],
        );
        let env_path = env_path.to_path_buf();
        // Every way a session starts (the composer, automations, `arakun agent new`) passes here.
        // One still being made has no branch to rename: `folder_ready` asks then.
        if !making {
            self.name_after_first_prompt(&env_path, &text, agent, cx);
        }
        let thread = Thread::start_opening(agent, env_path.clone(), focus, making, cx);
        self.apply_env_settings(&env_path, agent, extra, &thread, cx);
        // One started in the background leaves the user's pick for theirs.
        if show && let Some(env) = self.find_env_mut(&env_path) {
            spend_picks(env, agent);
            // The bot's own show again for the next one.
            #[cfg(feature = "bots")]
            self.seed_bot_picks(&env_path, agent);
        }
        thread.update(cx, |t, cx| t.send(text, cx));
        self.attach(&env_path, &id, thread, window, cx);
        if leads {
            self.lead_swarm(&env_path, &id, true, cx);
        }
        self.save(cx);
        cx.notify();
        Some(id)
    }

    /// Gives a new session of `agent` the settings its environment remembers,
    /// with `extra` over them.
    fn apply_env_settings(
        &self,
        env_path: &Path,
        agent: AgentKind,
        extra: Vec<(Setting, String)>,
        thread: &Entity<Thread>,
        cx: &mut Context<Self>,
    ) {
        let settings = (agent == AgentKind::Droid)
            .then(|| self.draft_settings_for(env_path))
            .flatten();
        let mut picks = match self.find_env(env_path) {
            Some(env)
                if !matches!(
                    agent,
                    AgentKind::Droid | AgentKind::Registry(_) | AgentKind::Unknown(_)
                ) =>
            {
                next_picks(env, agent)
            }
            _ => Vec::new(),
        };
        if !extra.is_empty() {
            for (s, v) in extra {
                // The effort remembered went with the model remembered.
                picks.retain(|(d, _)| *d != s && !(s == Setting::Model && *d == Setting::Effort));
                picks.push((s, v));
            }
        }
        // The model first, also with nothing picked: an agent checks a
        // reasoning level against the model it is on, and would skip one that
        // only the remembered model has.
        picks.sort_by_key(|(s, _)| *s != Setting::Model);
        thread.update(cx, |t, cx| {
            // Queued until the session exists, then sent with `initialize_session`
            // (Droid) or one by one before the first prompt (the ACP agents).
            if let Some(settings) = &settings {
                for s in Setting::ALL {
                    let value = settings.get(s);
                    if !value.is_empty() {
                        t.set_setting(s, value, cx);
                    }
                }
            }
            for (s, value) in &picks {
                t.set_setting(*s, value, cx);
            }
        });
    }

    /// Hands the composer's session to `agent`, in the same tab and checkout: a
    /// session of `agent` takes its place, showing the conversation so far and
    /// told about it with the next prompt; the old agent stops.
    pub(super) fn continue_with(
        &mut self,
        agent: AgentKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env_path = self.env().path.clone();
        let Some(TabKind::Session {
            agent: from,
            id: old_id,
        }) = self
            .strip
            .tabs
            .get(self.composer_tab())
            .map(|t| t.kind.clone())
        else {
            return;
        };
        if from == agent || crate::headless::shown(&old_id) {
            return;
        }
        // The agent and its history are on the server: it hands the session
        // over there, and its answer moves the tab to the new one.
        if self.env().remote.is_some() {
            self.servers_continue_with(&env_path, &old_id, agent, cx);
            return;
        }
        let Some(ix) = self.env().session_index(&old_id) else {
            return;
        };
        // What the old agent never got goes to the new one as it was typed.
        let opening = self
            .active_thread(cx)
            .filter(|t| t.read(cx).is_opening())
            .map(|t| {
                let failed = matches!(
                    t.read(cx).opening_folder(),
                    Some(crate::agent::Folder::Failed(_))
                );
                (t.update(cx, |t, _| t.take_unsent()), failed)
            });
        let entries = self.session_entries(&env_path, &old_id, cx);
        let old = self.env_mut().sessions.remove(ix);
        let old_pid = self.phone_id(&env_path, &old_id).to_string();
        let mut agent_session = old.meta.as_ref().and_then(|m| m.session_id.clone());
        if let Some(live) = &old.live {
            let t = live.thread.read(cx);
            agent_session = t.meta().session_id.or(agent_session);
            if let Err(e) = write_transcript(&state::transcript_path(&old_id), &t.transcript(cx)) {
                eprintln!("arakun: could not save {old_id}: {e}");
            }
            report_failure(&live.thread, true, cx);
            live.thread.update(cx, |t, _| t.shutdown());
        }
        forget_alerts(&old_id);

        let id = new_session_id();
        self.rename_phone_session(&old_pid, &id);
        // A run from Linear follows its session: left on the old id it would
        // hold its slot for good and never hear how the work ends.
        if self.linear_runs.repoint(&old_id, &id) {
            self.linear_save();
        }
        self.automation_session_goes_on(&old_id, &id);
        let mut session = Session::new(id.clone(), old.title.clone(), agent);
        session.by_run = old.by_run;
        (session.added, session.removed) = (old.added, old.removed);
        session.ci_run = old.ci_run;
        session.watch = old.watch.clone();
        session.issue = old.issue.clone();
        session.bot = old.bot.clone();
        #[cfg(feature = "coderlabs")]
        {
            session.task = old.task.clone();
        }
        session.continues = old.continues.clone();
        session.focus = old.focus;
        let talked = entries
            .iter()
            .any(|e| matches!(&**e, crate::agent::Entry::User { .. }));
        let thread = if talked {
            session.continues.push(model::Earlier {
                id: old_id.to_string(),
                agent_session,
            });
            let linked = state::linked_path(&old_id);
            let markdown =
                crate::agent::notes::transcript_markdown(&old.title, from.label(), &entries);
            if let Err(e) = state::write_linked(&linked, &markdown) {
                eprintln!("arakun: could not write {}: {e}", linked.display());
            }
            let handoff = crate::agent::notes::handoff(
                from.label(),
                &old.title,
                &entries,
                &linked.to_string_lossy(),
                crate::agent::notes::HANDOFF_BUDGET,
            );
            Thread::continued(
                agent,
                env_path.clone(),
                old.title.to_string(),
                entries,
                handoff,
                session.focus,
                cx,
            )
        } else {
            // Nothing was said yet: a fresh session of `agent` and nothing to keep.
            let path = state::transcript_path(&old_id);
            cx.background_spawn(crate::guard::task(async move {
                let _ = std::fs::remove_file(path);
            }))
            .detach();
            let making = self.env().making;
            Thread::start_opening(agent, env_path.clone(), session.focus, making, cx)
        };
        drop(old);
        let env = self.env_mut();
        env.sessions.insert(ix, session);
        for tab in &mut self.strip.tabs {
            if matches!(&tab.kind, TabKind::Session { id: tid, .. } if *tid == old_id) {
                tab.kind = TabKind::Session {
                    agent,
                    id: id.clone(),
                };
            }
        }
        self.apply_env_settings(&env_path, agent, Vec::new(), &thread, cx);
        spend_picks(self.env_mut(), agent);
        let (unsent, retry) = opening.unwrap_or_default();
        if let Some(o) = self.openings.iter_mut().find(|o| o.id == old_id) {
            o.id = id.clone();
        }
        self.attach(&env_path, &id, thread.clone(), window, cx);
        thread.update(cx, |t, cx| {
            for text in unsent {
                t.send(text, cx);
            }
        });
        if retry {
            self.make_folder(&env_path, window, cx);
        }
        self.save_transcript(&env_path, &id, cx);
        self.note_active_tab(cx);
        self.save(cx);
        cx.notify();
    }

    /// Opens a session from the list in a tab (reusing its tab if it has one).
    pub(super) fn open_session(
        &mut self,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env = self.env_mut();
        let Some(i) = env.session_index(&id) else {
            return;
        };
        let s = &env.sessions[i];
        let tab = Tab::of(
            &env.path,
            s.title.clone(),
            TabKind::Session {
                agent: s.agent,
                id: id.clone(),
            },
        );
        let strip = &mut self.strip;
        strip.active_tab = match strip.session_tab(&id) {
            Some(t) => t,
            None => {
                crate::telemetry::count(crate::telemetry::Counter::SessionResumed);
                // The environment's only tab, a blank one, turns into the session.
                let mut own = strip
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.env == tab.env);
                match (own.next(), own.next()) {
                    (Some((only, t)), None) if matches!(t.kind, TabKind::NewSession) => {
                        strip.tabs[only] = tab;
                        only
                    }
                    _ => strip.add(tab),
                }
            }
        };
        self.note_active_tab(cx);
        self.ensure_active_live(window, cx);
        self.save(cx);
        cx.notify();
    }

    /// Stops what the session in front does: its turn, or its start, which
    /// gives the prompt back.
    pub(super) fn cancel_active(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(thread) = self.active_thread(cx) else {
            return false;
        };
        if thread.read(cx).is_starting()
            && let Some(id) = self.active_session_id()
        {
            let path = self.env().path.clone();
            self.call_off(&path, &id, window, cx);
            return true;
        }
        let busy = thread.read(cx).is_busy();
        if busy {
            thread.update(cx, |t, cx| t.cancel(cx));
        }
        busy
    }

    // ---- settings before the first message ---------------------------------

    /// Fetches the ACP registry when a day old, then loads Droid's defaults and
    /// model list off the main thread; the list is cached, so Droid is only
    /// asked when the cache is missing or old. Codex's, Devin's, Grok Build's and
    /// Antigravity's options expire the same way; Claude's and OpenCode's are
    /// only asked when none of their sessions has reported them yet.
    pub(super) fn warm_droid_catalog(&mut self, cx: &mut Context<Self>) {
        let droid = catalog::droid_native();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(crate::guard::task(async {
                crate::agent::registry::refresh()
            }))
            .await;
            let _ = this.update(cx, |_, cx| cx.notify());
            if droid {
                cx.background_spawn(crate::guard::task_or_default(async { catalog::refresh() }))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }
            cx.background_spawn(crate::guard::task(async { catalog::refresh_claude() }))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_spawn(crate::guard::task(async { catalog::refresh_opencode() }))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_spawn(crate::guard::task(async { catalog::refresh_codex() }))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_spawn(crate::guard::task(async { catalog::refresh_devin() }))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_spawn(crate::guard::task(async { catalog::refresh_grok_build() }))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_spawn(crate::guard::task(async { catalog::refresh_antigravity() }))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The settings the next native Droid session of the visible environment
    /// starts with: Droid's defaults plus what was picked on the New session tab.
    /// Values Droid would reject (an unknown model) are left empty.
    pub(super) fn draft_settings(&self) -> Option<NativeSettings> {
        if !self.has_projects() {
            return None;
        }
        self.draft_settings_for(&self.env().path)
    }

    /// The Droid settings picked on an environment's New session tab, over the defaults.
    pub(super) fn draft_settings_for(&self, env_path: &Path) -> Option<NativeSettings> {
        let env = self.find_env(env_path)?;
        model_default::droid_settings(&next_picks(env, AgentKind::Droid))
    }

    /// The session the composer writes to, when it is running.
    pub(super) fn composer_thread(&self) -> Option<Entity<Thread>> {
        if !self.has_projects() {
            return None;
        }
        let env = self.env();
        let Some(TabKind::Session { id, .. }) =
            self.strip.tabs.get(self.composer_tab()).map(|t| &t.kind)
        else {
            return None;
        };
        env.sessions[env.session_index(id)?]
            .live
            .as_ref()
            .map(|l| l.thread.clone())
    }

    /// The agent of the composer's session, or the one picked for the next session.
    pub(super) fn composer_agent(&self) -> AgentKind {
        let env = self.env();
        match self.strip.tabs.get(self.composer_tab()).map(|t| &t.kind) {
            Some(TabKind::Session { agent, .. }) => *agent,
            _ => env.agent,
        }
    }

    pub(super) fn composer_in_session(&self) -> bool {
        self.composer_session_id().is_some()
    }

    /// The session the composer writes to, once it has one.
    pub(super) fn composer_session_id(&self) -> Option<SharedString> {
        match self.strip.tabs.get(self.composer_tab()).map(|t| &t.kind) {
            Some(TabKind::Session { id, .. }) => Some(id.clone()),
            _ => None,
        }
    }

    /// A setting's value and choices: the running session's, or what the next
    /// session of this environment starts with.
    pub(super) fn setting_choices(
        &self,
        s: Setting,
        cx: &gpui::App,
    ) -> Option<(String, Vec<SettingOption>)> {
        if let Some(thread) = self.composer_thread() {
            let thread = thread.read(cx);
            let own = thread.setting(s).filter(|(_, o)| !o.is_empty());
            // A session whose agent is still starting, or a restored one that
            // has not sent a prompt yet, offers the cached models meanwhile.
            // Only models: reasoning levels depend on the model.
            if own.is_none() && s == Setting::Model {
                let cached = self.draft_choices(&self.env().path, self.composer_agent(), s);
                return thread.setting_before_connect(s, cached);
            }
            return own;
        }
        if !self.has_projects() || self.composer_in_session() {
            return None;
        }
        self.draft_choices(&self.env().path, self.env().agent, s)
    }

    /// What the next `agent` session of the environment at `env_path` starts with
    /// for a setting, and its choices.
    pub(super) fn draft_choices(
        &self,
        env_path: &Path,
        agent: AgentKind,
        s: Setting,
    ) -> Option<(String, Vec<SettingOption>)> {
        let env = self.find_env(env_path)?;
        // A server's session starts on what that server offers, not this
        // machine's catalogs.
        if env.remote.is_some() {
            return self.server_draft_choices(env, agent, s);
        }
        model_default::choices(agent, &next_picks(env, agent), s)
    }

    /// The label a chip shows for a setting's value.
    pub(super) fn setting_value_label(&self, s: Setting, cx: &gpui::App) -> Option<String> {
        if let Some(thread) = self.composer_thread() {
            return thread.read(cx).setting_label(s);
        }
        let (current, options) = self.setting_choices(s, cx)?;
        if self.env().remote.is_some() {
            return Some(crate::agent::acp_label(s, &current, &options));
        }
        Some(match self.env().agent {
            AgentKind::Droid => {
                let settings = self.draft_settings()?;
                if settings.get(s).is_empty() {
                    t!("session-setting-default").to_string()
                } else {
                    crate::agent::setting_label(&settings, &catalog::current().models, s)
                }
            }
            AgentKind::Claude
            | AgentKind::OpenCode
            | AgentKind::Codex
            | AgentKind::Devin
            | AgentKind::GrokBuild
            | AgentKind::Antigravity
            | AgentKind::WorkersAi
            | AgentKind::Registry(_)
            | AgentKind::Unknown(_) => crate::agent::acp_label(s, &current, &options),
        })
    }

    /// Picks a setting for the composer's session, or for the next one. Either way
    /// the environment remembers it, so its next session starts the same, unless
    /// the agent has a default model: then a running session keeps it to itself.
    pub(super) fn choose_setting(&mut self, s: Setting, value: &str, cx: &mut Context<Self>) {
        let agent = self.composer_agent();
        // Picking the model a running session is on: the next session gets
        // its reasoning level too. Another session may have left the
        // environment a different model, and that pick would then clear it.
        let live_effort = (s == Setting::Model && self.composer_thread().is_some())
            .then(|| {
                let on = |s| self.setting_choices(s, cx).map(|(v, _)| v);
                on(Setting::Model)
                    .is_some_and(|m| m == value)
                    .then(|| on(Setting::Effort))
                    .flatten()
            })
            .flatten()
            .filter(|v| !v.is_empty());
        if let Some(thread) = self.composer_thread() {
            thread.update(cx, |t, cx| t.set_setting(s, value, cx));
        } else if self.composer_in_session() {
            return;
        }
        if self.has_projects()
            && !(self.composer_thread().is_some()
                && self.pick_stays_in_session(&self.env().path, agent, s))
        {
            let path = self.env().path.clone();
            self.remember_setting(&path, agent, s, value, cx);
            if let Some(effort) = live_effort {
                self.remember_setting(&path, agent, Setting::Effort, &effort, cx);
            }
        }
        cx.notify();
    }

    /// Whether a pick made in a running session is not remembered for the next
    /// one, which starts on the agent's default model.
    pub(super) fn pick_stays_in_session(
        &self,
        env_path: &Path,
        agent: AgentKind,
        s: Setting,
    ) -> bool {
        matches!(s, Setting::Model | Setting::Effort)
            && self
                .find_env(env_path)
                .is_some_and(|env| model_default::picks_are_spent(env, agent))
    }

    /// Sets what new sessions of `agent` start on, or clears it.
    pub(super) fn set_model_default(
        &mut self,
        agent: AgentKind,
        default: Option<crate::settings::ModelDefault>,
        cx: &mut Context<Self>,
    ) {
        // A failed write is logged, and the default holds for this run.
        let _ = crate::settings::set_model_default(agent, default);
        self.model_default_changed(agent, cx);
    }

    /// A new default counts everywhere at once: what the environments
    /// remember for `agent` goes.
    pub(super) fn model_default_changed(&mut self, agent: AgentKind, cx: &mut Context<Self>) {
        for env in self.projects.iter_mut().flat_map(|p| &mut p.environments) {
            spend_picks(env, agent);
        }
        self.save(cx);
        cx.notify();
    }

    /// The default the model menu can set for `agent`: what it shows now.
    /// `None` on a server, and before the agent's models are known.
    pub(super) fn default_on_offer(
        &self,
        agent: AgentKind,
        cx: &gpui::App,
    ) -> Option<crate::settings::ModelDefault> {
        if !model_default::supported(agent) || !self.has_projects() || self.env().remote.is_some() {
            return None;
        }
        let (model, _) = self.agent_choices(agent, Setting::Model, cx)?;
        if model.is_empty() {
            return None;
        }
        // A session says what it is on. Before one, a level nobody picked is
        // left to the agent.
        let reasoning = if agent == self.composer_agent() && self.composer_thread().is_some() {
            self.setting_choices(Setting::Effort, cx).map(|(v, _)| v)
        } else {
            next_picks(self.env(), agent)
                .into_iter()
                .find(|(s, _)| *s == Setting::Effort)
                .map(|(_, v)| v)
        }
        .filter(|v| !v.is_empty());
        Some(crate::settings::ModelDefault { model, reasoning })
    }

    /// What the next `agent` session of the environment at `env_path` starts with.
    pub(super) fn remember_setting(
        &mut self,
        env_path: &Path,
        agent: AgentKind,
        s: Setting,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        // The value the menu shows: an agent still on its default model has
        // none in its draft.
        let shown = self.draft_choices(env_path, agent, s).map(|(v, _)| v);
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        // What OpenCode takes from the pick made anywhere, until this
        // environment has a model of its own. A server's models are its own:
        // they neither come from nor go to this machine's picks.
        let local_opencode = agent == AgentKind::OpenCode && env.remote.is_none();
        let inherited = local_opencode.then(|| next_picks(env, agent));
        let draft = agent_draft_mut(env, agent);
        put_in_draft(
            draft,
            shown.as_deref(),
            inherited.unwrap_or_default(),
            s,
            value,
        );
        // Other environments' next OpenCode sessions start on this model too.
        // With a default they start on that.
        if local_opencode
            && matches!(s, Setting::Model | Setting::Effort)
            && !model_default::picks_are_spent(env, agent)
        {
            let model_settings = next_picks(env, agent)
                .into_iter()
                .filter(|(d, _)| matches!(d, Setting::Model | Setting::Effort));
            catalog::remember_opencode_pick(model_settings.collect());
        }
        self.save(cx);
    }

    /// A setting's value and choices for `agent`: the composer's own, or what
    /// the environment's next session of another agent starts with.
    pub(super) fn agent_choices(
        &self,
        agent: AgentKind,
        s: Setting,
        cx: &gpui::App,
    ) -> Option<(String, Vec<SettingOption>)> {
        // An agent without levels (Droid before its catalog loads) has no choices.
        let choices = if agent == self.composer_agent() {
            self.setting_choices(s, cx)
        } else if self.has_projects() {
            self.draft_choices(&self.env().path, agent, s)
        } else {
            None
        };
        choices.filter(|(_, o)| !o.is_empty())
    }

    /// The label of `agent`'s value for a setting, as `setting_value_label`.
    pub(super) fn agent_value_label(
        &self,
        agent: AgentKind,
        s: Setting,
        cx: &gpui::App,
    ) -> Option<String> {
        if agent == self.composer_agent() {
            return self.setting_value_label(s, cx);
        }
        let (current, options) = self.agent_choices(agent, s, cx)?;
        // Droid's short model name, as its chip shows it.
        if agent == AgentKind::Droid
            && self.env().remote.is_none()
            && let Some(settings) = self.draft_settings()
        {
            return Some(if settings.get(s).is_empty() {
                t!("session-setting-default").into()
            } else {
                crate::agent::setting_label(&settings, &catalog::current().models, s)
            });
        }
        let label = crate::agent::acp_label(s, &current, &options);
        Some(if label.is_empty() {
            t!("session-setting-default").into()
        } else {
            label
        })
    }

    /// Whether the composer may move to another agent: a session another
    /// process runs can't be handed over from here.
    pub(super) fn can_switch_agent(&self) -> bool {
        !matches!(
            self.strip.tabs.get(self.composer_tab()).map(|t| &t.kind),
            Some(TabKind::Session { id, .. }) if crate::headless::shown(id)
        )
    }

    /// Moves the composer to `agent`: the next session's agent on the New
    /// session tab, or a hand-over of the running one.
    pub(super) fn switch_agent(
        &mut self,
        agent: AgentKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if agent == self.composer_agent() || !self.can_switch_agent() {
            return;
        }
        if self.composer_in_session() {
            self.continue_with(agent, window, cx);
        } else {
            self.env_mut().agent = agent;
            model::set_default_agent(agent);
            self.save(cx);
        }
        cx.notify();
    }

    /// Picks a setting of `agent`. For another agent than the composer's it is
    /// remembered, so the switch to that agent starts with it. Only a model
    /// pick switches a running session: handing it over stops its agent, which
    /// a click meant for reasoning or fast mode should not do.
    pub(super) fn pick_setting(
        &mut self,
        agent: AgentKind,
        s: Setting,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if agent == self.composer_agent() {
            self.choose_setting(s, value, cx);
            return;
        }
        if !self.has_projects() || !self.can_switch_agent() {
            return;
        }
        let path = self.env().path.clone();
        self.remember_setting(&path, agent, s, value, cx);
        if s == Setting::Model || !self.composer_in_session() {
            self.switch_agent(agent, window, cx);
        }
        cx.notify();
    }

    /// Back to `agent`'s defaults (the user's, else its own), for the composer's
    /// session (when it is `agent`'s) and the next ones.
    pub(super) fn reset_settings(&mut self, agent: AgentKind, cx: &mut Context<Self>) {
        if !self.has_projects() {
            return;
        }
        {
            // Only what the model menu shows; the permission level stays.
            agent_draft_mut(self.env_mut(), agent)
                .retain(|(s, _)| !matches!(s, Setting::Model | Setting::Effort | Setting::Fast));
            if agent == AgentKind::OpenCode {
                catalog::remember_opencode_pick(Vec::new());
            }
        }
        self.save(cx);
        // A server's session keeps what it is on: the defaults below are
        // this machine's, not the server's.
        if let Some(thread) = self
            .composer_thread()
            .filter(|t| agent == self.composer_agent() && !t.read(cx).is_remote())
        {
            let own = model_default::usable(agent).map(|d| {
                let mut picks = Vec::new();
                model_default::fill(&mut picks, &d);
                picks
            });
            let mut defaults: Vec<(Setting, String)> = match agent {
                AgentKind::Droid => {
                    let d = &catalog::current().defaults;
                    [Setting::Model, Setting::Effort]
                        .into_iter()
                        .map(|s| (s, d.get(s).to_string()))
                        .filter(|(_, v)| !v.is_empty())
                        .collect()
                }
                AgentKind::Claude
                | AgentKind::Codex
                | AgentKind::Devin
                | AgentKind::GrokBuild
                | AgentKind::Antigravity => {
                    let options = match agent {
                        AgentKind::Claude => catalog::claude_options(),
                        AgentKind::Codex => catalog::codex_options(),
                        AgentKind::Devin => catalog::devin_options(),
                        AgentKind::GrokBuild => catalog::grok_build_options(),
                        _ => catalog::antigravity_options(),
                    };
                    [Setting::Model, Setting::Effort, Setting::Fast]
                        .into_iter()
                        .filter_map(|s| {
                            Some((s, crate::agent::acp_option(&options, s)?.current.clone()))
                        })
                        .collect()
                }
                // OpenCode's default model; its reasoning follows.
                AgentKind::OpenCode => {
                    crate::agent::acp_option(&catalog::opencode_options(), Setting::Model)
                        .map(|o| (Setting::Model, o.current.clone()))
                        .into_iter()
                        .collect()
                }
                AgentKind::WorkersAi => crate::agent::workers_ai::draft_options(&[])
                    .into_iter()
                    .map(|o| {
                        (
                            if o.category.as_deref() == Some("model") {
                                Setting::Model
                            } else {
                                Setting::Effort
                            },
                            o.current,
                        )
                    })
                    .collect(),
                // Nothing cached to go back to.
                AgentKind::Registry(_) | AgentKind::Unknown(_) => Vec::new(),
            };
            let has_own = own.is_some();
            if let Some(own) = own {
                model_default::drop_picks(&mut defaults);
                defaults.splice(0..0, own);
            }
            thread.update(cx, |t, cx| {
                let mut moved = false;
                for (s, v) in defaults {
                    let Some((current, _)) = t.setting(s) else {
                        continue;
                    };
                    // Another model may bring a reasoning level of its own.
                    if current != v || (has_own && moved && s == Setting::Effort) {
                        t.set_setting(s, &v, cx);
                        moved |= s == Setting::Model;
                    }
                }
            });
        }
        cx.notify();
    }

    /// Shift+Tab: the next permission level (Claude's mode, Droid's autonomy).
    pub(super) fn cycle_permissions(&mut self, cx: &mut Context<Self>) {
        let s = match self.composer_agent() {
            AgentKind::Droid if self.setting_choices(Setting::Autonomy, cx).is_some() => {
                Setting::Autonomy
            }
            _ => Setting::Mode,
        };
        let Some((current, options)) = self.setting_choices(s, cx) else {
            return;
        };
        let options: Vec<_> = options
            .into_iter()
            .filter(|o| o.disabled.is_none())
            .collect();
        let Some(next) = options
            .iter()
            .position(|o| o.id == current)
            .map(|i| &options[(i + 1) % options.len()])
            .or(options.first())
        else {
            return;
        };
        self.flash(format!("{}: {}", s.label(), next.name), cx);
        let id = next.id.clone();
        self.choose_setting(s, &id, cx);
    }

    // ---- questions read aloud ----------------------------------------------------

    /// Reads a session's new AskUser question aloud once, even while the session is on
    /// screen, and stops reading a question that was answered or dismissed.
    #[cfg(feature = "voice")]
    fn speak_question(
        &mut self,
        env_path: &Path,
        id: &SharedString,
        thread: &Entity<Thread>,
        cx: &mut Context<Self>,
    ) {
        let pending = thread
            .read(cx)
            .pending_question()
            .map(|q| (q.tool_call_id.clone(), q.questions.clone()));
        let last = SPOKEN.with(|s| s.borrow().get(id.as_ref()).cloned());
        if last.as_deref() == pending.as_ref().map(|(key, _)| key.as_str()) {
            return;
        }
        if let Some(old) = &last {
            crate::voice::cancel(old);
        }
        let Some((key, questions)) = pending else {
            SPOKEN.with(|s| s.borrow_mut().remove(id.as_ref()));
            return;
        };
        SPOKEN.with(|s| s.borrow_mut().insert(id.to_string(), key.clone()));
        if !crate::voice::settings().enabled {
            return;
        }
        let title = self
            .find_env(env_path)
            .and_then(|e| e.session_index(id).map(|i| e.sessions[i].title.to_string()))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| thread.read(cx).title().to_string());
        let text = crate::voice::question_text(&title, &questions);
        crate::voice::speak(key, text);
    }

    // ---- desktop notifications ---------------------------------------------
    /// One desktop notification when a session the user is not looking at finishes a
    /// turn, wants an answer, or fails.
    pub(super) fn notify_desktop(
        &mut self,
        env_path: &Path,
        id: &SharedString,
        thread: &Entity<Thread>,
        ev: &ThreadEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let t = thread.read(cx);
        let (kind, body): (Kind, String) = match ev {
            ThreadEvent::Finished { stop_reason } => match stop_reason.as_str() {
                "cancelled" => return,
                "error" => (Kind::Error, error_text(t)),
                // Work left running past the turn: done once it settles.
                _ if !ev.is_done(t.in_background()) => return,
                _ => (Kind::Done, t!("session-notify-finished").into()),
            },
            ThreadEvent::Settled => (Kind::Done, t!("session-notify-finished").into()),
            ThreadEvent::NeedsPermission => (Kind::Input, desktop_input_text(t)),
            ThreadEvent::StatusChanged if t.needs_install().is_some() => {
                (Kind::Input, error_text(t))
            }
            ThreadEvent::StatusChanged if matches!(t.status(), ThreadStatus::Error(_)) => {
                (Kind::Error, error_text(t))
            }
            ThreadEvent::StatusChanged => {
                // Back at work: the next turn end or question notifies again.
                if t.status() == ThreadStatus::Working {
                    NOTIFIED.with(|n| n.borrow_mut().remove(id.as_ref()));
                }
                return;
            }
            _ => return,
        };
        #[cfg(feature = "bots")]
        if self.bot_stays_quiet(env_path, id, kind, t) {
            return;
        }
        // A session with an opener tells that opener (`arakun agent wait`),
        // not the person. A question waits on its openers while one works,
        // for its grace at most (`release_questions`). Read from their state
        // now: the nest the last draw left is old in a hidden window.
        if self.live_nest(id).is_some() {
            if kind != Kind::Input {
                // Screen readers still hear a failure: in its captain's Swarm
                // section only a dot turns red. Once, as the notice below.
                let first = kind == Kind::Error
                    && NOTIFIED.with(|n| n.borrow_mut().insert(id.to_string(), kind) != Some(kind));
                if first {
                    let agent = t.kind().label().to_string();
                    let place = self.place_of(env_path);
                    let spoken = super::island::session_spoken(kind, &agent, place.as_deref());
                    self.announce(spoken, cx);
                }
                return;
            }
            // At a new question its status still says what it did before.
            let waited = self
                .find_env(env_path)
                .and_then(|e| e.sessions.get(e.session_index(id)?))
                .map_or(0, |s| s.waited());
            if self.question_held(id, waited) {
                return self.hold_question(env_path, id, window, cx);
            }
        }
        // A failing turn reports both a status change and its end; one notice is enough.
        let repeated = NOTIFIED.with(|n| n.borrow_mut().insert(id.to_string(), kind) == Some(kind));
        if repeated {
            return;
        }
        let title = self
            .find_env(env_path)
            .and_then(|e| e.session_index(id).map(|i| e.sessions[i].title.clone()))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| t.title());
        // Phones hear when the user is away from the computer (the away rule
        // in `Notifier`); the desktop, when the session is not the one on screen.
        let pid = self.phone_id(env_path, id);
        let env = self.find_env(env_path).map(|e| e.name.to_string());
        let secs = (kind == Kind::Done)
            .then(|| notify::turn_secs(t.entries()))
            .flatten();
        let phone_body = phone_text(
            kind,
            matches!(ev, ThreadEvent::NeedsPermission),
            &body,
            t.entries(),
            t.pending_permission(),
            t.pending_question(),
        );
        // What the phone may answer from the notice, without opening the
        // session: `ask` for the iOS and Android apps, `reply` for the phone page.
        let ask = matches!(ev, ThreadEvent::NeedsPermission)
            .then(|| notify::ask(t.pending_permission(), t.pending_question()))
            .flatten();
        let reply = matches!(ev, ThreadEvent::NeedsPermission)
            .then(|| notify::reply(t.pending_permission(), t.pending_question()))
            .flatten();
        self.notify_phones(
            &pid,
            kind,
            &title,
            &phone_body,
            &env.unwrap_or_default(),
            secs,
            ask,
            reply,
            window,
            cx,
        );
        let at_computer = window.is_window_active();
        let visible = at_computer
            && self.has_projects()
            && self.env().path == env_path
            && self.active_session_id().as_ref() == Some(id);
        // Screen readers hear it for the session on screen too: there the
        // status only changes a dot's color.
        let place = (!visible).then(|| self.place_of(env_path)).flatten();
        let agent = thread.read(cx).kind().label().to_string();
        self.announce(
            super::island::session_spoken(kind, &agent, place.as_deref()),
            cx,
        );
        if visible {
            return;
        }
        // The island says more (model, last reply); the desktop only stands in for it.
        let alert = self.session_alert(id, thread, kind, &title, cx);
        let muted = self.is_muted(env_path, id, alert.kind);
        if !self.show_alert(alert, cx) && !muted {
            send_notification(id, &title, &body, kind == Kind::Error, cx);
        }
    }

    /// Writes a live session's transcript in the background. A server's
    /// transcript stays on the server.
    pub(super) fn save_transcript(&mut self, env_path: &Path, id: &str, cx: &mut Context<Self>) {
        if self.find_env(env_path).is_some_and(|e| e.remote.is_some()) {
            return;
        }
        let Some(thread) = self
            .session_mut(env_path, id)
            .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()))
        else {
            return;
        };
        let (path, transcript) = (state::transcript_path(id), thread.read(cx).transcript(cx));
        cx.background_spawn(crate::guard::task(async move {
            if let Err(e) = write_transcript(&path, &transcript) {
                eprintln!("arakun: could not save {}: {e}", path.display());
            }
        }))
        .detach();
    }

    /// Where an environment is, as people say it: "arakun/bold-valley".
    pub(super) fn place_of(&self, env_path: &Path) -> Option<String> {
        let project = self.project_of_env(env_path)?;
        let env = project.environments.iter().find(|e| e.path == env_path)?;
        Some(format!("{}/{}", project.name, env.name))
    }

    pub(super) fn find_env(&self, path: &Path) -> Option<&model::Environment> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .find(|e| e.path == path)
    }

    // ---- session actions -------------------------------------------------

    /// A forked or rewound copy of a session, listed next to its source and opened in a tab.
    fn add_forked_session(
        &mut self,
        env_path: &Path,
        meta: crate::agent::SessionMeta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = new_session_id();
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        let title: SharedString = meta.title.clone().into();
        let agent = meta.agent;
        let mut session = Session::new(id.clone(), title.clone(), agent);
        session.meta = Some(meta);
        env.sessions.insert(0, session);
        let visible = self.has_projects() && self.env().path == env_path;
        if visible {
            self.open_session(id, window, cx);
        } else {
            // Forked from a session of another environment: its tab waits there.
            self.strip
                .add(Tab::of(env_path, title, TabKind::Session { agent, id }));
            self.save(cx);
            cx.notify();
        }
    }

    pub(super) fn rename_session(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        let Some(new_title) = session_title(title).filter(|_| self.has_projects()) else {
            return;
        };
        let title: &str = &new_title;
        let env = self.env_mut();
        let Some(i) = env.session_index(id) else {
            return;
        };
        let session = &mut env.sessions[i];
        // `meta` keeps the agent's title: `ensure_live` spots the difference and
        // passes the rename on the next time the session starts.
        session.title = new_title.clone();
        let thread = session.live.as_ref().map(|l| l.thread.clone());
        if let Some(i) = self.strip.session_tab(id) {
            self.strip.tabs[i].title = new_title.clone();
        }
        if let Some(thread) = thread {
            thread.update(cx, |t, cx| t.rename(title, cx));
        }
        self.save(cx);
        cx.notify();
    }

    /// Fork or compact a native Droid session; the session opens in a tab so the
    /// result is on screen, and the request waits there until Droid is ready.
    pub(super) fn session_action(
        &mut self,
        id: SharedString,
        fork: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_session(id.clone(), window, cx);
        // open_session restores off the main thread, so a closed session has
        // no live thread yet and the request would vanish. Restore it now.
        let path = self.env().path.clone();
        self.ensure_live(&path, &id, window, cx);
        let env = self.env();
        let Some(thread) = env
            .session_index(&id)
            .and_then(|i| env.sessions[i].live.as_ref())
            .map(|l| l.thread.clone())
        else {
            return;
        };
        thread.update(cx, |t, cx| {
            if fork {
                t.fork(cx)
            } else {
                t.compact(None, cx)
            }
        });
    }

    /// Takes a session off arakun's list (its tab too). Droid's own copy stays.
    pub(super) fn remove_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_projects() {
            return;
        }
        // Closing its tab may bring another environment on screen: the session
        // is taken off the one that was on screen when this was asked.
        let path = self.env().path.clone();
        while let Some(i) = self.strip.session_tab(id) {
            self.discard_tab(i, window, cx);
        }
        let pid = self.phone_id(&path, id).to_string();
        let removed = self
            .find_env_mut(&path)
            .and_then(|env| env.session_index(id).map(|i| env.sessions.remove(i)));
        if removed.is_some() {
            self.forget_phone_sessions(&[pid]);
        }
        self.forget_sessions(removed.into_iter().collect(), window, cx);
        self.save(cx);
        cx.notify();
    }

    /// Stops sessions taken off the list and deletes what they left on disk:
    /// their transcripts, the transcripts of the sessions they continue, and
    /// the notes linked from either. Otherwise private chats outlive the
    /// environment or project the user removed.
    pub(super) fn forget_sessions(
        &mut self,
        sessions: Vec<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_sessions_keeping(sessions, &Default::default(), window, cx);
    }

    /// `forget_sessions`, keeping the files of `kept`: the ids of sessions
    /// still listed, and of those they continue.
    pub(super) fn forget_sessions_keeping(
        &mut self,
        sessions: Vec<Session>,
        kept: &std::collections::HashSet<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removed: Vec<String> = sessions.iter().map(|s| s.id.to_string()).collect();
        self.openings
            .retain(|o| !removed.iter().any(|id| *id == *o.id));
        self.linear_sessions_removed(&removed, window, cx);
        self.automation_sessions_removed(&removed, window, cx);
        for live in sessions.iter().filter_map(|s| s.live.as_ref()) {
            report_failure(&live.thread, true, cx);
            live.thread.update(cx, |t, _| t.shutdown());
        }
        let (own, ids) = files_to_forget(&sessions, kept);
        discard_session_files(own, ids, cx);
        // The starts they asked for go with them, and a worker among them
        // gave its place in its swarm back.
        for id in &removed {
            self.start_queue.forget(id);
        }
        self.swarm_changed(window, cx);
    }

    /// Droid session ids arakun already lists, in any environment.
    pub(super) fn known_agent_ids(&self) -> std::collections::HashSet<String> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .flat_map(|s| {
                let own = s.meta.as_ref().and_then(|m| m.session_id.clone());
                own.into_iter()
                    .chain(s.continues.iter().filter_map(|c| c.agent_session.clone()))
            })
            .collect()
    }

    pub(super) fn import_agent_sessions(
        &mut self,
        found: Vec<catalog::AgentSession>,
        cx: &mut Context<Self>,
    ) {
        if !self.has_projects() || found.is_empty() {
            return;
        }
        let known = self.known_agent_ids();
        let env = self.env_mut();
        let mut found = found;
        found.retain(|d| !known.contains(&d.id));
        found.sort_by_key(|a| a.updated);
        for d in found {
            let mut session = Session::new(new_session_id(), d.title.clone().into(), d.agent);
            session.updated = d.updated;
            session.meta = Some(crate::agent::SessionMeta {
                agent: d.agent,
                session_id: Some(d.id),
                title: d.title,
                cwd: d.cwd,
                created: d.updated,
                updated: d.updated,
                pr: None,
                seat: None,
                seat_key: None,
                focus: crate::agent::Focus::Code,
                settings: Default::default(),
            });
            env.sessions.insert(0, session);
        }
        self.save(cx);
        cx.notify();
    }

    /// Writes every live transcript; called before the window goes away. When
    /// arakun is restarting, turns cut off are marked to go on in the next one,
    /// told what the restart stopped, and their sessions are listed so it
    /// reopens them at once.
    pub(super) fn save_transcripts(&self, cx: &gpui::App) {
        let mut resume = Vec::new();
        for env in self.projects.iter().flat_map(|p| &p.environments) {
            // A server keeps its own sessions' transcripts, and an environment
            // that is still being made is not listed next time.
            if env.remote.is_some() || env.making {
                continue;
            }
            for s in env
                .sessions
                .iter()
                .filter(|s| !crate::headless::shown(&s.id))
            {
                if let Some(live) = &s.live {
                    let thread = live.thread.read(cx);
                    let mut t = thread.transcript(cx);
                    if self.restarting
                        && resume_after_restart(
                            &mut t,
                            thread.keeps_agent(),
                            &thread.cut_off(),
                            self.restart_cut.map(|c| c.line()).as_deref(),
                        )
                    {
                        resume.push(s.id.to_string());
                    }
                    let _ = write_transcript(&state::transcript_path(&s.id), &t);
                }
            }
        }
        if self.restarting {
            let _ = crate::durable::write(
                &state::resume_path(),
                &serde_json::to_vec(&resume).unwrap_or_default(),
            );
        }
    }

    /// After `arakun restart`: brings back the sessions whose turns it cut off,
    /// so they go on without being opened first.
    pub(super) fn resume_after_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = state::resume_path();
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let _ = std::fs::remove_file(&path);
        let ids: Vec<String> = serde_json::from_slice(&bytes).unwrap_or_default();
        for id in ids {
            let env_path = self
                .projects
                .iter()
                .flat_map(|p| &p.environments)
                .find(|e| e.session_index(&id).is_some())
                .map(|e| e.path.clone());
            if let Some(env_path) = env_path {
                self.ensure_live_soon(&env_path, &id, window, cx);
            }
        }
    }
}

/// The live sessions out of use for [`IDLE_LIMIT`] at `now`. `since` keeps when
/// each was first seen idle; one in use, or no longer live, starts over.
fn idle_past_limit(
    since: &mut HashMap<SessionKey, Instant>,
    live: Vec<(SessionKey, bool)>,
    now: Instant,
) -> Vec<SessionKey> {
    let idle: Vec<SessionKey> = live
        .into_iter()
        .filter_map(|(key, in_use)| (!in_use).then_some(key))
        .collect();
    since.retain(|key, _| idle.contains(key));
    idle.into_iter()
        .filter(|key| {
            let start = *since.entry(key.clone()).or_insert(now);
            now.saturating_duration_since(start) >= IDLE_LIMIT
        })
        .collect()
}

/// Marks a transcript `arakun restart` saves to go on by itself in the next
/// arakun, told `why` it was cut off and what it stopped; false when the
/// session had nothing running. Commands left in the background stop too, and
/// their end would have woken the agent, so `keeps_agent` resumes it as well.
fn resume_after_restart(
    t: &mut crate::agent::Transcript,
    keeps_agent: bool,
    cut_off: &[String],
    why: Option<&str>,
) -> bool {
    if !t.interrupted && !keeps_agent {
        return false;
    }
    t.interrupted = true;
    t.resume = true;
    t.restart_note = Thread::restart_note(cut_off, why);
    true
}

thread_local! {
    /// The last desktop notice per session, so one event is announced once.
    static NOTIFIED: RefCell<HashMap<String, Kind>> = RefCell::new(HashMap::new());
    /// The AskUser question last read aloud per session, by tool call id.
    #[cfg(feature = "voice")]
    static SPOKEN: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// What a phone is told: the agent's words, the command or the question. An error
/// or an install notice keeps the desktop's `short` text.
fn phone_text(
    kind: Kind,
    needs_input: bool,
    short: &str,
    entries: &[std::sync::Arc<crate::agent::Entry>],
    permission: Option<&crate::agent::PermissionRequest>,
    question: Option<&crate::agent::AskUserRequest>,
) -> String {
    match kind {
        Kind::Done => notify::finished_body(entries),
        Kind::Input if needs_input => notify::input_body(entries, permission, question),
        _ => short.to_string(),
    }
}

/// The short line the desktop shows for a session that waits for the user.
fn desktop_input_text(t: &Thread) -> String {
    if let Some(p) = t.pending_permission() {
        if p.plan.is_some() {
            t!("session-notify-plan").to_string()
        } else {
            t!("session-notify-permission", tool = &p.title).to_string()
        }
    } else if t.pending_question().is_some() {
        t!("session-notify-question").to_string()
    } else if let Some(r) = t.pending_secret() {
        t!("session-notify-secret", secret = &r.label).to_string()
    } else {
        t!("session-notify-input").to_string()
    }
}

pub(super) fn error_text(t: &Thread) -> String {
    match t.status() {
        ThreadStatus::Error(msg) => {
            let line = msg.lines().next().unwrap_or("").trim();
            match line.char_indices().nth(160) {
                Some((i, _)) => format!("{}…", &line[..i]),
                None if line.is_empty() => t!("session-notify-error").into(),
                None => line.to_string(),
            }
        }
        _ => t!("session-notify-error").into(),
    }
}

/// The installed `arakun` theme icon if there is one, else the one in the source tree.
fn notification_icon() -> Option<String> {
    let themed = ["/usr/share/icons/hicolor", "/usr/local/share/icons/hicolor"]
        .into_iter()
        .map(std::path::PathBuf::from)
        .chain(std::iter::once(
            model::home().join(".local/share/icons/hicolor"),
        ))
        .any(|dir| {
            ["48x48", "64x64", "128x128", "256x256", "scalable"]
                .iter()
                .any(|s| {
                    dir.join(s).join("apps/arakun.png").exists()
                        || dir.join(s).join("apps/arakun.svg").exists()
                })
        });
    if themed {
        return Some("arakun".into());
    }
    let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand/arakun.png");
    bundled.exists().then(|| bundled.display().to_string())
}

/// `key`: what a click on it opens, as "View" on the island does (`Open::key`);
/// empty when it is about nothing to open.
pub(super) fn send_notification(
    key: &str,
    title: &str,
    body: &str,
    critical: bool,
    cx: &gpui::App,
) {
    // Settings › General › Notifications, or `ARAKUN_NOTIFY=off`.
    if !crate::settings::notifications() {
        return;
    }
    // The OS keeps a history of notices. A title from before titles were
    // scrubbed, or an agent's words, may still hold a secret.
    let title = &crate::secrets::scrub(title);
    let body = &crate::secrets::scrub(body);
    // osascript's notifications belong to Script Editor, and a click opens it. From
    // Arakun.app they are Arakun's own, and main.rs hears the click.
    #[cfg(target_os = "macos")]
    if crate::platform::in_app_bundle() && std::env::var_os("ARAKUN_DEV").is_none() {
        cx.show_system_notification(gpui::SystemNotification {
            tag: notification_tag(key),
            title: crate::redact::text(title).into_owned().into(),
            body: crate::redact::text(body).into_owned().into(),
            actions: Vec::new(),
        });
        return;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (key, cx);
    let icon = if cfg!(windows) {
        None
    } else {
        notification_icon()
    };
    crate::platform::notify(
        &crate::redact::text(title),
        &crate::redact::text(body),
        critical,
        icon.as_deref(),
    );
}

/// A newer notification with the same tag replaces the older one: one per session is
/// enough, but notices about nothing in particular each get their own. `open:none:…`
/// opens nothing, so a click on one only brings the window forward.
#[cfg(any(test, target_os = "macos"))]
fn notification_tag(key: &str) -> SharedString {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    if key.is_empty() {
        format!("open:none:{}", NEXT.fetch_add(1, Ordering::Relaxed)).into()
    } else {
        key.to_string().into()
    }
}

/// Drops what was remembered about a session's alerts, and any it is still speaking.
fn forget_alerts(id: &str) {
    NOTIFIED.with(|n| n.borrow_mut().remove(id));
    #[cfg(feature = "voice")]
    if let Some(key) = SPOKEN.with(|s| s.borrow_mut().remove(id)) {
        crate::voice::cancel(&key);
    }
}

/// Ids of sessions whose files were deleted. A save queued before the
/// removal, such as the one a closing tab starts, must not write the chat
/// back, so saves and deletions take turns under this lock.
static REMOVED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// The ids whose transcripts and linked notes belong to `s`: its own and those
/// of the sessions it continues.
pub(super) fn session_file_ids(s: &Session) -> impl Iterator<Item = String> + '_ {
    std::iter::once(s.id.to_string()).chain(s.continues.iter().map(|e| e.id.clone()))
}

/// What removed `sessions` leave to delete, less what `kept` still uses: their
/// own ids, and every id whose files are theirs (their own and those of the
/// sessions they continue).
fn files_to_forget(sessions: &[Session], kept: &HashSet<String>) -> (Vec<String>, Vec<String>) {
    let own = sessions
        .iter()
        .map(|s| s.id.to_string())
        .filter(|id| !kept.contains(id))
        .collect();
    let ids = sessions
        .iter()
        .flat_map(session_file_ids)
        .filter(|id| !kept.contains(id))
        .collect();
    (own, ids)
}

/// Deletes what removed sessions left on disk: `ids` are theirs (`own`) and
/// those of the sessions they continue. The ones run headless are stopped too.
pub(super) fn discard_session_files(own: Vec<String>, ids: Vec<String>, cx: &mut gpui::App) {
    let mut headless = Vec::new();
    for id in own {
        forget_alerts(&id);
        // A headless session lives in its own folder, which the app scans
        // every second; it has to go too or the session comes back.
        if crate::headless::shown(&id) {
            crate::headless::begin_discard(&id);
            crate::headless::set_shown(&id, false);
            headless.push(id);
        }
    }
    if ids.is_empty() {
        return;
    }
    cx.background_spawn(crate::guard::task(async move {
        delete_session_files(ids);
        for id in headless {
            crate::headless::discard(&id);
        }
    }))
    .detach();
}

/// Deletes the transcripts and linked notes of `ids`, and the images pasted
/// into them, and keeps later saves from writing them back. Blocking.
fn delete_session_files(ids: Vec<String>) {
    let mut removed = REMOVED.lock().unwrap_or_else(PoisonError::into_inner);
    for id in ids {
        let files = state::session_files(&id);
        // A headless session's chat is in its own folder, deleted after this.
        let mut read = files.to_vec();
        read.push(crate::headless::transcript_path(&id));
        let pastes = state::pastes_in(&read);
        for path in files {
            let _ = std::fs::remove_file(path);
        }
        state::remove_pastes(&state::pastes_dir(), &pastes);
        removed.insert(id);
    }
}

/// Written so only the owner can read it: it holds the whole chat, tool
/// output included.
fn write_transcript(path: &Path, t: &crate::agent::Transcript) -> std::io::Result<()> {
    let bytes = t.to_file_bytes()?;
    let removed = REMOVED.lock().unwrap_or_else(PoisonError::into_inner);
    let id = path.file_stem().and_then(|s| s.to_str());
    if id.is_some_and(|id| removed.contains(id)) {
        return Ok(());
    }
    crate::stored::write(path, &bytes)
}

/// What `env`'s next `agent` session starts with, the model first: the
/// reasoning levels on offer depend on it. That is what was picked there, and
/// under it the agent's default model, or for OpenCode without one the model
/// last picked anywhere. A model the agent no longer offers is dropped, since
/// setting it would only fail.
pub(super) fn next_picks(env: &model::Environment, agent: AgentKind) -> Vec<(Setting, String)> {
    let mut picks = agent_draft(env, agent).to_vec();
    if env.remote.is_none() {
        if let Some(default) = model_default::usable(agent) {
            model_default::fill(&mut picks, &default);
        } else if agent == AgentKind::OpenCode && !picks.iter().any(|(s, _)| *s == Setting::Model) {
            for (s, v) in catalog::opencode_picked() {
                if !picks.iter().any(|(d, _)| *d == s) {
                    picks.push((s, v));
                }
            }
        }
    }
    let options = match agent {
        AgentKind::OpenCode => catalog::opencode_options(),
        AgentKind::Codex => catalog::codex_options(),
        AgentKind::Devin => catalog::devin_options(),
        AgentKind::GrokBuild => catalog::grok_build_options(),
        AgentKind::Antigravity => catalog::antigravity_options(),
        AgentKind::Claude
        | AgentKind::Droid
        | AgentKind::WorkersAi
        | AgentKind::Registry(_)
        | AgentKind::Unknown(_) => Default::default(),
    };
    offered_draft(&picks, &options)
}

/// Whether a session starting in `env` leads a swarm. One started on screen
/// takes the composer's Swarm pick, for that start only. One started in the
/// background (a worker, an automation, from the phone) leaves it.
fn take_swarm_pick(env: &mut model::Environment, show: bool) -> bool {
    show && std::mem::take(&mut env.captain_next)
}

/// After a session of `agent` took `env`'s picks: the next one starts on the
/// agent's default model, if it has one.
pub(super) fn spend_picks(env: &mut model::Environment, agent: AgentKind) {
    if model_default::picks_are_spent(env, agent) {
        model_default::drop_picks(agent_draft_mut(env, agent));
    }
}

/// `picked`, the model first, without a model the agent no longer offers.
fn offered_draft(
    picked: &[(Setting, String)],
    options: &[crate::agent::ConfigOption],
) -> Vec<(Setting, String)> {
    let mut draft = picked.to_vec();
    if let Some(o) = crate::agent::acp_option(options, Setting::Model) {
        draft.retain(|(s, v)| *s != Setting::Model || o.options.iter().any(|c| c.id == *v));
    }
    draft.sort_by_key(|(s, _)| *s != Setting::Model);
    draft
}

/// Puts the pick of `value` for `s` in an agent's `draft`. `shown` is the
/// value the menu showed, and `inherited` what the draft takes from elsewhere
/// until it has a model of its own (OpenCode's last pick).
fn put_in_draft(
    draft: &mut Vec<(Setting, String)>,
    shown: Option<&str>,
    inherited: Vec<(Setting, String)>,
    s: Setting,
    value: &str,
) {
    let changed = value_changed(shown, draft, s, value);
    draft.retain(|(d, _)| *d != s);
    draft.push((s, value.to_string()));
    if s != Setting::Model {
        return;
    }
    let has_effort = |draft: &[(Setting, String)]| draft.iter().any(|(d, _)| *d == Setting::Effort);
    if changed {
        // A model change may drop the effort picked for the old model. Picking
        // the same model again keeps it.
        draft.retain(|(d, _)| *d != Setting::Effort);
    } else if !has_effort(draft)
        && let Some(effort) = inherited.into_iter().find(|(d, _)| *d == Setting::Effort)
    {
        // With a model of its own the environment stops taking that pick,
        // and its reasoning level would go with it.
        draft.push(effort);
    }
}

/// Whether picking `value` for `s` changes it: against the value the menu
/// shows (`shown`), or against the draft when the agent has no choices yet.
fn value_changed(
    shown: Option<&str>,
    draft: &[(Setting, String)],
    s: Setting,
    value: &str,
) -> bool {
    match shown {
        Some(shown) => shown != value,
        None => !draft.iter().any(|(d, v)| *d == s && v == value),
    }
}

/// The model and reasoning picked here for `env`'s next `agent` session, as
/// a server's `start` takes them, the model first. Only picks: with none, the
/// server starts the session on what it remembers.
pub(super) fn server_picks(env: &model::Environment, agent: AgentKind) -> Vec<(String, String)> {
    let mut picks: Vec<(Setting, String)> = agent_draft(env, agent)
        .iter()
        .filter(|(s, _)| matches!(s, Setting::Model | Setting::Effort))
        .cloned()
        .collect();
    picks.sort_by_key(|(s, _)| *s != Setting::Model);
    picks
        .into_iter()
        .map(|(s, v)| (s.key().to_string(), v))
        .collect()
}

/// What an environment picked for its next `agent` session.
pub(super) fn agent_draft(env: &model::Environment, agent: AgentKind) -> &[(Setting, String)] {
    match agent {
        AgentKind::Droid => &env.draft_settings,
        AgentKind::Claude => &env.claude_settings,
        AgentKind::OpenCode => &env.opencode_settings,
        AgentKind::Codex => &env.codex_settings,
        AgentKind::Devin => &env.devin_settings,
        AgentKind::GrokBuild => &env.cursor_settings,
        AgentKind::Antigravity => &env.antigravity_settings,
        AgentKind::WorkersAi => &env.workers_ai_settings,
        AgentKind::Registry(id) => env
            .registry_settings
            .get(id.as_str())
            .map_or(&[], Vec::as_slice),
        AgentKind::Unknown(_) => &[],
    }
}

/// [`agent_draft`], to change it.
pub(super) fn agent_draft_mut(
    env: &mut model::Environment,
    agent: AgentKind,
) -> &mut Vec<(Setting, String)> {
    match agent {
        AgentKind::Droid => &mut env.draft_settings,
        AgentKind::Claude => &mut env.claude_settings,
        AgentKind::OpenCode => &mut env.opencode_settings,
        AgentKind::Codex => &mut env.codex_settings,
        AgentKind::Devin => &mut env.devin_settings,
        AgentKind::GrokBuild => &mut env.cursor_settings,
        AgentKind::Antigravity => &mut env.antigravity_settings,
        AgentKind::WorkersAi => &mut env.workers_ai_settings,
        AgentKind::Registry(id) => env
            .registry_settings
            .entry(id.as_str().to_string())
            .or_default(),
        // Nothing picks a setting for it; kept apart by its id all the same.
        AgentKind::Unknown(_) => env
            .registry_settings
            .entry(agent.id().to_string())
            .or_default(),
    }
}

/// [`Shell::queue_prompt`] for any environment: its agent and settings now.
pub(super) fn queued_from(env: &model::Environment, text: String) -> QueuedPrompt {
    QueuedPrompt {
        text,
        from: env.path.clone(),
        tab: None,
        agent: env.agent,
        focus: env.focus,
        captain: env.captain_next,
        draft_settings: env.draft_settings.clone(),
        claude_settings: env.claude_settings.clone(),
        // What it uses now: one it inherits could change while it waits.
        // Not on a server: what this machine's OpenCode last used means
        // nothing there.
        opencode_settings: if env.remote.is_some() {
            env.opencode_settings.clone()
        } else {
            next_picks(env, AgentKind::OpenCode)
        },
        codex_settings: env.codex_settings.clone(),
        devin_settings: env.devin_settings.clone(),
        cursor_settings: env.cursor_settings.clone(),
        antigravity_settings: env.antigravity_settings.clone(),
        workers_ai_settings: env.workers_ai_settings.clone(),
    }
}

/// How long the recap may take; past it, the user has read the turns.
const RECAP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// The most recaps written at once: each runs an agent's CLI. One asked past
/// it shows none; the turns are there.
const RECAPS_AT_ONCE: usize = 2;
static RECAPS_RUNNING: AtomicUsize = AtomicUsize::new(0);

/// A place among the recaps written at once, given back when dropped.
struct RecapSlot;

impl RecapSlot {
    fn take() -> Option<RecapSlot> {
        RECAPS_RUNNING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < RECAPS_AT_ONCE).then_some(n + 1)
            })
            .ok()
            .map(|_| RecapSlot)
    }
}

impl Drop for RecapSlot {
    fn drop(&mut self) {
        RECAPS_RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Writes the recap `view` asked for with `writer` (agent and model), off
/// the UI thread, and hands it back. `stop` ends the agent once nobody waits
/// for it. A failure shows nothing: the recap only helps.
fn write_recap(
    view: WeakEntity<ThreadView>,
    from: usize,
    (agent, model): (AgentKind, String),
    prompt: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cx: &mut Context<Shell>,
) {
    let slot = RecapSlot::take();
    cx.spawn(async move |_, cx| {
        let recap = cx
            .background_spawn(crate::guard::task_or_default(async move {
                let _slot = slot?;
                if !crate::env_name::installed(agent) {
                    return None;
                }
                crate::env_name::ask_until(agent, &model, prompt, RECAP_TIMEOUT, &stop)
                    .inspect_err(|e| eprintln!("arakun: recap: {e:#}"))
                    .ok()
                    .and_then(|reply| crate::agent::recap::clean(&reply))
            }))
            .await;
        // The session may have closed meanwhile.
        let _ = view.update(cx, |v, cx| v.set_recap(from, recap, cx));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_session_out_of_use_for_the_limit_is_let_go() {
        use super::{IDLE_LIMIT, idle_past_limit};
        use std::time::{Duration, Instant};
        let key = |id: &'static str| (std::path::PathBuf::from("/p"), id.into());
        let mut since = Default::default();
        let start = Instant::now();
        let mut at = |minutes: u64, in_use: bool| {
            let now = start + Duration::from_secs(minutes * 60);
            idle_past_limit(&mut since, vec![(key("a"), in_use), (key("b"), true)], now)
        };
        let limit = IDLE_LIMIT.as_secs() / 60;
        assert!(at(0, false).is_empty());
        assert!(at(limit - 1, false).is_empty());
        // Looked at or put to work, it starts over.
        assert!(at(limit, true).is_empty());
        assert!(at(limit + 1, false).is_empty());
        assert!(at(2 * limit, false).is_empty());
        assert_eq!(at(2 * limit + 1, false), vec![key("a")]);
        // Let go, it is no longer live, and is forgotten.
        assert!(idle_past_limit(&mut since, Vec::new(), start).is_empty());
        assert!(since.is_empty());
    }

    #[test]
    fn a_turn_waiting_for_the_usage_limit_ends_when_its_wait_is_dropped() {
        use super::{ThreadEvent, quiet_while_waiting, turn_end};
        let finished = ThreadEvent::Finished {
            stop_reason: "end_turn".into(),
        };
        assert_eq!(turn_end(&finished, false), Some("end_turn"));
        // The check, the chains and the notices wait for the turn it continues.
        assert_eq!(turn_end(&finished, true), None);
        assert!(quiet_while_waiting(&finished, true));
        // A -32003 failure sets the error status: it does not cancel the chains.
        assert!(quiet_while_waiting(&ThreadEvent::StatusChanged, true));
        assert!(!quiet_while_waiting(&ThreadEvent::StatusChanged, false));
        // Don't continue, Stop or a rewind: the turn is over now.
        assert_eq!(
            turn_end(&ThreadEvent::LimitWaitDropped, false),
            Some("end_turn")
        );
        assert!(!quiet_while_waiting(&ThreadEvent::LimitWaitDropped, false));
        assert!(!quiet_while_waiting(&ThreadEvent::NeedsPermission, true));
    }

    #[test]
    fn at_most_two_recaps_are_written_at_once() {
        use super::RecapSlot;
        let first = RecapSlot::take().expect("a free place");
        let second = RecapSlot::take().expect("a second one");
        assert!(RecapSlot::take().is_none(), "a third waits for none");
        drop(first);
        let third = RecapSlot::take();
        assert!(third.is_some(), "a place given back is taken again");
        drop((second, third));
    }

    #[test]
    fn a_phone_hears_the_agents_words_not_the_desktops_short_line() {
        use super::{Kind, phone_text};
        use crate::agent::Entry;
        let entries = [std::sync::Arc::new(Entry::Agent {
            text: "Done: 3 files".into(),
        })];
        assert_eq!(
            phone_text(
                Kind::Done,
                false,
                "Finished its turn.",
                &entries,
                None,
                None
            ),
            "Done: 3 files"
        );
        // Waiting with nothing pending reads the same as the desktop's fallback.
        assert_eq!(
            phone_text(Kind::Input, true, "x", &entries, None, None),
            "Needs your input."
        );
        // An error or an install notice keeps its text.
        assert_eq!(
            phone_text(Kind::Error, false, "Boom", &entries, None, None),
            "Boom"
        );
        assert_eq!(
            phone_text(Kind::Input, false, "Install it", &entries, None, None),
            "Install it"
        );
    }

    #[test]
    fn a_server_gets_only_the_model_and_reasoning_picked() {
        use super::{Setting, model, server_picks};
        let mut env = model::Environment::new("/w/app".into(), None, false);
        assert!(server_picks(&env, AgentKind::Claude).is_empty());
        env.claude_settings = vec![
            (Setting::Effort, "high".into()),
            (Setting::Mode, "plan".into()),
            (Setting::Model, "opus".into()),
        ];
        assert_eq!(
            server_picks(&env, AgentKind::Claude),
            vec![
                ("modelId".to_string(), "opus".to_string()),
                ("reasoningEffort".to_string(), "high".to_string()),
            ]
        );
        assert!(server_picks(&env, AgentKind::Codex).is_empty());
    }

    #[test]
    fn agent_version_keeps_only_the_version() {
        use super::agent_version;
        assert_eq!(agent_version("Factory Droid 0.240.1"), Some("0.240.1"));
        assert_eq!(
            agent_version("claude-code-acp v1.2.3-beta.1"),
            Some("1.2.3-beta.1")
        );
        assert_eq!(agent_version("Acme internal build"), None);
        assert_eq!(agent_version("x 1.0/../secret"), None);
    }

    use super::*;

    #[test]
    fn a_queued_prompt_takes_its_focus_to_the_new_worktree() {
        let mut main = model::Environment::new("/tmp/arakun-q".into(), None, true);
        main.focus = Some(crate::agent::Focus::Plan);
        let prompt = queued_from(&main, "plan the launch".into());
        let mut worktree = model::Environment::new("/tmp/arakun-q-2".into(), None, false);
        prompt.settle_in(&mut worktree);
        assert_eq!(worktree.focus, Some(crate::agent::Focus::Plan));
    }

    #[test]
    fn a_worker_started_where_swarm_is_picked_is_not_a_captain() {
        let mut env = model::Environment::new("/tmp/arakun-lead".into(), None, false);
        env.captain_next = true;
        // A session an agent starts runs in the background.
        assert!(!take_swarm_pick(&mut env, false));
        assert!(env.captain_next, "the pick waits for the composer's start");
        assert!(take_swarm_pick(&mut env, true));
        assert!(!take_swarm_pick(&mut env, true), "for that one start only");
    }

    #[test]
    fn a_queued_prompt_takes_the_swarm_pick_to_the_new_worktree() {
        let mut main = model::Environment::new("/tmp/arakun-lead-q".into(), None, true);
        main.captain_next = true;
        let prompt = queued_from(&main, "move the API to v2".into());
        let mut worktree = model::Environment::new("/tmp/arakun-lead-q-2".into(), None, false);
        prompt.settle_in(&mut worktree);
        assert!(take_swarm_pick(&mut worktree, true));
    }

    #[test]
    fn a_session_keeps_one_notification_and_other_notices_each_get_their_own() {
        assert_eq!(notification_tag("abc123"), "abc123");
        let (a, b) = (notification_tag(""), notification_tag(""));
        assert!(a.starts_with("open:none:"));
        assert_ne!(a, b);
    }

    #[test]
    fn reselecting_an_inherited_model_keeps_its_reasoning_level() {
        let (m, e) = (Setting::Model, Setting::Effort);
        let pick = vec![(m, "gpt".to_string()), (e, "high".to_string())];
        // The environment has no settings of its own and shows the pick's model.
        let mut draft = Vec::new();
        put_in_draft(&mut draft, Some("gpt"), pick.clone(), m, "gpt");
        // The draft is also what is written back as the pick made anywhere.
        assert_eq!(draft, pick);
        // Another model: the level went with the old one.
        put_in_draft(&mut draft, Some("gpt"), pick.clone(), m, "other");
        assert_eq!(draft, [(m, "other".to_string())]);
        // A level of its own is not replaced by the inherited one.
        let mut draft = vec![(e, "low".to_string())];
        put_in_draft(&mut draft, Some("gpt"), pick, m, "gpt");
        assert_eq!(draft, [(e, "low".to_string()), (m, "gpt".to_string())]);
    }

    #[test]
    fn picking_the_model_an_agent_is_on_by_default_changes_nothing() {
        let m = Setting::Model;
        // On its default model the draft has no model, only the level picked.
        let draft = vec![(Setting::Effort, "medium".to_string())];
        assert!(!value_changed(Some("sonnet"), &draft, m, "sonnet"));
        assert!(value_changed(Some("sonnet"), &draft, m, "opus"));
        // No choices loaded yet: the draft decides.
        assert!(value_changed(None, &draft, m, "sonnet"));
        let draft = vec![(m, "opus".to_string())];
        assert!(!value_changed(None, &draft, m, "opus"));
    }

    fn session(id: &str, continues: &[&str]) -> Session {
        let mut s = Session::new(id.to_string().into(), "t".into(), AgentKind::Claude);
        s.continues = continues
            .iter()
            .map(|id| model::Earlier {
                id: id.to_string(),
                agent_session: None,
            })
            .collect();
        s
    }

    #[test]
    fn a_removed_session_takes_the_files_of_those_it_continues() {
        let gone = [session("b", &["a"]), session("c", &[])];
        let (own, ids) = files_to_forget(&gone, &HashSet::new());
        assert_eq!(own, ["b", "c"]);
        assert_eq!(ids, ["b", "a", "c"]);
        // Still listed, or continued by a session still listed: its files stay.
        let kept = HashSet::from(["a".to_string(), "c".to_string()]);
        let (own, ids) = files_to_forget(&gone, &kept);
        assert_eq!(own, ["b"]);
        assert_eq!(ids, ["b"]);
        assert_eq!(files_to_forget(&[], &kept), (vec![], vec![]));
    }

    #[test]
    fn a_rename_is_trimmed_and_a_blank_one_changes_nothing() {
        assert_eq!(
            session_title("  Fix the build \n").as_deref(),
            Some("Fix the build")
        );
        assert_eq!(session_title("Ünïcode ✓").as_deref(), Some("Ünïcode ✓"));
        assert_eq!(session_title(""), None);
        assert_eq!(session_title(" \t\n"), None);
    }

    #[test]
    fn a_rename_made_while_closed_reaches_the_agent_on_restore() {
        assert!(rename_due("Fix the build", "New session"));
        assert!(rename_due("Fix the build", "Old title"));
        // Already the agent's title, or no title of its own: nothing to pass on.
        assert!(!rename_due("Fix the build", "Fix the build"));
        assert!(!rename_due("", "New session"));
    }

    #[test]
    fn a_restart_resumes_what_it_cuts_off_and_says_what_it_stopped() {
        let stopped = vec!["Run the checks: cargo test".to_string()];
        let why = "It was asked to restart at once.";
        // Between turns with nothing running: left as it was.
        let mut idle = transcript("idle");
        assert!(!resume_after_restart(&mut idle, false, &[], Some(why)));
        assert!(!idle.interrupted && !idle.resume && idle.restart_note.is_none());
        // In a turn: goes on, told why and what stopped.
        let mut busy = transcript("busy");
        busy.interrupted = true;
        assert!(resume_after_restart(&mut busy, false, &stopped, Some(why)));
        assert!(busy.resume);
        let note = busy.restart_note.unwrap();
        assert!(note.starts_with(why) && note.ends_with("- Run the checks: cargo test"));
        // Between turns, with a command in the background: goes on too.
        let mut waiting = transcript("background");
        assert!(resume_after_restart(&mut waiting, true, &stopped, None));
        assert!(waiting.interrupted && waiting.resume);
        assert!(waiting.restart_note.unwrap().ends_with("cargo test"));
        // Cut off with nothing to name and no reason: the short prompt.
        let mut plain = transcript("plain");
        plain.interrupted = true;
        assert!(resume_after_restart(&mut plain, false, &[], None));
        assert!(plain.restart_note.is_none());
    }

    fn transcript(title: &str) -> crate::agent::Transcript {
        crate::agent::Transcript {
            version: 1,
            meta: crate::agent::SessionMeta {
                agent: AgentKind::Claude,
                session_id: None,
                title: title.into(),
                cwd: std::env::temp_dir(),
                created: 0,
                updated: 0,
                pr: None,
                seat: None,
                seat_key: None,
                focus: crate::agent::Focus::Code,
                settings: Default::default(),
            },
            entries: Vec::new(),
            usage: Default::default(),
            fork_point: None,
            interrupted: false,
            resume: false,
            restart_note: None,
            queue: Vec::new(),
            handoff: None,
            notes: Vec::new(),
            subagents: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "arakun-sessions-{name}-{}-{}",
            std::process::id(),
            new_session_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_session_restores_what_was_saved_and_starts_empty_without_it() {
        let dir = scratch("restore");
        let path = dir.join(format!("{}.json", new_session_id()));
        // Never saved: it starts fresh.
        assert!(read_restored(&path).unwrap().is_none());
        write_transcript(&path, &transcript("Fix the build")).unwrap();
        assert!(read_restored(&path).unwrap().is_some());
        // A transcript that can't be read is an error, not an empty session.
        std::fs::write(&path, b"{not json").unwrap();
        assert!(read_restored(&path).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_saved_transcript_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("private");
        let path = dir.join(format!("{}.json", new_session_id()));
        write_transcript(&path, &transcript("x")).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_deleted_session_is_not_written_back_by_a_late_save() {
        let dir = scratch("deleted");
        let id = new_session_id().to_string();
        let path = dir.join(format!("{id}.json"));
        REMOVED.lock().unwrap().insert(id.clone());
        // The save a closing tab queued runs after the files were deleted.
        write_transcript(&path, &transcript("x")).unwrap();
        assert!(!path.exists());
        // Another session's save still lands.
        let other = dir.join(format!("{}.json", new_session_id()));
        write_transcript(&other, &transcript("y")).unwrap();
        assert!(other.exists());
        REMOVED.lock().unwrap().remove(&id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_sessions_get_ids_of_their_own() {
        let ids: HashSet<_> = (0..1000).map(|_| new_session_id()).collect();
        assert_eq!(ids.len(), 1000);
    }
}
