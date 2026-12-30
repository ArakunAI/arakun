//! Subagents a session runs, each with a transcript of its own. Claude's
//! adapter, told the client takes `subagents`, runs each Agent call as a child
//! session: in the AIR form (`subagent_spawned`, `subagent_state_update`) when
//! the client also takes JetBrains AIR, else in the RFD's (`subagent_update`).
//! The child's own updates come on its session id and land in a read-only
//! [`Thread`] that the transcript view renders as it would any session.
//!
//! Agents without child sessions (OpenCode, Droid) report a subagent as a Task
//! call whose calls carry its id as their parent; those are mirrored into a
//! child thread too, so the sidebar lists every subagent the same way.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    AgentKind, Entry, Thread, ThreadEvent, ThreadStatus, ToolCall, ToolStatus, content_text,
    str_of, unix_now,
};
use crate::agent::subagent_list;
use crate::agent::subagent_trail::{self, Activity, Step};
use crate::t;

/// Where AIR's left-out Agent call is stood in for in the transcript that started the subagent.
const MARKER: &str = "subagent:";

/// How often the transcripts of running subagents are read.
const TRAIL_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl SubagentState {
    pub fn is_running(self) -> bool {
        self == SubagentState::Running
    }

    pub fn label(self) -> &'static str {
        match self {
            SubagentState::Running => "Running",
            SubagentState::Completed => "Done",
            SubagentState::Failed => "Failed",
            SubagentState::Cancelled => "Stopped",
        }
    }

    /// AIR's terminal states: completed, failed, cancelled, disconnected.
    fn from_air(s: &str) -> Self {
        match s {
            "completed" => SubagentState::Completed,
            "failed" => SubagentState::Failed,
            _ => SubagentState::Cancelled,
        }
    }

    /// The RFD's work state: running or requires_action, else idle with a stop reason.
    fn from_rfd(state: &Value) -> Self {
        match state["state"].as_str() {
            Some("running" | "requires_action") => SubagentState::Running,
            _ => match state["stopReason"].as_str() {
                None | Some("end_turn") => SubagentState::Completed,
                Some("cancelled") => SubagentState::Cancelled,
                Some(_) => SubagentState::Failed,
            },
        }
    }

    fn of_call(status: ToolStatus) -> Self {
        match status {
            ToolStatus::Pending | ToolStatus::InProgress => SubagentState::Running,
            ToolStatus::Completed => SubagentState::Completed,
            ToolStatus::Failed => SubagentState::Failed,
        }
    }

    fn call_status(self) -> ToolStatus {
        match self {
            SubagentState::Running => ToolStatus::InProgress,
            SubagentState::Completed => ToolStatus::Completed,
            SubagentState::Failed | SubagentState::Cancelled => ToolStatus::Failed,
        }
    }
}

/// A subagent as a saved transcript keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubagentRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub task: String,
    pub state: SubagentState,
    /// Unix seconds.
    pub started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// The session that started it, when that is another subagent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The Agent call in the parent's transcript that started it, if any.
    /// Without it, a reopened transcript would mirror that call as a second subagent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    /// The session ids of its earlier generations, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<String>,
    #[serde(default, with = "super::diff_pack")]
    pub entries: Vec<Arc<Entry>>,
}

/// A subagent or a background task that runs, for the line above the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveWork {
    /// Its name; empty when the agent gave it none.
    pub name: String,
    /// Unix seconds.
    pub started: u64,
    /// The subagent's id, which opens its transcript; None for a task.
    pub subagent: Option<String>,
    /// A command or monitor left in the background, which may never end.
    pub open_ended: bool,
}

pub struct Subagent {
    /// Its child session's id; for a mirrored one, its Task call's.
    pub id: String,
    pub name: String,
    pub task: String,
    pub state: SubagentState,
    pub started: u64,
    pub ended: Option<u64>,
    /// Made from the parent's Task call and the calls under it; rebuilt from
    /// the transcript, never saved on its own.
    pub mirrored: bool,
    /// The Agent call that started it, when the parent's transcript has one.
    pub call: Option<String>,
    /// The session ids of its earlier generations, oldest first: AIR runs a
    /// subagent that SendMessage resumes as a new child session.
    pub earlier: Vec<String>,
    host: Option<String>,
    pub thread: Entity<Thread>,
}

impl Subagent {
    /// How long it ran, or has been running.
    pub fn elapsed_secs(&self) -> u64 {
        self.ended
            .unwrap_or_else(unix_now)
            .saturating_sub(self.started)
    }

    /// Whether `id` names it: its own id, an earlier generation's, or the
    /// Agent call that started it.
    pub fn answers_to(&self, id: &str) -> bool {
        self.id == id || self.call.as_deref() == Some(id) || self.earlier.iter().any(|e| e == id)
    }

    /// The subagent that started it, when another subagent did.
    pub fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    /// Whether `session` is its child session, now or a generation ago.
    fn ran_as(&self, session: &str) -> bool {
        ran_as(&self.id, &self.earlier, session)
    }
}

/// Whether `session` is the child session `id`, or one of the generations
/// before it.
fn ran_as(id: &str, earlier: &[String], session: &str) -> bool {
    id == session || earlier.iter().any(|e| e == session)
}

/// Whether two sightings are one subagent, where either may be a generation
/// behind the other: a server's record against the row an app already shows.
fn same_run(a: (&str, &[String]), b: (&str, &[String])) -> bool {
    ran_as(a.0, a.1, b.0) || ran_as(b.0, b.1, a.0)
}

impl SubagentRecord {
    /// Whether `id` names it, as [`Subagent::answers_to`] says.
    pub fn answers_to(&self, id: &str) -> bool {
        self.id == id || self.call.as_deref() == Some(id) || self.earlier.iter().any(|e| e == id)
    }
}

/// What a read of a subagent's transcript found: its latest step, and for a
/// resumed run its new calls and where to read on from.
type TrailFound = (Option<Activity>, Option<(Vec<Step>, u64)>);

/// What the next read of a running subagent's transcript is for.
struct TrailRead {
    thread: Entity<Thread>,
    path: PathBuf,
    /// For a resumed run: where to read on from, and when it resumed.
    steps: Option<(Option<u64>, u64)>,
}

/// The agent a child session runs: AIR names a resumed one's session
/// `<agent>:generation:<n>`.
pub fn agent_of(session: &str) -> &str {
    session
        .split_once(":generation:")
        .map_or(session, |(agent, _)| agent)
}

impl ToolCall {
    /// The subagent an Agent call in the transcript opens: AIR's stand-in
    /// names its child session, a Task call stands for its own.
    pub fn subagent_id(&self) -> Option<&str> {
        match self.id.strip_prefix(MARKER) {
            Some(id) => Some(id),
            None => self.is_subagent().then_some(self.id.as_str()),
        }
    }
}

/// The Agent call AIR leaves out of the parent's transcript.
fn marker_call(id: &str, name: &str, task: &str) -> ToolCall {
    ToolCall {
        id: format!("{MARKER}{id}"),
        title: name.to_string(),
        kind: "other".into(),
        status: ToolStatus::InProgress,
        content: Vec::new(),
        locations: Vec::new(),
        raw_input: Some(json!({"description": name, "prompt": task})),
        raw_output: None,
        added: 0,
        removed: 0,
        terminal_output: String::new(),
        terminal_dropped_lines: 0,
        exit_code: None,
        elapsed_ms: None,
        parent: None,
        tool_name: Some("Agent".into()),
        secret: None,
        images: Vec::new(),
    }
}

/// The call an agent is on: the last one still open.
pub fn open_step(entries: &[Arc<Entry>]) -> Option<String> {
    entries.iter().rev().find_map(|e| match &**e {
        Entry::Tool(t) if matches!(t.status, ToolStatus::Pending | ToolStatus::InProgress) => {
            Some(t.title.replace('`', "")).filter(|t| !t.trim().is_empty())
        }
        _ => None,
    })
}

/// What a finished subagent reported: its last message.
fn report(entries: &[Arc<Entry>]) -> Option<String> {
    entries.iter().rev().find_map(|e| match &**e {
        Entry::Agent { text } if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    })
}

/// Why a subagent failed: the last error it showed, else what its last
/// failed call printed.
fn why_failed(entries: &[Arc<Entry>]) -> Option<String> {
    let ours = t!("agent-subagents-failed");
    entries.iter().rev().find_map(|e| match &**e {
        Entry::Notice {
            text, error: true, ..
        } if *text != *ours => Some(text.clone()),
        Entry::Tool(t) if t.status == ToolStatus::Failed => t
            .terminal_output
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string)
            .or_else(|| Some(t.title.clone()).filter(|t| !t.trim().is_empty())),
        _ => None,
    })
}

fn text_of(v: &Value) -> Option<String> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(content_text)
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(_) => content_text(v),
        _ => return None,
    };
    Some(text).filter(|t| !t.trim().is_empty())
}

impl Thread {
    // ---- accessors -------------------------------------------------------

    /// The subagents this session ran, in the order they started.
    pub fn subagents(&self) -> &[Subagent] {
        &self.subagents
    }

    /// Whether `a` and `b` name one subagent: a phone keeps the id it opened
    /// a subagent under, which a resume has since replaced.
    pub fn same_subagent(&self, a: &str, b: &str) -> bool {
        a == b || self.subagent(a).is_some_and(|s| s.answers_to(b))
    }

    pub fn subagent(&self, id: &str) -> Option<&Subagent> {
        self.subagents.iter().find(|s| s.answers_to(id))
    }

    /// The subagents as a list to read: the ones that need you first, each
    /// with what it asks, does now or ended with.
    pub fn subagent_lines(&self, cx: &App) -> Vec<subagent_list::Line> {
        subagent_list::lines(&self.subagent_facts(cx), unix_now())
    }

    /// What each subagent that waits on the user waits for, by its id.
    pub fn subagent_asks(&self) -> Vec<(String, String)> {
        self.subagents
            .iter()
            .filter(|s| s.state.is_running())
            .filter_map(|s| Some((s.id.clone(), self.asks_of(s)?)))
            .collect()
    }

    /// The permission or question of `s` that waits for an answer, in the
    /// agent's words.
    fn asks_of(&self, s: &Subagent) -> Option<String> {
        self.permissions
            .iter()
            .find(|p| p.session.as_deref().is_some_and(|id| s.ran_as(id)))
            .map(|p| p.title.replace('`', ""))
            .or_else(|| {
                self.native
                    .questions
                    .iter()
                    .find(|q| q.session.as_deref().is_some_and(|id| s.ran_as(id)))
                    .and_then(|q| q.questions.first())
                    .map(|q| q.question.clone())
            })
    }

    fn subagent_facts(&self, cx: &App) -> Vec<subagent_list::Fact> {
        self.subagents
            .iter()
            .map(|s| {
                let child = s.thread.read(cx);
                let asks = self.asks_of(s);
                let trail = child.trail();
                let said = match s.state {
                    SubagentState::Failed => why_failed(child.entries()),
                    SubagentState::Completed => report(child.entries()),
                    _ => None,
                };
                subagent_list::Fact {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    task: s.task.clone(),
                    state: Some(s.state),
                    started: s.started,
                    ended: s.ended,
                    host: s.host.as_deref().and_then(|h| {
                        self.subagents
                            .iter()
                            .find(|o| o.ran_as(h))
                            .map(|o| o.id.clone())
                    }),
                    asks,
                    doing: open_step(child.entries())
                        .or_else(|| trail.and_then(|a| a.step.clone())),
                    last_at: trail.map(|a| a.at),
                    said,
                    queued: None,
                }
            })
            .collect()
    }

    pub fn running_subagents(&self) -> usize {
        self.subagents
            .iter()
            .filter(|s| s.state.is_running())
            .count()
    }

    /// What runs on its own: the subagents, then the background tasks, each
    /// group oldest first. A subagent's view has none: its parent shows them.
    pub fn live_work(&self) -> Vec<LiveWork> {
        if self.is_subagent_view() {
            return Vec::new();
        }
        let subagents = self
            .subagents
            .iter()
            .filter(|s| s.state.is_running())
            .map(|s| LiveWork {
                name: s.name.clone(),
                started: s.started,
                subagent: Some(s.id.clone()),
                open_ended: false,
            });
        let tasks = self
            .tasks
            .running_work()
            .into_iter()
            .map(|(name, started, open_ended)| LiveWork {
                name,
                started,
                subagent: None,
                open_ended,
            });
        subagents.chain(tasks).collect()
    }

    /// The user has the session back while the agent still works: subagents
    /// run in the background, the prompt they hold is unanswered, or the agent
    /// took a turn of its own once one finished.
    pub fn in_background(&self) -> bool {
        self.held || self.auto_turn || self.running_subagents() > 0
    }

    /// The turn that just ended left subagents running, which the agent
    /// comes back to by itself: the work is not done. A command left in the
    /// background does not count. Claude often takes no turn when one ends,
    /// as the agent may have waited for it already, so the turn would never
    /// be seen to end.
    pub fn left_work_running(&self) -> bool {
        self.held || self.running_subagents() > 0
    }

    /// Whether the session's agent must stay: it works, or work it left runs
    /// on, a command in the background too, whose end may wake it.
    pub fn keeps_agent(&self) -> bool {
        self.in_background()
            || self.tasks.running() > 0
            || self.tasks.lingering(std::time::Instant::now())
    }

    /// A subagent's transcript, kept for it by the session that runs it.
    pub fn is_subagent_view(&self) -> bool {
        self.parent.is_some()
    }

    /// A running subagent's latest step, as its transcript file shows it.
    /// It shows the subagent works when its live updates don't come.
    pub fn trail(&self) -> Option<&Activity> {
        self.trail.as_ref().filter(|_| self.is_busy())
    }

    // ---- child threads ---------------------------------------------------

    /// A read-only thread for a subagent's transcript.
    fn child_thread(&self, name: &str, cx: &mut Context<Self>) -> Entity<Thread> {
        let parent = cx.weak_entity();
        let (kind, cwd) = (self.kind, self.cwd.clone());
        let mut meta = self.meta();
        meta.title = name.to_string();
        meta.session_id = None;
        cx.new(|_| {
            let mut t = Thread::new(kind, cwd, Some(meta));
            t.parent = Some(parent);
            t.status = ThreadStatus::Idle;
            t
        })
    }

    /// The prompt a subagent was given, as its transcript's first message.
    fn child_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        let ix = self.push_entry(
            Entry::User {
                text,
                at: unix_now(),
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            },
            cx,
        );
        self.turn_user = Some(ix);
    }

    /// The prompt of a subagent whose calls came before it: it still reads
    /// first.
    fn child_prompt_first(&mut self, text: String, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return self.child_prompt(text, cx);
        }
        let mut entries = self.entries.to_vec();
        entries.insert(
            0,
            Arc::new(Entry::User {
                text,
                at: unix_now(),
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            }),
        );
        self.show_entries(entries, cx);
    }

    /// A subagent's thread follows its state: working while it runs, its
    /// prompt stamped with how long it took once it ends.
    fn child_state(&mut self, state: SubagentState, cx: &mut Context<Self>) {
        if state.is_running() {
            self.turn_started.get_or_insert_with(Instant::now);
            if !self.is_busy() {
                self.set_status(ThreadStatus::Working, cx);
            }
            return;
        }
        let elapsed = self
            .turn_started
            .take()
            .map(|t| t.elapsed().as_millis() as u64);
        if let Some(ix) = self.turn_user
            && elapsed.is_some()
            && let Some(Entry::User { elapsed_ms, .. }) =
                self.entries.get_mut(ix).map(Arc::make_mut)
        {
            *elapsed_ms = elapsed;
            self.entries_changed(ix, cx);
        }
        match state {
            SubagentState::Failed => {
                self.notice(t!("agent-subagents-failed").to_string(), true, cx)
            }
            SubagentState::Cancelled => {
                self.notice(t!("agent-subagents-stopped").to_string(), false, cx)
            }
            _ => {}
        }
        self.close_trail_calls(state, cx);
        self.permissions.clear();
        self.native.questions.clear();
        self.trail = None;
        self.set_status(ThreadStatus::Idle, cx);
    }

    /// Working or idle as `state` is, without marking the transcript.
    fn follow_state(&mut self, state: SubagentState, cx: &mut Context<Self>) {
        if state.is_running() {
            self.turn_started.get_or_insert_with(Instant::now);
            self.set_status(ThreadStatus::Working, cx);
        } else {
            self.turn_started = None;
            self.set_status(ThreadStatus::Idle, cx);
        }
    }

    /// Takes a mirrored call as it is now: replaced in place, or appended.
    fn put_tool(&mut self, tool: ToolCall, cx: &mut Context<Self>) {
        match self.tool_index.get(&tool.id) {
            Some(&ix) => {
                self.entries[ix] = Arc::new(Entry::Tool(tool));
                self.entries_changed(ix, cx);
            }
            None => {
                self.push_entry(Entry::Tool(tool), cx);
            }
        }
    }

    /// Shows `entries` as the whole transcript, redrawing what changed.
    fn show_entries(&mut self, entries: Vec<Arc<Entry>>, cx: &mut Context<Self>) {
        let status = self.status.clone();
        let t = self.transcript_of(entries, cx);
        self.show_transcript(t, status, cx);
        self.turn_user = self
            .entries
            .iter()
            .position(|e| matches!(&**e, Entry::User { .. }));
    }

    // ---- updates from the agent ------------------------------------------

    /// An update on a session other than this one: a subagent's.
    pub(super) fn child_update(&mut self, sid: &str, u: &Value, cx: &mut Context<Self>) {
        if self.replaying && self.suppress_replay {
            return;
        }
        let kind = u["sessionUpdate"].as_str().unwrap_or("");
        if matches!(
            kind,
            "subagent_spawned" | "subagent_state_update" | "subagent_update"
        ) {
            return self.subagent_update(u, Some(sid), cx);
        }
        let Some(ix) = self.subagents.iter().position(|s| s.ran_as(sid)) else {
            return;
        };
        // Claude's adapter in the RFD form keeps the Agent call in the parent's
        // transcript, which mirrored the subagent already: the child session is it.
        if let Some(call) = str_of(&u["_meta"]["claudeCode"], "parentToolUseId")
            && self.subagents[ix].call.is_none()
            && let Some(m) = self
                .subagents
                .iter()
                .position(|s| s.mirrored && s.id == call)
        {
            self.subagents.remove(m);
            let ix = self
                .subagents
                .iter()
                .position(|s| s.ran_as(sid))
                .unwrap_or(ix);
            self.subagents[ix].call = Some(call);
            cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
        }
        let Some(child) = self
            .subagents
            .iter()
            .find(|s| s.ran_as(sid))
            .map(|s| s.thread.clone())
        else {
            return;
        };
        child.update(cx, |c, cx| c.update(u, cx));
    }

    /// `subagent_spawned` and `subagent_state_update` (AIR), `subagent_update`
    /// (the RFD); `host` is the subagent whose session it came on, if any.
    pub(super) fn subagent_update(
        &mut self,
        u: &Value,
        host: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        match u["sessionUpdate"].as_str() {
            Some("subagent_spawned") => {
                let Some(id) = str_of(u, "subagentSessionId") else {
                    return;
                };
                let task = str_of(u, "task").unwrap_or_default();
                let name = str_of(u, "name")
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| "Subagent".into());
                let prompt = u
                    .get("prompt")
                    .and_then(text_of)
                    .or_else(|| Some(task.clone()).filter(|t| !t.trim().is_empty()));
                self.spawn_subagent(id, name, task, prompt, host, true, cx);
            }
            Some("subagent_state_update") => {
                if let Some(id) = str_of(u, "subagentSessionId") {
                    let state = SubagentState::from_air(u["state"].as_str().unwrap_or(""));
                    self.set_subagent_state(&id, state, cx);
                }
            }
            Some("subagent_update") => {
                let Some(id) = str_of(u, "sessionId") else {
                    return;
                };
                let title = str_of(u, "title").filter(|t| !t.trim().is_empty());
                let description = str_of(u, "description").filter(|t| !t.trim().is_empty());
                if !self.subagents.iter().any(|s| s.id == id) {
                    let name = title
                        .clone()
                        .or_else(|| description.clone())
                        .unwrap_or_else(|| "Subagent".into());
                    // The prompt comes as the child's first `session_message`.
                    self.spawn_subagent(
                        id.clone(),
                        name,
                        description.unwrap_or_default(),
                        None,
                        host,
                        false,
                        cx,
                    );
                } else if let Some(title) = title
                    && let Some(s) = self.subagents.iter_mut().find(|s| s.id == id)
                {
                    s.name = title;
                }
                if u["state"].is_object() {
                    self.set_subagent_state(&id, SubagentState::from_rfd(&u["state"]), cx);
                }
            }
            _ => {}
        }
    }

    /// The RFD's `session_message` on a subagent's session: what it was asked.
    pub(super) fn session_message(&mut self, u: &Value, cx: &mut Context<Self>) {
        if self.parent.is_none() {
            return;
        }
        if let Some(text) = text_of(&u["content"]) {
            self.child_prompt(text, cx);
        }
    }

    /// The id the subagent whose session is `host` has now: it may have been
    /// resumed since it started the one that names it.
    fn host_now(&self, host: Option<&str>) -> Option<String> {
        let host = host?;
        self.subagents
            .iter()
            .find(|s| s.ran_as(host))
            .map(|s| s.id.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_subagent(
        &mut self,
        id: String,
        name: String,
        task: String,
        prompt: Option<String>,
        host: Option<&str>,
        stand_in: bool,
        cx: &mut Context<Self>,
    ) {
        if self.subagents.iter().any(|s| s.id == id) {
            return;
        }
        if let Some(ix) = self
            .subagents
            .iter()
            .rposition(|s| !s.mirrored && agent_of(&s.id) == agent_of(&id))
        {
            return self.resume_subagent(ix, id, task, prompt, host, stand_in, cx);
        }
        let thread = self.child_thread(&name, cx);
        thread.update(cx, |c, cx| {
            if let Some(p) = prompt {
                c.child_prompt(p, cx);
            }
            c.child_state(SubagentState::Running, cx);
        });
        let host = self.host_now(host);
        if stand_in {
            let call = marker_call(&id, &name, &task);
            match host
                .as_deref()
                .and_then(|h| self.subagents.iter().find(|s| s.ran_as(h)))
            {
                Some(h) => h.thread.clone().update(cx, |c, cx| {
                    c.push_entry(Entry::Tool(call), cx);
                }),
                None => {
                    self.push_entry(Entry::Tool(call), cx);
                }
            }
        }
        self.subagents.push(Subagent {
            id: id.clone(),
            name,
            task,
            state: SubagentState::Running,
            started: unix_now(),
            ended: None,
            mirrored: false,
            call: None,
            earlier: Vec::new(),
            host,
            thread,
        });
        cx.emit(ThreadEvent::SubagentsChanged { spawned: Some(id) });
        self.watch_trails(cx);
        cx.notify();
    }

    /// A new generation `id` of the subagent at `ix`, which SendMessage
    /// resumed: it goes on in the same row and transcript, under its new id.
    #[allow(clippy::too_many_arguments)]
    fn resume_subagent(
        &mut self,
        ix: usize,
        id: String,
        task: String,
        prompt: Option<String>,
        host: Option<&str>,
        stand_in: bool,
        cx: &mut Context<Self>,
    ) {
        let host = self.host_now(host);
        // The ones it started name it by the id it had then.
        let previous = self.subagents[ix].id.clone();
        for s in &mut self.subagents {
            if s.host.as_deref() == Some(previous.as_str()) {
                s.host = Some(id.clone());
            }
        }
        let s = &mut self.subagents[ix];
        s.id = id.clone();
        s.earlier.push(previous);
        if !task.trim().is_empty() {
            s.task = task.clone();
        }
        s.state = SubagentState::Running;
        s.started = unix_now();
        s.ended = None;
        s.host = host.clone();
        let (name, thread) = (s.name.clone(), s.thread.clone());
        thread.update(cx, |c, cx| {
            c.trail_from = None;
            match prompt {
                Some(p) => c.child_prompt(p, cx),
                None => c.notice("Resumed", false, cx),
            }
            c.child_state(SubagentState::Running, cx);
        });
        // The parent's transcript marks where it sent the subagent more work.
        if stand_in {
            let call = marker_call(&id, &name, &task);
            match host
                .as_deref()
                .and_then(|h| self.subagents.iter().find(|s| s.ran_as(h)))
            {
                Some(h) => h.thread.clone().update(cx, |c, cx| {
                    c.push_entry(Entry::Tool(call), cx);
                }),
                None => {
                    self.push_entry(Entry::Tool(call), cx);
                }
            }
        }
        cx.emit(ThreadEvent::SubagentsChanged { spawned: Some(id) });
        self.watch_trails(cx);
        cx.notify();
    }

    fn set_subagent_state(&mut self, id: &str, state: SubagentState, cx: &mut Context<Self>) {
        let Some(s) = self.subagents.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if s.state == state {
            return;
        }
        s.state = state;
        s.ended = (!state.is_running()).then(unix_now);
        let (thread, host) = (s.thread.clone(), s.host.clone());
        thread.update(cx, |c, cx| c.child_state(state, cx));
        self.set_stand_in(id, host.as_deref(), state, cx);
        if state.is_running() {
            self.watch_trails(cx);
        }
        // Requests a subagent left unanswered go with it.
        if !state.is_running() {
            let reply = self.permission_cancelled();
            let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.permissions)
                .into_iter()
                .partition(|p| p.session.as_deref() == Some(id));
            self.permissions = keep.into();
            for req in gone {
                if let Some(conn) = &self.conn {
                    conn.respond(req.rpc_id.clone(), reply.clone());
                }
                self.after_input(&req.tool_call_id, cx);
            }
            let asked = self.native.questions.len();
            self.drop_questions_where(|_, q| q.session.as_deref() == Some(id), cx);
            if self.native.questions.len() != asked {
                self.after_input("", cx);
            }
        }
        cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
        if !state.is_running() {
            self.settle_if_done(cx);
        }
        cx.notify();
    }

    /// Keeps AIR's stand-in Agent call in step with the subagent it stands for.
    fn set_stand_in(
        &mut self,
        id: &str,
        host: Option<&str>,
        state: SubagentState,
        cx: &mut Context<Self>,
    ) {
        let marker = format!("{MARKER}{id}");
        let status = state.call_status();
        let set = move |t: &mut Thread, cx: &mut Context<Thread>| {
            if let Some(&ix) = t.tool_index.get(&marker)
                && let Some(Entry::Tool(call)) = t.entries.get(ix).map(Arc::as_ref)
                && call.status != status
                && let Some(Entry::Tool(call)) = t.entries.get_mut(ix).map(Arc::make_mut)
            {
                call.status = status;
                t.entries_changed(ix, cx);
            }
        };
        match host
            .and_then(|h| self.subagents.iter().find(|s| s.ran_as(h)))
            .map(|s| s.thread.clone())
        {
            Some(h) => h.update(cx, set),
            None => set(self, cx),
        }
    }

    // ---- transcript files ------------------------------------------------

    /// Where Claude Code writes the transcript of each running subagent.
    fn trail_paths(&self, cx: &App) -> Vec<TrailRead> {
        let Some(session) = self.session_id.as_deref() else {
            return Vec::new();
        };
        self.subagents
            .iter()
            .filter(|s| s.state.is_running() && !s.mirrored)
            .map(|s| TrailRead {
                path: subagent_trail::transcript_path(&self.cwd, session, &s.id),
                // The adapter drops a resumed run's updates
                // (claude-agent-acp#1649), so its calls come from the file.
                steps: (agent_of(&s.id) != s.id).then(|| (s.thread.read(cx).trail_from, s.started)),
                thread: s.thread.clone(),
            })
            .collect()
    }

    /// Reads the transcripts of Claude's running subagents every few seconds,
    /// until none runs. A session on a server has them there, not here.
    fn watch_trails(&mut self, cx: &mut Context<Self>) {
        if self._trail_watch.is_some()
            || self.remote
            || self.parent.is_some()
            || self.kind != AgentKind::Claude
            || self.trail_paths(cx).is_empty()
        {
            return;
        }
        self._trail_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(reads) = this.update(cx, |t, cx| t.trail_paths(cx)) else {
                    return;
                };
                if reads.is_empty() {
                    let _ = this.update(cx, |t, _| t._trail_watch = None);
                    return;
                }
                let (threads, asks): (Vec<_>, Vec<_>) = reads
                    .into_iter()
                    .map(|r| (r.thread, (r.path, r.steps)))
                    .unzip();
                let found: Vec<TrailFound> = cx
                    .background_executor()
                    .spawn(async move {
                        asks.iter()
                            .map(|(path, steps)| {
                                let activity = subagent_trail::read(path);
                                let steps = steps.and_then(|(from, since)| {
                                    subagent_trail::read_steps(path, from, since)
                                });
                                (activity, steps)
                            })
                            .collect()
                    })
                    .await;
                let shown = this.update(cx, |_, cx| {
                    for (thread, (activity, steps)) in threads.into_iter().zip(found) {
                        thread.update(cx, |c, cx| {
                            if let Some((steps, next)) = steps {
                                c.take_trail_steps(steps, next, cx);
                            }
                            c.set_trail(activity, cx);
                        });
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(TRAIL_EVERY).await;
            }
        }));
    }

    /// Takes what a subagent's transcript says, and redraws so its age counts.
    fn set_trail(&mut self, activity: Option<Activity>, cx: &mut Context<Self>) {
        if !self.is_busy() {
            return;
        }
        self.trail = activity;
        cx.notify();
    }

    /// Shows the tool calls a resumed subagent's transcript holds, as if they
    /// had come live. A live update for the same call later lands on it.
    fn take_trail_steps(&mut self, steps: Vec<Step>, next: u64, cx: &mut Context<Self>) {
        if !self.is_busy() {
            return;
        }
        self.trail_from = Some(next);
        for step in steps {
            let Some(id) = str_of(&step.update, "toolCallId") else {
                continue;
            };
            if step.opens {
                // A live update showed it already.
                if self.tool_index.contains_key(&id) {
                    continue;
                }
                self.trail_calls.push(id);
            } else {
                let open = self.trail_calls.len();
                self.trail_calls.retain(|c| *c != id);
                if self.trail_calls.len() == open {
                    continue;
                }
            }
            self.upsert_tool(&step.update, cx);
        }
    }

    /// Ends the calls from a subagent's transcript whose results it never
    /// read, as the subagent ended.
    fn close_trail_calls(&mut self, state: SubagentState, cx: &mut Context<Self>) {
        let status = match state {
            SubagentState::Completed => "completed",
            _ => "failed",
        };
        for id in std::mem::take(&mut self.trail_calls) {
            if let Some(&ix) = self.tool_index.get(&id)
                && let Some(Entry::Tool(t)) = self.entries.get(ix).map(Arc::as_ref)
                && matches!(t.status, ToolStatus::Pending | ToolStatus::InProgress)
            {
                self.upsert_tool(&json!({ "toolCallId": id, "status": status }), cx);
            }
        }
        self.trail_from = None;
    }

    /// Ends every subagent still running: the agent behind them is gone.
    pub(super) fn stop_subagents(&mut self, cx: &mut Context<Self>) {
        let running: Vec<String> = self
            .subagents
            .iter()
            .filter(|s| s.state.is_running())
            .map(|s| s.id.clone())
            .collect();
        for id in running {
            self.set_subagent_state(&id, SubagentState::Cancelled, cx);
        }
    }

    /// Ends the subagents that ran inside a Task call: the turn that call
    /// belongs to was stopped, and some agents never close it.
    pub(super) fn stop_task_subagents(&mut self, cx: &mut Context<Self>) {
        let running: Vec<String> = self
            .subagents
            .iter()
            .filter(|s| s.mirrored && s.state.is_running())
            .map(|s| s.id.clone())
            .collect();
        for id in running {
            self.set_subagent_state(&id, SubagentState::Cancelled, cx);
        }
    }

    /// Mirrors a Task call, or a call made under one, into its subagent.
    pub(super) fn mirror_subagent(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.parent.is_some() {
            return;
        }
        let Some(Entry::Tool(t)) = self.entries.get(ix).map(Arc::as_ref) else {
            return;
        };
        if t.id.starts_with(MARKER) {
            return;
        }
        if t.is_subagent() {
            let (id, state) = (t.id.clone(), SubagentState::of_call(t.status));
            let input = |k: &str| {
                t.raw_input
                    .as_ref()
                    .and_then(|i| str_of(i, k))
                    .filter(|s| !s.trim().is_empty())
            };
            let name = input("description")
                .or_else(|| Some(t.title.clone()).filter(|s| !s.trim().is_empty()))
                .unwrap_or_else(|| "Subagent".into());
            let task = input("prompt").unwrap_or_default();
            // A child session that already stands for this call is the subagent.
            if self
                .subagents
                .iter()
                .any(|s| !s.mirrored && s.call.as_deref() == Some(id.as_str()))
            {
                return;
            }
            match self.subagents.iter().position(|s| s.id == id) {
                None => {
                    let thread = self.child_thread(&name, cx);
                    thread.update(cx, |c, cx| {
                        if !task.is_empty() {
                            c.child_prompt(task.clone(), cx);
                        }
                        c.child_state(state, cx);
                    });
                    self.subagents.push(Subagent {
                        id: id.clone(),
                        name,
                        task,
                        state,
                        started: unix_now(),
                        ended: (!state.is_running()).then(unix_now),
                        mirrored: true,
                        call: None,
                        earlier: Vec::new(),
                        host: None,
                        thread,
                    });
                    cx.emit(ThreadEvent::SubagentsChanged { spawned: Some(id) });
                }
                Some(i) => {
                    let s = &mut self.subagents[i];
                    // OpenCode and Droid open the call first and send what it
                    // asks in a later update.
                    let asked = !task.is_empty() && s.task != task;
                    if asked {
                        let first = s.task.is_empty();
                        s.task = task.clone();
                        let thread = s.thread.clone();
                        if first {
                            thread.update(cx, |c, cx| c.child_prompt_first(task, cx));
                        }
                    }
                    let s = &mut self.subagents[i];
                    if asked && s.name == name && s.state == state {
                        cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
                    }
                    if s.name != name || s.state != state {
                        s.name = name;
                        if s.state != state {
                            s.state = state;
                            s.ended = (!state.is_running()).then(unix_now);
                            let thread = s.thread.clone();
                            thread.update(cx, |c, cx| c.child_state(state, cx));
                        }
                        cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
                    }
                }
            }
            return;
        }
        let Some(parent) = t.parent.as_deref() else {
            return;
        };
        let Some(s) = self.subagents.iter().find(|s| s.mirrored && s.id == parent) else {
            return;
        };
        let (thread, call) = (s.thread.clone(), t.clone());
        thread.update(cx, |c, cx| c.put_tool(call, cx));
    }

    // ---- saving and reopening ----------------------------------------------

    pub fn subagent_records(&self, cx: &gpui::App) -> Vec<SubagentRecord> {
        self.subagents
            .iter()
            .filter(|s| !s.mirrored)
            .map(|s| SubagentRecord {
                id: s.id.clone(),
                name: s.name.clone(),
                task: s.task.clone(),
                state: s.state,
                started: s.started,
                ended: s.ended,
                host: s.host.clone(),
                call: s.call.clone(),
                earlier: s.earlier.clone(),
                entries: s.thread.read(cx).entries().to_vec(),
            })
            .collect()
    }

    /// Takes the subagents a transcript saved, and mirrors the Task calls in
    /// its entries again. `reopened`: this process runs the agent now, so what
    /// was running then is not anymore.
    pub(super) fn load_subagents(
        &mut self,
        records: Vec<SubagentRecord>,
        reopened: bool,
        cx: &mut Context<Self>,
    ) {
        if self.parent.is_some() {
            return;
        }
        let before = self.subagents.len();
        let mut changed = false;
        for r in records {
            // The child session is the subagent its Agent call stands for:
            // drop the mirror made of that call before the record came.
            if let Some(call) = r.call.as_deref()
                && let Some(m) = self
                    .subagents
                    .iter()
                    .position(|s| s.mirrored && s.id == call)
            {
                self.subagents.remove(m);
                changed = true;
            }
            let state = if reopened && r.state.is_running() {
                SubagentState::Cancelled
            } else {
                r.state
            };
            let ended = if state.is_running() {
                None
            } else {
                r.ended.or(Some(r.started))
            };
            match self
                .subagents
                .iter_mut()
                .find(|s| !s.mirrored && same_run((&s.id, &s.earlier), (&r.id, &r.earlier)))
            {
                Some(s) => {
                    changed |= s.id != r.id
                        || s.host != r.host
                        || s.name != r.name
                        || s.task != r.task
                        || s.state != state
                        || s.started != r.started
                        || s.ended != ended;
                    // A resume gave it a new id and start since the row was made.
                    s.id = r.id;
                    s.started = r.started;
                    s.host = r.host;
                    s.name = r.name;
                    s.task = r.task;
                    s.ended = ended;
                    s.state = state;
                    if r.call.is_some() {
                        s.call = r.call;
                    }
                    s.earlier = r.earlier;
                    let thread = s.thread.clone();
                    // The saved entries already say how it ended.
                    thread.update(cx, |c, cx| {
                        c.show_entries(r.entries, cx);
                        c.follow_state(state, cx);
                    });
                }
                None => {
                    let thread = self.child_thread(&r.name, cx);
                    thread.update(cx, |c, cx| {
                        c.set_entries(r.entries);
                        c.turn_user = c
                            .entries
                            .iter()
                            .position(|e| matches!(&**e, Entry::User { .. }));
                        c.follow_state(state, cx);
                    });
                    self.subagents.push(Subagent {
                        id: r.id,
                        name: r.name,
                        task: r.task,
                        state,
                        started: r.started,
                        ended,
                        mirrored: false,
                        call: r.call,
                        earlier: r.earlier,
                        host: r.host,
                        thread,
                    });
                }
            }
        }
        // Stand-ins of subagents that ended after the transcript was saved.
        let states: Vec<(String, Option<String>, SubagentState)> = self
            .subagents
            .iter()
            .filter(|s| !s.mirrored)
            .map(|s| (s.id.clone(), s.host.clone(), s.state))
            .collect();
        for (id, host, state) in states {
            self.set_stand_in(&id, host.as_deref(), state, cx);
        }
        self.mirror_all(cx);
        // A phone that watches a server's session through the app hears of a
        // subagent's new state from this event alone.
        if changed || self.subagents.len() != before {
            cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
        }
        self.watch_trails(cx);
    }

    /// Mirrors every Task call in the transcript, with the time of the prompt it answered.
    fn mirror_all(&mut self, cx: &mut Context<Self>) {
        let mut calls: Vec<(String, u64, Vec<Arc<Entry>>)> = Vec::new();
        let mut at = unix_now();
        for e in &self.entries {
            match &**e {
                Entry::User { at: a, .. } => at = *a,
                Entry::Tool(t) if t.is_subagent() && !t.id.starts_with(MARKER) => {
                    calls.push((t.id.clone(), at, Vec::new()))
                }
                Entry::Tool(t) => {
                    if let Some(c) = t
                        .parent
                        .as_deref()
                        .and_then(|p| calls.iter_mut().find(|c| c.0 == p))
                    {
                        c.2.push(e.clone());
                    }
                }
                _ => {}
            }
        }
        for (id, at, mut entries) in calls {
            let Some(&ix) = self.tool_index.get(&id) else {
                continue;
            };
            self.mirror_subagent(ix, cx);
            let Some(s) = self.subagents.iter_mut().find(|s| s.mirrored && s.id == id) else {
                continue;
            };
            s.started = at;
            if !s.state.is_running() {
                s.ended = Some(at);
            }
            if !s.task.is_empty() {
                entries.insert(
                    0,
                    Arc::new(Entry::User {
                        text: s.task.clone(),
                        at,
                        elapsed_ms: None,
                        message_id: None,
                        tokens: None,
                        shell_changes: Vec::new(),
                    }),
                );
            }
            let thread = s.thread.clone();
            thread.update(cx, |c, cx| c.show_entries(entries, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_read_from_both_forms() {
        assert_eq!(
            SubagentState::from_air("completed"),
            SubagentState::Completed
        );
        assert_eq!(SubagentState::from_air("failed"), SubagentState::Failed);
        assert_eq!(
            SubagentState::from_air("disconnected"),
            SubagentState::Cancelled
        );
        assert_eq!(
            SubagentState::from_rfd(&json!({"state": "running"})),
            SubagentState::Running
        );
        assert_eq!(
            SubagentState::from_rfd(&json!({"state": "requires_action"})),
            SubagentState::Running
        );
        assert_eq!(
            SubagentState::from_rfd(&json!({"state": "idle", "stopReason": "end_turn"})),
            SubagentState::Completed
        );
        assert_eq!(
            SubagentState::from_rfd(&json!({"state": "idle", "stopReason": "cancelled"})),
            SubagentState::Cancelled
        );
        assert_eq!(
            SubagentState::from_rfd(&json!({"state": "idle", "stopReason": "error"})),
            SubagentState::Failed
        );
    }

    #[test]
    fn agent_calls_name_their_subagent() {
        let stand_in = marker_call("ab12", "Run tests", "cargo test");
        assert_eq!(stand_in.subagent_id(), Some("ab12"));
        assert!(stand_in.is_subagent());
        let mut task = stand_in.clone();
        task.id = "toolu_1".into();
        assert_eq!(task.subagent_id(), Some("toolu_1"));
        let mut bash = task.clone();
        (bash.tool_name, bash.raw_input, bash.title) = (Some("Bash".into()), None, "ls".into());
        assert_eq!(bash.subagent_id(), None);
    }

    #[test]
    fn a_resumed_generation_runs_the_same_agent() {
        assert_eq!(agent_of("a0d2:generation:2"), "a0d2");
        assert_eq!(agent_of("a0d2:generation:1760000000000"), "a0d2");
        assert_eq!(agent_of("a0d2"), "a0d2");
        assert_ne!(agent_of("a0d2"), agent_of("b1c3:generation:2"));
    }

    #[test]
    fn a_record_keeps_its_earlier_generations() {
        let old: SubagentRecord = serde_json::from_value(json!({
            "id": "a1", "name": "Fix", "state": "completed", "started": 5
        }))
        .unwrap();
        assert!(old.earlier.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("earlier"));
        let resumed = SubagentRecord {
            id: "a1:generation:2".into(),
            earlier: vec!["a1".into()],
            ..old
        };
        let back: SubagentRecord =
            serde_json::from_str(&serde_json::to_string(&resumed).unwrap()).unwrap();
        assert_eq!(back.earlier, ["a1"]);
    }

    #[test]
    fn a_session_is_the_run_it_was_a_generation_ago() {
        let earlier = vec!["a1b2".to_string(), "a1b2:generation:1".to_string()];
        let now = "a1b2:generation:2";
        assert!(ran_as(now, &earlier, now));
        assert!(ran_as(now, &earlier, "a1b2"));
        assert!(ran_as(now, &earlier, "a1b2:generation:1"));
        assert!(!ran_as(now, &earlier, "c3d4"));
        // Another generation of the same agent that this run never was.
        assert!(!ran_as(now, &earlier, "a1b2:generation:3"));
    }

    #[test]
    fn a_record_a_generation_ahead_is_the_row_already_shown() {
        let none: &[String] = &[];
        let earlier = vec!["a1b2".to_string()];
        // The server resumed it; the app still has the row under the first id.
        assert!(same_run(("a1b2", none), ("a1b2:generation:1", &earlier)));
        // A record saved before the resume, read after it.
        assert!(same_run(("a1b2:generation:1", &earlier), ("a1b2", none)));
        assert!(same_run(("a1b2", none), ("a1b2", none)));
        assert!(!same_run(("a1b2", none), ("c3d4", none)));
        // The same agent is not enough: the record must name the row's id.
        assert!(!same_run(("a1b2", none), ("a1b2:generation:1", none)));
    }

    #[test]
    fn prompts_come_as_text_or_blocks() {
        assert_eq!(text_of(&json!("do it")).as_deref(), Some("do it"));
        assert_eq!(
            text_of(&json!([{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]))
                .as_deref(),
            Some("a\nb")
        );
        assert_eq!(text_of(&json!("  ")), None);
    }
}
