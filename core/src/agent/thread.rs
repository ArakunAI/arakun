//! One agent session with one agent process, as a GPUI entity. Claude speaks
//! ACP; Droid speaks its native `stream-jsonrpc` (see `native.rs`) unless
//! `ARAKUN_DROID_ACP=1` keeps it on ACP too.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use futures::StreamExt as _;
use futures::channel::mpsc as fmpsc;
use futures::future::{FutureExt as _, Shared};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Task, WeakEntity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::AgentKind;
use super::attach;
use super::auth;
use super::diff;
use super::launch;
use super::ledger;
use super::limit_wait;
use super::loops::{self, Stuck};
use super::rpc::{Connection, Dialect, Incoming, RpcError, unix_now, uuid_v4};
use super::seats;
use super::shell_diff::{self, ShellChange, Snapshot};
use crate::automation::approval::Approval;
use crate::stored::Problem;
use crate::t;
use crate::vcs::{checkpoint, history};

// Children of this module so they can reach the private state of `Thread`.
#[path = "acp.rs"]
mod acp;
#[path = "automation_card.rs"]
mod automation_card;
#[path = "diff_pack.rs"]
mod diff_pack;
#[path = "native.rs"]
mod native;
#[path = "opening.rs"]
mod opening;
#[path = "secret_card.rs"]
mod secret_card;
pub use secret_card::AgentPlace;
#[path = "subagents.rs"]
mod subagents;
pub use automation_card::AUTOMATION_WAIT;
pub use native::{
    AskUserRequest, Backend, ModelInfo, NativeSettings, Question, RewindPlan, Setting,
    SettingOption, SpecPlan, apply_setting, effort_name, fmt_count, setting_label, setting_options,
};
pub use opening::Folder;
pub use subagents::{LiveWork, Subagent, SubagentRecord, SubagentState, open_step};

#[derive(Clone, Debug, PartialEq)]
pub enum ThreadStatus {
    Connecting,
    Idle,
    Working,
    NeedsInput,
    Error(String),
}

/// Where a session failed, for crash reports. Only fixed labels and numbers,
/// never the message: that can hold a project's name or a credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailedAt {
    /// Finding or installing the agent's program.
    Resolve,
    /// Starting its process.
    Spawn,
    /// The `initialize` request, with the error's JSON-RPC code.
    Initialize(i64),
    /// Opening the session; the code is `None` when the reply had no session id.
    Session(Option<i64>),
    /// A turn, with the error's JSON-RPC code.
    Turn(i64),
    /// The process stopped answering during a turn.
    Disconnected,
    /// The process exited; its exit code, or the signal that ended it (negative).
    Exited(Option<i64>),
}

impl FailedAt {
    pub fn stage(self) -> &'static str {
        match self {
            FailedAt::Resolve => "resolve",
            FailedAt::Spawn => "spawn",
            FailedAt::Initialize(_) => "initialize",
            FailedAt::Session(_) => "session",
            FailedAt::Turn(_) => "turn",
            FailedAt::Disconnected => "disconnected",
            FailedAt::Exited(_) => "exited",
        }
    }

    /// The JSON-RPC error code, or the exit code for [`FailedAt::Exited`].
    pub fn code(self) -> Option<i64> {
        match self {
            FailedAt::Initialize(c) | FailedAt::Turn(c) => Some(c),
            FailedAt::Session(c) | FailedAt::Exited(c) => c,
            _ => None,
        }
    }
}

/// The working files of a checkout when a turn started.
#[derive(Clone)]
struct TurnFiles {
    files: Snapshot,
    /// None when checkpoints are off: the files are then written and not kept.
    checkpoint: Option<checkpoint::Checkpoint>,
    /// The turn as the history counts open ones; it closes when this is dropped.
    open: Option<Arc<history::OpenTurn>>,
}

/// The working files of the checkout at `cwd` as a turn starts: kept as a
/// checkpoint with `meta`, or only written when checkpoints are off. What
/// changed since the last history entry is recorded first, as not this turn's.
fn turn_start(cwd: &Path, meta: Option<checkpoint::Meta>) -> Option<TurnFiles> {
    let Some(meta) = meta else {
        return shell_diff::snapshot(cwd).map(|files| TurnFiles {
            files,
            checkpoint: None,
            open: None,
        });
    };
    let cp = checkpoint::take(cwd, &meta)?;
    let top = checkpoint::top_of(cwd)?;
    // With another turn open, what changed is likely that turn's work.
    if history::turns_open(&top) == 0 {
        history::record_outside(&top, &cp);
    }
    let open = history::open_turn(&top, meta.session.as_deref(), Some(&cp));
    Some(TurnFiles {
        files: cp.files.clone(),
        checkpoint: Some(cp),
        open: Some(Arc::new(open)),
    })
}

/// The working files as the turn that began at `start` ends, with the turn
/// recorded in the environment's history.
fn turn_end(
    cwd: &Path,
    start: &TurnFiles,
    meta: Option<checkpoint::Meta>,
    who: history::Who,
) -> Option<Snapshot> {
    let (Some(meta), Some(before)) = (meta, &start.checkpoint) else {
        return shell_diff::snapshot(cwd);
    };
    let after = checkpoint::take(cwd, &meta)?;
    let shared = start.open.as_ref().is_some_and(|turn| turn.shared());
    history::record_turn(cwd, before, &after, who, shared);
    Some(after.files)
}

/// The code in a process's exit status as Rust prints it: `exit status: 1` on
/// Unix, `exit code: 1` on Windows, and `signal: 9 (SIGKILL)` as -9. Windows
/// prints a crash's NTSTATUS in hex (`exit code: 0xc0000005`).
fn exit_code(status: &str) -> Option<i64> {
    let (head, rest) = status.split_once(':')?;
    let word = rest.split_whitespace().next()?;
    let n = match word.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).ok()?,
        None => word.parse().ok()?,
    };
    match head.trim() {
        // l10n: what Rust prints for an exit status, matched as is.
        "exit status" | "exit code" => Some(n),
        "signal" => Some(-n),
        _ => None,
    }
}

/// What the shell persists in its session list.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionMeta {
    pub agent: AgentKind,
    /// The agent's ACP session id, once the session exists.
    pub session_id: Option<String>,
    pub title: String,
    pub cwd: PathBuf,
    pub created: u64,
    pub updated: u64,
    /// The GitHub pull request the session opened or last pushed to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// Claude Code: the seat (`seats`) the session runs on, kept for its
    /// whole life so a resumed session goes on with the same account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// The [`seats::fingerprint`] of that seat's token when the session last
    /// started on it, never the token: a different one under the same name
    /// may be another account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Not a secret: a fingerprint of the token.
    pub seat_key: Option<String>,
    /// What the session is for; files from before it read as Code.
    #[serde(default, skip_serializing_if = "is_code")]
    pub focus: super::Focus,
    /// What the session is set to (its model, reasoning, fast mode and mode),
    /// by [`Setting::key`]. The agent process that resumes it is given them
    /// again: Claude's would start on the model `settings.json` names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
}

fn is_code(focus: &super::Focus) -> bool {
    *focus == super::Focus::Code
}

impl SessionMeta {
    /// A session not started yet: no agent session, no title.
    pub fn new(agent: AgentKind, cwd: PathBuf, focus: super::Focus) -> Self {
        let now = unix_now();
        SessionMeta {
            agent,
            session_id: None,
            title: String::new(),
            cwd,
            created: now,
            updated: now,
            pr: None,
            seat: None,
            seat_key: None,
            focus,
            settings: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    Text {
        text: String,
    },
    Diff {
        path: PathBuf,
        old_text: Option<String>,
        new_text: String,
    },
    Terminal {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub title: String,
    /// ACP tool kind: read, edit, delete, move, search, execute, think, fetch, switch_mode, other.
    pub kind: String,
    pub status: ToolStatus,
    #[serde(default)]
    pub content: Vec<ToolContent>,
    #[serde(default)]
    pub locations: Vec<PathBuf>,
    #[serde(default)]
    pub raw_input: Option<Value>,
    #[serde(default)]
    pub raw_output: Option<String>,
    /// Lines added/removed by this call's diffs.
    #[serde(default)]
    pub added: u32,
    #[serde(default)]
    pub removed: u32,
    /// The end of what a command printed, sent through ACP's
    /// `_meta.terminal_output` extension. Only the tail is kept: a noisy build
    /// would otherwise grow it, the transcript and every redraw without end.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub terminal_output: String,
    /// Lines cut from the start of `terminal_output` to keep it short.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub terminal_dropped_lines: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// How long it ran, with any wait for a permission. `None` while it runs, and for a call read back from
    /// the agent's own history, which does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// Claude Code: the Agent call whose subagent made this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Claude Code's own name for the tool: Agent, Bash, Read…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// The secret file the call reads, as the agent named it
    /// ([`super::secret_reads::tool_reads`]). Its output stays hidden until
    /// the user shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Not a secret: the name of the file that holds one.
    pub secret: Option<String>,
    /// The images the tool returned, such as a screenshot, saved with the
    /// pasted ones so they go when the session does
    /// ([`attach::save_tool_image`]). Their place in the content is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<PathBuf>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// How much of a command's output a tool call keeps. The card shows 40 lines,
/// and the phone, the log and loop detection read only the end too.
const TERMINAL_KEEP: usize = 64 * 1024;

impl ToolCall {
    /// Shows "Answered" for the call's output: agents echo a form's answers
    /// into it, and a password must not show again.
    pub fn hide_answer(&mut self) {
        self.content.clear();
        self.raw_output = Some("Answered".to_string());
    }

    /// Adds what a command printed, then drops whole lines from the start once
    /// the output is twice `TERMINAL_KEEP`, so the cost of cutting is spread
    /// over many appends.
    pub fn push_terminal_output(&mut self, data: &str) {
        self.terminal_output.push_str(data);
        let len = self.terminal_output.len();
        if len <= 2 * TERMINAL_KEEP {
            return;
        }
        let mut cut = len - TERMINAL_KEEP;
        while !self.terminal_output.is_char_boundary(cut) {
            cut += 1;
        }
        // Start at a line so an escape sequence isn't cut in half. One line
        // longer than the whole tail is cut where it is.
        // Not when that newline ends the output: the tail would be empty.
        if let Some(nl) = self.terminal_output[cut..].find('\n')
            && cut + nl + 1 < len
        {
            cut += nl + 1;
        }
        // A line cut through the middle still counts once, by its kept end.
        let dropped = self.terminal_output[..cut].bytes().filter(|&b| b == b'\n');
        self.terminal_dropped_lines += dropped.count() as u64;
        self.terminal_output.drain(..cut);
    }

    /// A call that runs a subagent (Claude's Agent/Task, Droid's Task).
    /// Droid's Task is titled "Task <description>"; the title must not match
    /// other Task* tools such as TaskStop or TaskOutput.
    pub fn is_subagent(&self) -> bool {
        matches!(self.tool_name.as_deref(), Some("Agent" | "Task"))
            || self.title == "Task"
            || self.title.starts_with("Task ")
            || self
                .raw_input
                .as_ref()
                .is_some_and(|i| i.get("subagent_type").is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanEntry {
    pub content: String,
    #[serde(default)]
    pub priority: String,
    pub status: PlanStatus,
}

/// Where a plan entry stands. Stored in transcripts and sent by agents as
/// snake_case strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
    /// A status this version does not know; shown like `Pending`.
    #[serde(other)]
    Unknown,
}

impl PlanStatus {
    /// Reads a status the agent wrote as plain text, like Droid's
    /// "[in_progress] Do x".
    pub fn parse(s: &str) -> Self {
        parse_snake(s).unwrap_or(Self::Unknown)
    }
}

/// A snake_case string as one of the enums above, through their serde names
/// so the names live in one place.
fn parse_snake<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(Value::from(s)).ok()
}

/// How a notice from arakun shows besides its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeMark {
    /// Still going (a spinner); `update_notice` settles it.
    Busy,
    Passed,
}

/// A line of a file a notice points at, like an error a check printed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticePlace {
    pub path: String,
    pub line: u32,
    pub message: String,
}

// Tool calls are most of a transcript; boxing them would only add a hop.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Entry {
    User {
        text: String,
        /// Unix seconds when it was sent.
        at: u64,
        /// How long the turn it started took, once it settled.
        #[serde(default)]
        elapsed_ms: Option<u64>,
        /// What rewinding refers to: Droid's id for the message; for ACP the
        /// agent's id for the message before it ("" when it is the first).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        /// Tokens the turn used, once it settled and when the agent reports usage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens: Option<u64>,
        /// Files the turn's shell commands changed that its edit tools didn't.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        shell_changes: Vec<ShellChange>,
    },
    /// The agent started a turn with no prompt, as Claude does once a
    /// background task finished. What follows is that turn's, not the
    /// prompt's before it.
    AutoTurn {
        /// Unix seconds when it started.
        at: u64,
        /// How long the turn took, once it ended.
        #[serde(default)]
        elapsed_ms: Option<u64>,
        /// Tokens the turn used, when the agent reports usage.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens: Option<u64>,
        /// What woke the agent, as it says it: a background task's end, a
        /// wakeup.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cause: Option<String>,
    },
    Agent {
        text: String,
    },
    Thought {
        text: String,
    },
    Tool(ToolCall),
    Plan {
        entries: Vec<PlanEntry>,
    },
    Notice {
        text: String,
        #[serde(default)]
        error: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mark: Option<NoticeMark>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        places: Vec<NoticePlace>,
    },
    /// The conversation was summarized to free context; `before`/`after` are
    /// the context used, in percent, when known.
    Compacted {
        #[serde(default)]
        removed: u64,
        #[serde(default)]
        before: Option<u64>,
        #[serde(default)]
        after: Option<u64>,
    },
    /// An entry of a newer Arakun, or one with something new in it, as it
    /// came: this build can't show it, and saves it back unchanged.
    #[serde(untagged)]
    Unknown(Value),
}

impl Entry {
    /// Whether a turn starts here: a prompt, or the agent going on by itself.
    pub fn opens_turn(&self) -> bool {
        matches!(self, Entry::User { .. } | Entry::AutoTurn { .. })
    }
}

/// How long the latest turn took, once it settled.
pub fn last_turn_ms(entries: &[Arc<Entry>]) -> Option<u64> {
    match entries.iter().rev().find(|e| e.opens_turn()).map(|e| &**e) {
        Some(Entry::User { elapsed_ms, .. } | Entry::AutoTurn { elapsed_ms, .. }) => *elapsed_ms,
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    /// allow_once, allow_always, reject_once or reject_always.
    pub kind: String,
}

impl PermissionOption {
    pub fn is_allow(&self) -> bool {
        self.kind.starts_with("allow")
    }
}

impl PermissionRequest {
    /// Whether it is answered only with the session in view: a plan, use of
    /// the keychain, or an automation.
    pub fn in_session(&self) -> bool {
        self.plan.is_some() || self.keychain.is_some() || self.automation.is_some()
    }

    /// A request for tests in other modules, which cannot set `rpc_id`.
    #[cfg(test)]
    pub(crate) fn for_test(title: &str, plan: Option<SpecPlan>) -> Self {
        Self {
            rpc_id: Value::Null,
            tool_call_id: String::new(),
            title: title.to_string(),
            options: Vec::new(),
            plan,
            session: None,
            secret: None,
            keychain: None,
            automation: None,
            fs_read: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PermissionRequest {
    rpc_id: Value,
    pub tool_call_id: String,
    pub title: String,
    pub options: Vec<PermissionOption>,
    /// Set when native Droid asks to leave spec mode with this plan.
    pub plan: Option<SpecPlan>,
    /// The subagent session asking, when it is not this one.
    pub session: Option<String>,
    /// The secret file the call would read, when that is why it asks.
    // Not a secret: the name of the file that holds one.
    pub secret: Option<String>,
    /// The keychain's secret the agent wants, when Arakun asks whether the
    /// project may use the keychain (`super::secret::AskedKeychain`).
    pub keychain: Option<String>,
    /// What the agent asks to do with an automation, when this is
    /// [`Thread::ask_automation`]'s card.
    pub automation: Option<Box<Approval>>,
    /// Set when Arakun asks itself, before it answers the agent's
    /// `fs/read_text_file` with these params: `rpc_id` is that request's.
    fs_read: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// A session config option (ACP `configOptions`): mode, model, effort, ...
#[derive(Clone, Debug)]
pub struct ConfigOption {
    pub id: String,
    pub name: String,
    pub category: Option<String>,
    pub current: String,
    pub options: Vec<Choice>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Tokens in the context window (ACP `usage_update`; native Droid: its
    /// compaction meter, see `native::compaction_meter`).
    pub context_used: Option<u64>,
    pub context_size: Option<u64>,
    /// Session cost so far, with its currency.
    pub cost: Option<(f64, String)>,
    /// The cost is what the tokens would cost at API prices, not a charge:
    /// Claude Code signed in to a claude.ai plan.
    pub cost_estimate: bool,
    /// ACP: summed over prompt responses that report usage. Native Droid:
    /// the session totals, subagents included.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub thinking_tokens: u64,
    /// Factory Standard Credits the session has used (native Droid only).
    pub credits: Option<u64>,
    /// The model the last reported usage belongs to.
    pub model: Option<String>,
    /// The claude.ai plan limit Claude Code last warned about.
    #[serde(skip)]
    pub limit: Option<PlanLimit>,
    /// Unix seconds when a turn last used the model, so a reopened session
    /// knows whether the provider's prompt cache has expired since.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replied_at: Option<u64>,
}

/// A claude.ai plan window (5 hours, a week) as a `rate_limit_event` reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanLimit {
    pub window: LimitWindow,
    pub status: LimitStatus,
    pub used_percent: Option<u64>,
    /// Unix seconds.
    pub resets_at: Option<u64>,
}

/// Which plan window a [`PlanLimit`] is about (`rateLimitType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitWindow {
    FiveHour,
    SevenDay,
    SevenDayOpus,
    SevenDaySonnet,
    Overage,
    SevenDayOverageIncluded,
    #[serde(other)]
    Unknown,
}

/// How close a [`PlanLimit`] is (`status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitStatus {
    Allowed,
    AllowedWarning,
    Rejected,
    #[serde(other)]
    Unknown,
}

impl LimitStatus {
    pub fn parse(s: &str) -> Self {
        parse_snake(s).unwrap_or(Self::Unknown)
    }
}

impl PlanLimit {
    fn from_json(v: &Value) -> Option<Self> {
        let status = LimitStatus::parse(v["status"].as_str()?);
        // Claude Code reports a fraction; the /usage endpoint a percentage.
        let used_percent = v["utilization"]
            .as_f64()
            .filter(|u| u.is_finite() && *u >= 0.)
            .map(|u| if u <= 1. { u * 100. } else { u }.round() as u64);
        Some(PlanLimit {
            window: v["rateLimitType"]
                .as_str()
                .and_then(parse_snake)
                .unwrap_or(LimitWindow::FiveHour),
            status,
            used_percent,
            resets_at: v["resetsAt"].as_f64().filter(|t| *t > 0.).map(|t| t as u64),
        })
    }

    fn window_label(&self) -> SharedString {
        match self.window {
            LimitWindow::FiveHour => t!("agent-thread-limit-five-hour"),
            LimitWindow::SevenDay => t!("agent-thread-limit-weekly"),
            LimitWindow::SevenDayOpus => t!("agent-thread-limit-opus-weekly"),
            LimitWindow::SevenDaySonnet => t!("agent-thread-limit-sonnet-weekly"),
            LimitWindow::Overage | LimitWindow::SevenDayOverageIncluded => {
                t!("agent-thread-limit-extra-usage")
            }
            LimitWindow::Unknown => t!("agent-thread-limit-plan"),
        }
    }

    /// "5h limit 82%", "5h limit reached · resets 15:40"; None while nothing is near.
    pub fn label(&self) -> Option<String> {
        let name = self.window_label();
        if self.status == LimitStatus::Rejected {
            let label = match self.resets_at.and_then(crate::platform::local_time) {
                Some(at) => t!(
                    "agent-thread-limit-reached-resets",
                    name = name.as_ref(),
                    time = format!("{:02}:{:02}", at.hour, at.minute)
                ),
                None => t!("agent-thread-limit-reached", name = name.as_ref()),
            };
            return Some(label.to_string());
        }
        match self.used_percent {
            Some(p) => Some(
                t!(
                    "agent-thread-limit-percent",
                    name = name.as_ref(),
                    percent = p
                )
                .to_string(),
            ),
            None if self.status == LimitStatus::AllowedWarning => {
                Some(t!("agent-thread-limit-near", name = name.as_ref()).to_string())
            }
            None => None,
        }
    }
}

/// "$0.42", "≈ $0.42" for an estimate, "<$0.01", "1.20 EUR".
pub fn fmt_cost(amount: f64, currency: &str, estimate: bool) -> String {
    let approx = if estimate { "≈ " } else { "" };
    if currency.eq_ignore_ascii_case("USD") {
        if amount > 0. && amount < 0.01 {
            return format!("{approx}<$0.01");
        }
        return format!("{approx}${amount:.2}");
    }
    format!("{approx}{amount:.2} {currency}")
}

impl Usage {
    /// New tokens in and out. Cache reads are left out: every model call re-reads
    /// the whole cached context, so counting them mostly measures the number of calls.
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens + self.cache_write_tokens
    }

    pub fn context_percent(&self) -> Option<u64> {
        match (self.context_used, self.context_size) {
            (Some(u), Some(s)) if s > 0 => Some((u * 100 + s / 2) / s),
            _ => None,
        }
    }

    /// The footer line, e.g. "12.3k tok · 4.1k credits · 15% context".
    pub fn summary(&self) -> Option<String> {
        self.summary_with(true)
    }

    /// The footer line without "15% context", for a view that shows the
    /// context on its own.
    pub fn summary_without_context(&self) -> Option<String> {
        self.summary_with(false)
    }

    fn summary_with(&self, context: bool) -> Option<String> {
        let mut parts = Vec::new();
        let tokens = self.total_tokens();
        if tokens > 0 {
            parts.push(format!("{} tok", fmt_count(tokens)));
        }
        if let Some(c) = self.credits {
            parts.push(format!("{} credits", fmt_count(c)));
        } else if let Some((amount, currency)) = &self.cost {
            parts.push(fmt_cost(*amount, currency, self.cost_estimate));
        }
        if let Some(p) = self.context_percent().filter(|_| context) {
            parts.push(format!("{p}% context"));
        }
        if let Some(l) = self.limit.as_ref().and_then(PlanLimit::label) {
            parts.push(l);
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

#[derive(Clone, Debug)]
pub enum ThreadEvent {
    /// Entries from this index on changed (an index equal to the old length means appended).
    EntriesChanged {
        from: usize,
    },
    /// The whole history was replaced (a transcript was loaded).
    Reset,
    /// Metadata changed: modes, models, config, queue, usage, commands.
    Changed,
    /// The agent's slash commands changed (also a [`ThreadEvent::Changed`]).
    CommandsChanged,
    StatusChanged,
    TitleChanged,
    NeedsPermission,
    /// A prompt turn ended; `stop_reason` is ACP's (end_turn, cancelled, ...) or "error".
    /// The work is done only if the thread is not [`Thread::in_background`] now;
    /// otherwise [`ThreadEvent::Settled`] follows once it is.
    Finished {
        stop_reason: String,
    },
    /// The work held past a turn's end (a held prompt, subagents) is done, and
    /// no turn followed it.
    Settled,
    /// The turn a usage limit ended will not continue after all (Stop, Don't
    /// continue): what waited for its end goes now.
    LimitWaitDropped,
    /// `Thread::fork` made a copy of the session under a new id.
    Forked(SessionMeta),
    /// `Thread::confirm_rewind` forked the session before `prompt`, which goes
    /// back to the composer.
    Rewound {
        meta: SessionMeta,
        prompt: String,
    },
    /// `Thread::confirm_rewind` took this session back to before `prompt`
    /// (`session/rewind`), which goes back to the composer.
    RewoundInPlace {
        prompt: String,
    },
    /// The user asked to sign in to the agent (see [`Thread::request_login`]).
    LoginRequested,
    /// The folder of a session that is still opening could not be made, and
    /// the user asked to try again (see [`Thread::folder_failed`]).
    FolderWanted,
    /// A registry agent's sign-in to run in a terminal: `command` with `env`
    /// set, which points it at the agent's private home.
    TerminalSignIn {
        command: Vec<String>,
        env: Vec<(String, String)>,
    },
    /// The rewind confirmation under the prompt at `entry` appeared, changed or went away.
    RewindChanged {
        entry: usize,
    },
    /// A settled turn's shell changes are known (see [`Thread::shell_pending`]).
    ShellChanges,
    /// The user answered the offer to use `command` as the project's check.
    CheckOffer {
        command: String,
        answer: CheckAnswer,
    },
    /// The user answered the offer to watch the pull request at `url`.
    WatchOffer {
        url: String,
        watch: bool,
    },
    /// A subagent started (its id) or changed state (see [`Thread::subagents`]).
    SubagentsChanged {
        spawned: Option<String>,
    },
    /// The user saved the secrets of a card for the project as well: the
    /// project's state lists them from now on. Names and ids only.
    SecretsSaved(Vec<super::saved_secret::Saved>),
    /// The user let the project's agents use their keychain: the project's
    /// state says so from now on.
    KeychainAllowed,
    /// A secret of a card went to the keychain.
    KeychainSaved,
    /// What the user did in a session that runs on a server (see
    /// [`Thread::set_remote`]): it is for the server to carry out.
    Remote(RemoteAction),
}

impl ThreadEvent {
    /// Whether the session's work is done with this event, so a Done notice
    /// goes out: a turn that ended well and left nothing running, or the work
    /// held past a turn settling. `in_background` is the thread's now.
    pub fn is_done(&self, in_background: bool) -> bool {
        match self {
            ThreadEvent::Finished { stop_reason } => {
                !in_background && !matches!(stop_reason.as_str(), "cancelled" | "error")
            }
            ThreadEvent::Settled => true,
            _ => false,
        }
    }
}

/// Something the user did in a server's session, which goes to the server.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteAction {
    /// `now` stops the running turn for the prompt instead of queueing it.
    Send {
        text: String,
        now: bool,
    },
    /// Stops the running turn; the queue there pauses, as it does here.
    Cancel,
    /// Takes the queued prompt `text`, seen at `index`, out of the queue:
    /// `now` sends it once the running turn stopped, otherwise it is dropped.
    Unqueue {
        index: usize,
        text: String,
        now: bool,
    },
    /// Lets the paused queue go again.
    ResumeQueue,
    /// The option picked for the permission asked. `call` is the request's
    /// tool call id, so the server refuses it once another request waits.
    Permission {
        option: String,
        call: String,
    },
    /// One answer per question, and the questionnaire's tool call id, as for
    /// `Permission`.
    Answer {
        answers: Vec<String>,
        call: String,
    },
    SkipQuestion,
    /// The secret card answered: what was typed, one value per field, or
    /// `None` to decline. Sent only over a private connection.
    Secret {
        id: u64,
        values: Option<super::secret::Typed>,
    },
    /// Copy the session into a new one there.
    Fork,
    /// Summarize the conversation so far, to free context.
    Compact,
    /// What rewinding to before the prompt at this entry would undo.
    RewindPlan(usize),
    /// Rewind to before the prompt at this entry, as the plan shown said.
    Rewind(usize),
    /// Change the model or reasoning the session is on.
    Setting(Setting, String),
}

/// What the user made of the offer to set up a check (see [`Thread::offer_check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckAnswer {
    Use,
    Edit,
    Never,
}

#[derive(Serialize, Deserialize)]
pub struct Transcript {
    pub version: u32,
    pub meta: SessionMeta,
    #[serde(with = "diff_pack")]
    pub entries: Vec<Arc<Entry>>,
    /// What the session used so far, for agents that do not report totals
    /// again when a session is reopened (Claude Code).
    #[serde(default)]
    pub usage: Usage,
    /// ACP: the agent's id for its last message (see `Thread::fork_point`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_point: Option<String>,
    /// A turn was still running when this was saved: arakun closed under it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// Saved by `arakun restart`: the interrupted turn goes on by itself on reopen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resume: bool,
    /// Saved by `arakun restart`: what it cut off, and why, told to the agent
    /// with the prompt that resumes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_note: Option<String>,
    /// Prompts still waiting their turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<String>,
    /// The conversation so far, for an agent continuing another's session; it
    /// goes out with the next prompt and is never shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<String>,
    /// Notes for the agent that no prompt took yet. They go with the next
    /// prompt, so a prompt still in `queue` keeps the note it came with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Subagents that ran as child sessions, with their own transcripts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<SubagentRecord>,
}

impl Transcript {
    /// The bytes of a transcript file. Use this, not `serde_json::to_vec`, to
    /// save one: it packs big diffs (see `diff_pack.rs`).
    pub fn to_file_bytes(&self) -> serde_json::Result<Vec<u8>> {
        diff_pack::to_file_bytes(self)
    }

    /// Runs `save`, which serializes the transcript for a file, with big diffs packed.
    pub fn for_file<R>(&self, save: impl FnOnce(&Self) -> R) -> R {
        diff_pack::for_file(self, save)
    }
}

/// Ends the turn the agent took by itself from the [`Entry::AutoTurn`] at
/// `ix`: stamps how long it took and the tokens it used, or drops the entry
/// when nothing came after it and it says nothing of what woke the agent.
/// False when the entry there is not one.
fn close_auto_turn(
    entries: &mut Vec<Arc<Entry>>,
    ix: usize,
    elapsed: Option<u64>,
    used: u64,
) -> bool {
    if !matches!(entries.get(ix).map(|e| &**e), Some(Entry::AutoTurn { .. })) {
        return false;
    }
    let said_why = matches!(&*entries[ix], Entry::AutoTurn { cause: Some(_), .. });
    if ix + 1 == entries.len() && !said_why {
        entries.pop();
    } else if let Entry::AutoTurn {
        elapsed_ms, tokens, ..
    } = Arc::make_mut(&mut entries[ix])
    {
        *elapsed_ms = elapsed;
        *tokens = (used > 0).then_some(used);
    }
    true
}

/// Where the latest turn's plan is: a new plan replaces it. A turn the agent
/// took by itself has its own, and leaves the prompt's alone.
fn turn_plan(entries: &[Arc<Entry>]) -> Option<usize> {
    let start = entries.iter().rposition(|e| e.opens_turn()).unwrap_or(0);
    entries[start..]
        .iter()
        .position(|e| matches!(&**e, Entry::Plan { .. }))
        .map(|i| i + start)
}

/// Takes the notes out of saved prompts. Older servers saved a prompt
/// together with the notes it arrived with, and the chat showed them.
fn strip_saved_hints(entries: &mut [Arc<Entry>]) {
    for e in entries {
        if let Entry::User { text, .. } = &**e
            && text.contains("<arakun-hint>")
            && let Entry::User { text, .. } = Arc::make_mut(e)
        {
            super::chart::strip_hint(text);
        }
    }
}

/// A saved transcript made ready to show by [`Thread::read_restored`].
pub struct Restored(Transcript);

/// What a session interrupted by `arakun restart` is told when it comes back.
const RESTARTED: &str =
    // l10n: a prompt to the agent.
    "Arakun restarted while you were working (a new build). Continue where you left off.";

/// Heads the list of what a restart stopped, in the prompt that resumes a session.
const STOPPED: &str =
    // l10n: a prompt to the agent.
    "These were still running and the restart stopped them, unless you started them \
     detached (with setsid or nohup, say): check what they left, or run them again.";

/// The longest a command stays in that list.
const STOPPED_LINE: usize = 200;

/// The prompt a session cut off by `arakun restart` resumes with.
fn resume_prompt(note: Option<&str>) -> String {
    match note {
        Some(note) => format!("{RESTARTED}\n\n{note}"),
        None => RESTARTED.to_string(),
    }
}

/// Whether the call runs `arakun restart`, the command that cut it off.
fn runs_restart(tool: &ToolCall) -> bool {
    let command = tool.raw_input.as_ref().and_then(|v| v["command"].as_str());
    let words: Vec<&str> = command.unwrap_or(&tool.title).split_whitespace().collect();
    words.windows(2).any(|w| {
        w[0].trim_start_matches(['`', '(']).ends_with("arakun") && w[1].starts_with("restart")
    })
}

/// A tool call in [`Thread::cut_off`]: its title, and the command it ran
/// when the title does not already show it, on one line.
fn cut_off_line(tool: &ToolCall) -> String {
    let command = tool.raw_input.as_ref().and_then(|v| v["command"].as_str());
    let line = match command.map(str::trim) {
        Some(c) if !tool.title.contains(c) => format!("{}: {c}", tool.title),
        _ => tool.title.clone(),
    };
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(STOPPED_LINE) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

#[derive(Default)]
struct Caps {
    load: bool,
    resume: bool,
    image: bool,
    /// PDFs go as embedded resources. Only Claude's adapter is known to turn
    /// them into documents; other agents keep the `@path` mention.
    pdf: bool,
    /// `session/fork`.
    fork: bool,
    /// The AIR `_session/rename` extension.
    rename: bool,
    /// The unstable `quota/status` request and `quota/status_update`.
    quota: bool,
}

pub struct Thread {
    kind: AgentKind,
    backend: Backend,
    /// The sandbox the agent runs in, when its project has one; its `fs/*`
    /// requests follow the same rules.
    sandbox: Option<Arc<super::sandbox::Session>>,
    /// Names this session on the sandbox socket while its sandboxed agent
    /// runs ([`super::caller`]).
    caller: Option<super::caller::Token>,
    /// The session runs on a server: this thread shows it, and what the user
    /// does goes out as [`ThreadEvent::Remote`].
    remote: bool,
    /// The line that signs the agent in on the server this session runs on,
    /// while the server says its agent is not signed in.
    remote_sign_in: Option<String>,
    /// Copies of the images a server's session names, by link as written:
    /// the files are on the server, not here.
    fetched_images: HashMap<String, PathBuf>,
    native: native::State,
    /// What the agent asked for with `request_secret`.
    secrets: secret_card::Secrets,
    automation_asks: Vec<automation_card::Waiting>,
    cwd: PathBuf,
    meta: SessionMeta,
    status: ThreadStatus,
    status_detail: Option<SharedString>,
    entries: Vec<Arc<Entry>>,
    tool_index: HashMap<String, usize>,
    /// What files looked like before the running tool calls that rewrite them.
    replaced: HashMap<(String, PathBuf), Option<String>>,
    last_message_id: Option<String>,
    conn: Option<Rc<Connection>>,
    /// The seat the running agent process is on, counted as live there.
    lease: Option<seats::Lease>,
    /// The Arakun session this thread runs, given to the agent as
    /// [`super::SESSION_VAR`].
    arakun_id: Option<String>,
    /// The bot whose worker this is: what it sends out goes through the
    /// bot's gate (`bots::gate`), as in the bot's own chats.
    #[cfg(feature = "bots")]
    works_for: Option<String>,
    /// [`Self::bot_lets`] when its agent started.
    #[cfg(feature = "bots")]
    started_with: Option<Value>,
    /// Claude goes without the tools in [`LEAN_WITHOUT`].
    lean: bool,
    /// It leads a swarm: Claude is told how in its system prompt.
    captain: bool,
    session_id: Option<String>,
    agent_title: Option<String>,
    caps: Caps,
    auth_hint: Option<String>,
    /// The sign-in method the person chose: the next start calls
    /// `authenticate` with it before `session/new`.
    auth_choice: Option<String>,
    /// The last failure was the agent saying it is not signed in.
    needs_login: bool,
    /// The last failure was an adapter that is not installed yet.
    needs_install: Option<launch::AdapterInstall>,
    /// The user agreed to install the agent's adapter.
    install_approved: bool,
    modes: Option<(String, Vec<Choice>)>,
    models: Option<(String, Vec<Choice>)>,
    config: Vec<ConfigOption>,
    commands: Vec<Choice>,
    /// The agent said which commands it has, even if none: an empty list is then the real one.
    commands_known: bool,
    permissions: VecDeque<PermissionRequest>,
    /// The first prompt, while the session is still opening.
    opening: opening::State,
    queue: Vec<String>,
    queue_paused: bool,
    /// The user stopped its turn with nothing queued, and has not written to
    /// it since: what other sessions send it waits in the queue, paused. The
    /// shell keeps it with the session, so it holds once this agent is let go.
    on_hold: bool,
    /// How many prompts at the front of the queue the user asked to send now: they
    /// go once the interrupted turn stopped, even while the queue is paused.
    urgent: usize,
    usage: Usage,
    turn_started: Option<Instant>,
    /// When each running tool call was first seen, for its timer. Not saved:
    /// a call replayed from a transcript has no clock worth showing.
    tool_started: HashMap<String, Instant>,
    /// When the agent last sent something live: a piece of a message, a tool
    /// call, a plan or a subagent's news. Not saved, and replays don't count.
    last_event: Option<Instant>,
    /// Session tokens when the turn started, to stamp the turn with what it used.
    turn_tokens: u64,
    /// Session usage when the turn started, for the usage log.
    turn_usage: Usage,
    /// What each tool's results used in the turn, when the agent says
    /// (arakun's Workers AI loop), for the usage log.
    turn_tools: BTreeMap<String, ledger::ToolUse>,
    /// Where the latest turn's entries start, a person's or the agent's own:
    /// what it left running in the background is read from there.
    turn_from: usize,
    /// The last cost Claude Code reported in this process; it counts from the
    /// agent's start, or from the saved total when it resumes a session.
    cost_seen: Option<f64>,
    /// Cost the agent's own count leaves out (it started over).
    cost_base: f64,
    /// ACP: the agent's id for its last message, where a rewind to the next
    /// prompt forks the session.
    fork_point: Option<String>,
    turn_user: Option<usize>,
    /// How long the last turn took, including one the agent took by itself.
    last_turn_ms: Option<u64>,
    last_prompt: Option<String>,
    cancelling: bool,
    /// ACP settings the agent has still to be given, in order: those picked
    /// before the session existed, and those a resumed one had.
    want_config: Vec<(Setting, String)>,
    /// Those settings are being applied; the first prompt waits for them.
    applying_config: bool,
    /// Set while `session/load` replays history we already have from a transcript.
    suppress_replay: bool,
    replaying: bool,
    /// "Retrying (2/10)…" while the model API is being retried; gone on output or turn end.
    retry_status: Option<String>,
    /// The last error the agent reported as a session failure, used to explain a failed turn.
    failure: Option<String>,
    /// Where the last failure happened, for crash reports.
    failed_at: Option<FailedAt>,
    /// Whether crash reports have yet to hear of [`Self::failed_at`].
    failure_unreported: bool,
    /// The id of the crash report sent for the current error, for the form
    /// that asks what happened.
    error_event: Option<String>,
    /// The running turn seems to be going in circles.
    stuck: Option<Stuck>,
    /// Patterns the user chose to keep going past this turn.
    stuck_dismissed: Vec<String>,
    /// The running turn carries a bot's first-run rules; once it is
    /// answered, the bot's chats stop getting them.
    #[cfg(feature = "bots")]
    bot_first_run: bool,
    /// The bot's `MEMORY.md` when the running turn started.
    #[cfg(feature = "bots")]
    memory_before: Option<String>,
    /// The bot's files as its agent knows them, to tell it when they change
    /// between two turns.
    #[cfg(feature = "bots")]
    bot_files: Option<crate::bots::session::Files>,
    /// What this bot's turns wrote there.
    #[cfg(feature = "bots")]
    learned: Vec<crate::bots::memory::Learned>,
    /// Sent once the turn "Stop and rethink" cancelled has stopped.
    rethink: Option<String>,
    /// When the turn a usage limit ended continues (unix seconds): just after
    /// the limit resets. The queue waits for it.
    limit_due: Option<u64>,
    /// Turns that continued by themselves after a usage limit since the user
    /// last sent a prompt.
    limit_continues: u8,
    _limit_wait: Option<Task<()>>,
    /// A check arakun offers to set up for a project that has none, until answered.
    check_offer: Option<String>,
    check_offered: bool,
    /// The pull request the session opened, which arakun offers to watch, until answered.
    watch_offer: Option<String>,
    /// The checkout when the running turn started.
    turn_tree: Option<Shared<Task<Option<TurnFiles>>>>,
    /// Working out what the last settled turn's shell commands changed.
    shell_pending: Option<Shared<Task<()>>>,
    /// The first entry whose streamed text grew since the window was last told,
    /// and the wait for the motion clock's tick that tells it (see [`Thread::grew`]).
    grown: Option<usize>,
    grown_flush: Option<Task<()>>,
    title_locked: bool,
    /// Permission requests are answered with an allow option at once: the
    /// session runs on its own (`arakun agent new`).
    auto_allow: bool,
    /// The user let the agent read secret files for the rest of the session
    /// ([`super::secret_reads::SESSION`]).
    secrets_allowed: bool,
    /// Secret files the user let a tool call read once, which its
    /// `fs/read_text_file` may then read without asking again.
    secret_reads_allowed: HashSet<PathBuf>,
    /// See [`Transcript::handoff`]; dropped once a turn that carried it ends well.
    handoff: Option<String>,
    handoff_sent: bool,
    /// Context arakun adds to the next prompt the user sends, out of sight.
    notes: Vec<String>,
    /// Subagents in the order they started (see `subagents.rs`).
    subagents: Vec<Subagent>,
    /// The session running this one as a subagent; set on the read-only
    /// thread that holds a subagent's transcript.
    parent: Option<WeakEntity<Thread>>,
    /// A subagent's latest step, from the transcript Claude Code writes for
    /// it (see `subagent_trail.rs`); set on its read-only thread.
    trail: Option<super::subagent_trail::Activity>,
    /// Where the next read of a resumed subagent's transcript starts; `None`
    /// until its first read.
    trail_from: Option<u64>,
    /// The calls taken from that transcript that are still open.
    trail_calls: Vec<String>,
    /// Reads the transcripts of the running subagents while any runs.
    _trail_watch: Option<Task<()>>,
    /// Counts ACP prompts; a response to an older one than the last is stale.
    prompt_seq: u64,
    /// The last ACP prompt is unanswered.
    prompting: bool,
    /// The prompt's own work is done, but the agent holds its response until
    /// the background subagents it started finish: the session is the user's again.
    held: bool,
    /// The agent took a turn nobody prompted (a background subagent finished).
    auto_turn: bool,
    /// The [`Entry::AutoTurn`] that opened the turn the agent took by itself,
    /// until its duration is stamped on it.
    auto_entry: Option<usize>,
    /// The work Claude's adapter keeps running past the turn, and the turns it
    /// takes by itself (AIR `asyncTasks`).
    tasks: super::tasks::Tasks,
    /// Ends a turn the agent took by itself once it has been quiet for a while.
    _quiet: Option<Task<()>>,
    /// Asks again whether the agent may go, once the time it got for its turn
    /// about the last background task is over.
    _linger: Option<Task<()>>,
    _connect: Option<Task<()>>,
    _pump: Option<Task<()>>,
    _setup: Option<Task<()>>,
    _prompt: Option<Task<()>>,
}

impl EventEmitter<ThreadEvent> for Thread {}

fn starting_line(kind: AgentKind) -> SharedString {
    format!("Starting {}…", kind.label()).into()
}

fn summarize(text: &str) -> String {
    attach::title(text, 80)
}

/// Claude Code's tools a lean session goes without. Their descriptions were 9,500 of
/// the 24,000 tokens a session loads before its first message (Claude Code 2.1.354).
const LEAN_WITHOUT: [&str; 7] = [
    "Agent",
    "AskUserQuestion",
    "ListAgents",
    "ReportFindings",
    "ScheduleWakeup",
    "ShareOnboardingGuide",
    "Workflow",
];

/// The options Claude's adapter passes on to Claude Code.
fn claude_options(cwd: &Path) -> Value {
    json!({"settings": claude_settings(cwd)})
}

/// [`claude_options`] for a session of the bot `works_for`: its own chat when
/// `cwd` is its folder, else a worker.
#[cfg(feature = "bots")]
fn held_options(cwd: &Path, works_for: Option<&str>) -> Value {
    let mut options = claude_options(cwd);
    let root = crate::bots::store::root();
    let own = crate::bots::session::bot_at(&root, cwd);
    if let Some(bot) = &own {
        bot_options(&mut options, bot);
    }
    let bot = own
        .clone()
        .or_else(|| crate::bots::store::find(&root, works_for?));
    // `gate` made the hook, or the agent did not start.
    if let (Some(bot), Some(hook)) = (bot, crate::bots::gate::tool_hook()) {
        let known = crate::bots::store::services(&root).load();
        crate::bots::service::hold(&mut options, &bot, &known, own.is_some(), &hook);
    }
    options
}

/// Puts `bot`'s gate in the environment of the agent `spec` starts. An agent
/// it can't hold must not start for a bot. Blocking.
#[cfg(feature = "bots")]
fn gate(
    spec: &mut launch::LaunchSpec,
    kind: AgentKind,
    bot: &str,
    cwd: &Path,
    sandboxed: bool,
    session: Option<String>,
    server: Option<&mut super::secret::McpCommand>,
) -> Result<()> {
    // Its commands run inside Arakun, with no environment of their own.
    if kind == AgentKind::WorkersAi {
        anyhow::bail!("{}", t!("bots-gate-workers-ai"));
    }
    // The gate and the bot's queue are outside the sandbox.
    if sandboxed {
        anyhow::bail!("{}", t!("bots-gate-sandbox"));
    }
    let root = crate::bots::store::root();
    let mut dirs = vec![cwd.to_path_buf()];
    if let Some(bot) = crate::bots::session::bot_at(&root, cwd) {
        dirs.extend(bot.projects().cloned());
    }
    let path = spec.env.iter().rev().find(|(k, _)| k == "PATH");
    let path = path.map_or_else(launch::child_path_env, |(_, v)| v.clone());
    let who = bot.to_string();
    std::thread::spawn(move || crate::bots::service::refresh(&root, &who));
    let failed = |why: String| anyhow!("{}", t!("bots-gate-failed", why = why));
    let env = crate::bots::gate::env(bot, &dirs, path).map_err(failed)?;
    spec.unset.retain(|k| !env.iter().any(|(e, _)| e == k));
    // What `run_with_secrets` runs is held too, and not every agent hands
    // its own variables to the server that runs it.
    let mut held = env.clone();
    held.extend(session.map(|s| (super::SESSION_VAR.into(), s.into())));
    spec.env.extend(env);
    crate::bots::own_tools::keep_out(kind, spec, server, &held, cwd).map_err(failed)
}

/// A bot's chat starts on a clean profile: without the person's own
/// `~/.claude` (their CLAUDE.md, settings, skills and plugins), so it works
/// the same on every computer and depends on nothing Arakun doesn't hold
/// (memory #88). Its projects are folders it may also work in, as far as the
/// person lets it change code.
#[cfg(feature = "bots")]
fn bot_options(options: &mut Value, bot: &crate::bots::Bot) {
    options["settingSources"] = json!(["project", "local"]);
    let projects: Vec<String> = bot.projects().map(|p| p.display().to_string()).collect();
    if !projects.is_empty() {
        options["additionalDirectories"] = json!(projects);
    }
    if let Some((list, rules)) = crate::bots::session::claude_edit_rules(bot) {
        // Beside the rules for secret files, which are `ask` ones.
        let there = &mut options["settings"]["permissions"][list];
        let mut all = there.as_array().cloned().unwrap_or_default();
        all.extend(rules.into_iter().map(Value::from));
        *there = all.into();
    }
}

fn claude_settings(cwd: &Path) -> Value {
    let own = claude_settings_files(cwd)
        .iter()
        .any(|f| sets_idle_compaction(f));
    claude_settings_with((!own).then(crate::settings::claude_idle_compaction))
}

fn claude_settings_with(idle_compaction: Option<bool>) -> Value {
    // Claude's Read tool reads from disk, never through
    // `fs/read_text_file`: only its own rules make it ask first.
    let mut settings = super::secret_reads::claude_settings();
    // The adapter compacts an idle session unless told not to; that changes
    // the session while nobody is looking, so it waits for a yes. What is
    // sent here outranks Claude Code's own settings files, so nothing is
    // sent when one of them decides it.
    if let Some(on) = idle_compaction {
        settings["idleCompaction"] = on.into();
    }
    settings
}

/// Claude Code's settings files for `cwd`: the user's, the project's and
/// the project's local one.
fn claude_settings_files(cwd: &Path) -> [PathBuf; 3] {
    let project = cwd.join(".claude");
    [
        super::sandbox::claude_dir(&crate::platform::home()).join("settings.json"),
        project.join("settings.json"),
        project.join("settings.local.json"),
    ]
}

/// Whether the settings file at `path` sets `idleCompaction`.
fn sets_idle_compaction(path: &Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|v| v.get("idleCompaction").is_some_and(Value::is_boolean))
}

/// What Claude's adapter appends to its system prompt: the window's commands
/// when there is a window, always how to draw a picture in the chat, and how
/// to lead a swarm for a captain.
fn claude_system_hint(cwd: &Path, focus: super::Focus, captain: bool) -> String {
    let mut s = match launch::agent_hint(AgentKind::Claude, Some(cwd)) {
        Some(hint) => format!("{hint}\n\n{}", super::chart::DRAW_NOTE),
        None => super::chart::DRAW_NOTE.to_string(),
    };
    if let Some(note) = focus.note() {
        s.push_str("\n\n");
        s.push_str(note);
    }
    if captain {
        s.push_str("\n\n");
        s.push_str(&captain_note(AgentKind::Claude, cwd));
    }
    s
}

/// How a captain of `kind` in `cwd` is told to lead ([`super::swarm::captain_note`]).
/// A folder whose sandbox can't be read counts as sandboxed: no agent starts
/// there outside one.
fn captain_note(kind: AgentKind, cwd: &Path) -> String {
    let sandboxed = super::sandbox::wanted(cwd).unwrap_or(true);
    super::swarm::captain_note(&kind, super::swarm::limits().at_once, sandboxed)
}

/// What goes, hidden, after the first prompt: how to draw, and what the session
/// is for. Claude has both in its system prompt, so its prompts go out as typed.
fn first_prompt_hint(kind: AgentKind, focus: super::Focus) -> String {
    if kind == AgentKind::Claude {
        return String::new();
    }
    let draw = super::chart::hint(super::chart::DRAW_NOTE);
    match focus.note() {
        Some(note) => format!("{draw}{}", super::chart::hint(note)),
        None => draw,
    }
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

fn content_text(block: &Value) -> String {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => str_of(block, "text").unwrap_or_default(),
        Some("image") => "[image]".into(),
        Some("audio") => "[audio]".into(),
        Some("resource_link") => {
            let uri = str_of(block, "uri").unwrap_or_default();
            let name = str_of(block, "name").unwrap_or_else(|| uri.clone());
            format!("[{name}]({uri})")
        }
        Some("resource") => block
            .get("resource")
            .and_then(|r| str_of(r, "text").or_else(|| str_of(r, "uri")))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn parse_choices(list: Option<&Value>, id_key: &str) -> Vec<Choice> {
    list.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(Choice {
                        id: str_of(m, id_key).or_else(|| str_of(m, "value"))?,
                        name: str_of(m, "name").unwrap_or_default(),
                        description: str_of(m, "description"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The ACP config option a composer setting is, if the agent offers it.
pub fn acp_option(config: &[ConfigOption], s: Setting) -> Option<&ConfigOption> {
    let category = s.acp_category()?;
    config.iter().find(|o| {
        o.category.as_deref() == Some(category)
            || o.id == category
            // Codex files fast mode under `model_config`, with this id.
            || (s == Setting::Fast && o.id == "fast-mode")
    })
}

/// What a resumed ACP session is set to again, in this order: the model
/// decides which of the others are on offer.
const RESUMED_SETTINGS: [Setting; 4] = [
    Setting::Model,
    Setting::Effort,
    Setting::Fast,
    Setting::Mode,
];

/// An ACP config option in the shape the composer menus use.
pub fn acp_setting_options(o: &ConfigOption, s: Setting) -> (String, Vec<SettingOption>) {
    let options = o
        .options
        .iter()
        .map(|c| SettingOption {
            id: c.id.clone(),
            name: match s {
                Setting::Effort if c.id != "default" => effort_name(&c.id),
                _ => c.name.clone(),
            },
            detail: None,
            description: c.description.clone(),
            disabled: None,
        })
        .collect();
    (o.current.clone(), options)
}

/// The label a chip shows for an ACP setting. Claude's "Default (recommended)"
/// model reads as the model it stands for.
pub fn acp_label(s: Setting, current: &str, options: &[SettingOption]) -> String {
    let Some(o) = options.iter().find(|o| o.id == current) else {
        return current.to_string();
    };
    match s {
        Setting::Model if o.id == "default" => {
            o.description.clone().unwrap_or_else(|| o.name.clone())
        }
        _ => o.name.clone(),
    }
}

/// Puts each option of `update` in place of the one with its id in `config`,
/// adding the new ones and keeping the rest.
fn merge_config(config: &mut Vec<ConfigOption>, update: Vec<ConfigOption>) {
    for o in update {
        match config.iter_mut().find(|c| c.id == o.id) {
            Some(c) => *c = o,
            None => config.push(o),
        }
    }
}

pub fn parse_config(list: &Value) -> Vec<ConfigOption> {
    list.as_array()
        .map(|a| {
            a.iter()
                .filter(|o| {
                    o.get("type")
                        .and_then(Value::as_str)
                        .is_none_or(|t| t == "select")
                })
                .filter_map(|o| {
                    // Options may come grouped: [{group, name, options: [...]}].
                    let mut options = Vec::new();
                    for item in o
                        .get("options")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(inner) = item.get("options") {
                            options.extend(parse_choices(Some(inner), "value"));
                        } else {
                            options.extend(parse_choices(Some(&json!([item])), "value"));
                        }
                    }
                    Some(ConfigOption {
                        id: str_of(o, "id")?,
                        name: str_of(o, "name").unwrap_or_default(),
                        category: str_of(o, "category"),
                        current: o
                            .get("currentValue")
                            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                            .unwrap_or_default(),
                        options,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_tool_status(s: &str) -> ToolStatus {
    match s {
        "in_progress" => ToolStatus::InProgress,
        "completed" => ToolStatus::Completed,
        "failed" => ToolStatus::Failed,
        _ => ToolStatus::Pending,
    }
}

/// The content as it is, every image "[image]".
#[cfg(test)]
fn parse_tool_content(list: &Value) -> Vec<ToolContent> {
    parse_tool_content_keeping(list, |_| None).0
}

/// A tool call's content, and the images in it that `keep` saved. An image
/// it kept leaves no text; one it could not keep stays "[image]".
fn parse_tool_content_keeping(
    list: &Value,
    mut keep: impl FnMut(&Value) -> Option<PathBuf>,
) -> (Vec<ToolContent>, Vec<PathBuf>) {
    let mut images = Vec::new();
    let content = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c.get("type").and_then(Value::as_str)? {
            "content" => {
                let block = c.get("content")?;
                if block["type"] == "image"
                    && let Some(path) = keep(block)
                {
                    if !images.contains(&path) {
                        images.push(path);
                    }
                    return None;
                }
                let text = content_text(block);
                Some(ToolContent::Text { text })
            }
            "diff" => Some(ToolContent::Diff {
                path: PathBuf::from(str_of(c, "path")?),
                old_text: str_of(c, "oldText"),
                new_text: str_of(c, "newText").unwrap_or_default(),
            }),
            "terminal" => Some(ToolContent::Terminal {
                id: str_of(c, "terminalId").unwrap_or_default(),
            }),
            _ => None,
        })
        .collect();
    (content, images)
}

/// The option that allows a tool call, "allow once" first.
fn allow_option(options: &[PermissionOption]) -> Option<&PermissionOption> {
    options
        .iter()
        .find(|o| o.kind == "allow_once")
        .or_else(|| options.iter().find(|o| o.is_allow()))
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Another agent's history, ready to sit above `kind`'s: nothing in it can be
/// rewound (those ids belong to the other agent), what was cut off stays
/// failed, and a line says who goes on.
fn continued_entries(mut entries: Vec<Arc<Entry>>, kind: AgentKind) -> Vec<Arc<Entry>> {
    for e in &mut entries {
        let changes = match &**e {
            Entry::User { message_id, .. } => message_id.is_some(),
            Entry::Tool(tool) => {
                matches!(tool.status, ToolStatus::Pending | ToolStatus::InProgress)
            }
            _ => false,
        };
        if !changes {
            continue;
        }
        match Arc::make_mut(e) {
            Entry::User { message_id, .. } => *message_id = None,
            Entry::Tool(tool) => tool.status = ToolStatus::Failed,
            _ => {}
        }
    }
    entries.push(Arc::new(Entry::Notice {
        text: t!("agent-thread-continued-with", agent = kind.label()).to_string(),
        error: false,
        mark: None,
        places: Vec::new(),
    }));
    entries
}

impl Thread {
    /// Starts `kind` in `cwd`. With `resume`, the agent's session is loaded
    /// (`session/load`/`session/resume`) when it supports that, else a new one is made.
    pub fn start(
        kind: AgentKind,
        cwd: PathBuf,
        resume: Option<SessionMeta>,
        cx: &mut App,
    ) -> Entity<Thread> {
        cx.new(|cx| {
            let mut this = Thread::new(kind, cwd, resume);
            this.connect(cx);
            this
        })
    }

    /// Starts a new session of `kind` in `cwd`, told what it is for.
    pub fn start_new(
        kind: AgentKind,
        cwd: PathBuf,
        focus: super::Focus,
        cx: &mut App,
    ) -> Entity<Thread> {
        Self::start(
            kind,
            cwd.clone(),
            Some(SessionMeta::new(kind, cwd, focus)),
            cx,
        )
    }

    /// Reopens a saved transcript: its history shows at once, and the agent's
    /// session is resumed underneath without replaying it again.
    pub fn restore(path: &Path, cx: &mut App) -> Result<Entity<Thread>> {
        Ok(Self::restored(Self::read_restored(path)?, cx))
    }

    /// The slow half of [`Thread::restore`]: reads and parses the transcript,
    /// and rebuilds older diffs with git. It needs no `App`, so it can run off
    /// the main thread; [`Thread::restored`] then shows it.
    pub fn read_restored(path: &Path) -> Result<Restored> {
        let mut t = Self::read_transcript(path)?;
        let entries = &mut t.entries;
        fill_replaced_history(entries, &t.meta.cwd);
        if t.interrupted {
            // Tools cut off with the turn never finish now.
            for e in entries.iter_mut() {
                if let Entry::Tool(tool) = Arc::make_mut(e)
                    && matches!(tool.status, ToolStatus::Pending | ToolStatus::InProgress)
                {
                    tool.status = ToolStatus::Failed;
                }
            }
            if !t.resume {
                entries.push(Arc::new(Entry::Notice {
                    text: t!("agent-thread-closed-mid-turn").to_string(),
                    error: false,
                    mark: None,
                    places: Vec::new(),
                }));
            }
        }
        Ok(Restored(t))
    }

    /// Shows a transcript [`Thread::read_restored`] read, and resumes its agent.
    pub fn restored(Restored(t): Restored, cx: &mut App) -> Entity<Thread> {
        cx.new(|cx| {
            let mut this = Thread::new(t.meta.agent, t.meta.cwd.clone(), Some(t.meta));
            this.set_entries(t.entries);
            this.load_subagents(t.subagents, true, cx);
            this.restore_usage(t.usage);
            this.fork_point = t.fork_point;
            this.queue = t.queue;
            this.handoff = t.handoff;
            this.notes = t.notes;
            if t.interrupted && t.resume {
                this.queue
                    .insert(0, resume_prompt(t.restart_note.as_deref()));
            } else {
                // After an unplanned close, waiting prompts wait for the user.
                this.queue_paused = !this.queue.is_empty();
            }
            this.connect(cx);
            this
        })
    }

    /// `kind` taking over a conversation another agent had in `cwd`: `earlier`
    /// shows as its history, and `handoff` goes out with the next prompt.
    pub fn continued(
        kind: AgentKind,
        cwd: PathBuf,
        title: String,
        earlier: Vec<Arc<Entry>>,
        handoff: String,
        focus: super::Focus,
        cx: &mut App,
    ) -> Entity<Thread> {
        cx.new(|cx| {
            let mut this = Thread::new(
                kind,
                cwd.clone(),
                Some(SessionMeta::new(kind, cwd.clone(), focus)),
            );
            if !title.is_empty() {
                this.meta.title = title;
                this.title_locked = true;
            }
            let mut entries = continued_entries(earlier, kind);
            fill_replaced_history(&mut entries, &cwd);
            this.set_entries(entries);
            this.load_subagents(Vec::new(), true, cx);
            this.handoff = Some(handoff);
            this.connect(cx);
            this
        })
    }

    /// A transcript shown with no agent behind it: a session another process
    /// runs (`arakun agent run`). [`Thread::show_transcript`] follows it.
    pub fn viewer(t: Transcript, status: ThreadStatus, cx: &mut App) -> Entity<Thread> {
        cx.new(|cx| {
            let mut this = Thread::new(t.meta.agent, t.meta.cwd.clone(), Some(t.meta.clone()));
            this.show_transcript(t, status, cx);
            this
        })
    }

    /// Takes the transcript as it is now; only what changed near its end is redrawn.
    pub fn show_transcript(&mut self, t: Transcript, status: ThreadStatus, cx: &mut Context<Self>) {
        const WINDOW: usize = 64;
        let old = self.entries.len();
        let start = old.saturating_sub(WINDOW).min(t.entries.len());
        let from = (start..old.min(t.entries.len()))
            .find(|&i| self.entries[i] != t.entries[i])
            .unwrap_or(old.min(t.entries.len()));
        if !t.meta.title.is_empty() && t.meta.title != self.meta.title {
            self.meta.title = t.meta.title.clone();
            self.title_locked = true;
            cx.emit(ThreadEvent::TitleChanged);
        }
        self.session_id = t.meta.session_id.clone();
        self.meta = t.meta;
        self.usage = t.usage;
        self.queue = t.queue;
        self.urgent = self.urgent.min(self.queue.len());
        let shrank = t.entries.len() < old;
        if shrank || from < t.entries.len() {
            self.set_entries(t.entries);
            if shrank {
                cx.emit(ThreadEvent::Reset);
            } else {
                cx.emit(ThreadEvent::EntriesChanged { from });
            }
        }
        self.load_subagents(t.subagents, false, cx);
        self.status_detail = None;
        self.set_status(status, cx);
        self.meta_changed(cx);
    }

    fn new(kind: AgentKind, cwd: PathBuf, resume: Option<SessionMeta>) -> Self {
        let meta =
            resume.unwrap_or_else(|| SessionMeta::new(kind, cwd.clone(), super::Focus::Code));
        let backend = if kind == AgentKind::Droid && launch::droid_native() {
            Backend::Native
        } else {
            Backend::Acp
        };
        #[cfg(feature = "bots")]
        let learned = {
            let root = crate::bots::store::root();
            let bot = crate::bots::session::bot_of(&root, &cwd);
            bot.map(|b| crate::bots::memory::list(&root, &b))
                .unwrap_or_default()
        };
        Thread {
            kind,
            backend,
            remote: false,
            remote_sign_in: None,
            fetched_images: HashMap::new(),
            native: native::State::default(),
            secrets: secret_card::Secrets::default(),
            automation_asks: Vec::new(),
            session_id: meta.session_id.clone(),
            title_locked: !meta.title.is_empty(),
            meta,
            cwd,
            status: ThreadStatus::Connecting,
            status_detail: None,
            entries: Vec::new(),
            tool_index: HashMap::new(),
            replaced: HashMap::new(),
            last_message_id: None,
            conn: None,
            lease: None,
            arakun_id: None,
            #[cfg(feature = "bots")]
            works_for: None,
            #[cfg(feature = "bots")]
            started_with: None,
            lean: false,
            captain: false,
            agent_title: None,
            caps: Caps::default(),
            auth_hint: None,
            auth_choice: None,
            needs_login: false,
            needs_install: None,
            sandbox: None,
            caller: None,
            install_approved: false,
            modes: None,
            models: None,
            config: Vec::new(),
            commands: Vec::new(),
            commands_known: false,
            permissions: VecDeque::new(),
            opening: opening::State::default(),
            queue: Vec::new(),
            queue_paused: false,
            on_hold: false,
            urgent: 0,
            usage: Usage {
                cost_estimate: kind == AgentKind::Claude
                    && std::env::var_os("ANTHROPIC_API_KEY").is_none(),
                ..Usage::default()
            },
            turn_started: None,
            tool_started: HashMap::new(),
            last_event: None,
            turn_tokens: 0,
            turn_usage: Usage::default(),
            turn_tools: BTreeMap::new(),
            turn_from: 0,
            cost_seen: None,
            cost_base: 0.,
            fork_point: None,
            turn_user: None,
            last_turn_ms: None,
            last_prompt: None,
            cancelling: false,
            want_config: Vec::new(),
            applying_config: false,
            suppress_replay: false,
            replaying: false,
            retry_status: None,
            stuck: None,
            stuck_dismissed: Vec::new(),
            #[cfg(feature = "bots")]
            bot_first_run: false,
            #[cfg(feature = "bots")]
            memory_before: None,
            #[cfg(feature = "bots")]
            bot_files: None,
            #[cfg(feature = "bots")]
            learned,
            rethink: None,
            limit_due: None,
            limit_continues: 0,
            _limit_wait: None,
            check_offer: None,
            check_offered: false,
            watch_offer: None,
            turn_tree: None,
            shell_pending: None,
            grown: None,
            grown_flush: None,
            failure: None,
            failed_at: None,
            failure_unreported: false,
            error_event: None,
            auto_allow: false,
            secrets_allowed: false,
            secret_reads_allowed: HashSet::new(),
            handoff: None,
            handoff_sent: false,
            notes: Vec::new(),
            subagents: Vec::new(),
            parent: None,
            trail: None,
            trail_from: None,
            trail_calls: Vec::new(),
            _trail_watch: None,
            prompt_seq: 0,
            prompting: false,
            held: false,
            auto_turn: false,
            auto_entry: None,
            tasks: super::tasks::Tasks::default(),
            _quiet: None,
            _linger: None,
            _connect: None,
            _pump: None,
            _setup: None,
            _prompt: None,
        }
    }

    // ---- accessors -------------------------------------------------------

    pub fn kind(&self) -> AgentKind {
        self.kind
    }

    pub fn last_turn_ms(&self) -> Option<u64> {
        self.last_turn_ms
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The folder the chat shows paths against. A server's session works in
    /// a folder on the server, which its transcript names; `cwd` stays empty
    /// there, as nothing on this computer may run in that path.
    pub fn shown_cwd(&self) -> &Path {
        if self.remote && !self.meta.cwd.as_os_str().is_empty() {
            &self.meta.cwd
        } else {
            &self.cwd
        }
    }

    pub fn status(&self) -> ThreadStatus {
        self.status.clone()
    }

    /// A short line about what is happening while connecting ("Installing…").
    pub fn status_detail(&self) -> Option<SharedString> {
        self.status_detail.clone()
    }

    pub fn retry_status(&self) -> Option<&str> {
        self.retry_status.as_deref()
    }

    pub(super) fn set_retry(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        if self.retry_status != status {
            self.retry_status = status;
            cx.notify();
        }
    }

    pub fn title(&self) -> SharedString {
        if self.meta.title.is_empty() {
            t!("agent-thread-new-session")
        } else {
            self.meta.title.clone().into()
        }
    }

    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.entries
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// A setting's choices before the agent has reported its own: `cached`,
    /// with a pick waiting for the agent as the current value. None once the
    /// agent has connected, and for a server's session, which has only the
    /// server's list.
    pub fn setting_before_connect(
        &self,
        s: Setting,
        cached: Option<(String, Vec<SettingOption>)>,
    ) -> Option<(String, Vec<SettingOption>)> {
        let native = self.backend == Backend::Native;
        let waiting = self.session_id.is_none() || (native && self.native.settings.is_none());
        if self.remote || !waiting {
            return None;
        }
        let (_, options) = cached.filter(|(_, o)| !o.is_empty())?;
        let wants = if native {
            &self.native.want
        } else {
            &self.want_config
        };
        let current = wants
            .iter()
            .find(|(w, _)| *w == s)
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        Some((current, options))
    }

    /// The agent's own name and version from `initialize`, e.g. "Factory Droid 0.240.1".
    pub fn agent_title(&self) -> Option<&str> {
        self.agent_title.as_deref()
    }

    pub fn supports_load(&self) -> bool {
        self.caps.load
    }

    /// Whether the agent can stop while its tab is open and lose nothing: it
    /// can reopen the session with its memory, has no prompt queued and set
    /// itself no wake-up.
    pub fn can_rest(&self) -> bool {
        (self.caps.load || self.caps.resume)
            && !self.keeps_agent()
            && self.queue.is_empty()
            && !self.tasks.alarm()
    }

    pub fn pending_permission(&self) -> Option<&PermissionRequest> {
        self.permissions.front()
    }

    pub fn queued(&self) -> &[String] {
        &self.queue
    }

    pub fn queue_paused(&self) -> bool {
        self.queue_paused
    }

    /// The user stopped it and has not written to it since: what other
    /// sessions send waits for them.
    pub fn on_hold(&self) -> bool {
        self.on_hold
    }

    /// Takes the hold the session was saved with.
    pub fn set_on_hold(&mut self, on: bool) {
        self.on_hold = on;
    }

    /// How many queued prompts go first once the interrupted turn stopped.
    pub fn sending_now(&self) -> usize {
        self.urgent
    }

    pub fn is_cancelling(&self) -> bool {
        self.cancelling
    }

    /// A prompt of ours runs and the agent works on it, not held for subagents.
    fn prompt_running(&self) -> bool {
        self.prompting && !self.held
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            ThreadStatus::Working | ThreadStatus::NeedsInput
        )
    }

    /// Drops the clock of a call that ended, which keeps how long it ran.
    pub(super) fn stop_clock(&mut self, id: &str) {
        let ran = self.tool_started.remove(id).map(|at| at.elapsed());
        let ix = self.tool_index.get(id).copied();
        if let (Some(ran), Some(ix)) = (ran, ix)
            && let Some(Entry::Tool(t)) = self.entries.get_mut(ix).map(Arc::make_mut)
        {
            t.elapsed_ms = Some(ran.as_millis() as u64);
        }
    }

    /// Starts a call's clock when it first runs and stops it when it ends.
    fn clock_tool(&mut self, id: &str, status: ToolStatus) {
        match status {
            ToolStatus::Completed | ToolStatus::Failed => {
                self.stop_clock(id);
            }
            _ if !self.replaying => {
                self.tool_started
                    .entry(id.to_string())
                    .or_insert_with(Instant::now);
            }
            _ => {}
        }
    }

    /// How long a running tool call has been going.
    pub fn tool_elapsed(&self, id: &str) -> Option<Duration> {
        self.tool_started.get(id).map(Instant::elapsed)
    }

    /// When the agent last sent something live; see `last_event`.
    pub fn last_event(&self) -> Option<Instant> {
        self.last_event
    }

    /// The tool call that has run longest, by its ACP kind (never its title,
    /// which can hold the command), and when it started.
    pub fn longest_tool(&self) -> Option<(&str, Instant)> {
        self.tool_started
            .iter()
            .min_by_key(|(_, at)| **at)
            .map(|(id, &at)| {
                let kind = self
                    .tool_index
                    .get(id)
                    .and_then(|&ix| match self.entries.get(ix).map(|e| &**e) {
                        Some(Entry::Tool(t)) => Some(t.kind.as_str()),
                        _ => None,
                    })
                    .unwrap_or("other");
                (kind, at)
            })
    }

    /// CPU seconds the agent's processes have used so far, where that can be
    /// read; see [`Connection::cpu_seconds`].
    pub fn agent_cpu_seconds(&self) -> Option<f64> {
        self.conn.as_ref()?.cpu_seconds()
    }

    /// The tool calls a restart would cut off now, one line each: those still
    /// running and those whose background task runs on. A subagent's own
    /// calls go with the subagent's, and the `arakun restart` that asked for
    /// it is left out: told to run it again, the agent would restart again.
    pub fn cut_off(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|e| match e.as_ref() {
                Entry::Tool(tool) if tool.parent.is_none() => Some(tool),
                _ => None,
            })
            .filter(|tool| {
                matches!(tool.status, ToolStatus::Pending | ToolStatus::InProgress)
                    || self.tasks.is_background_call(&tool.id)
            })
            .filter(|tool| !runs_restart(tool))
            .map(cut_off_line)
            .collect()
    }

    /// What the prompt that resumes a session after a restart says beyond
    /// [`RESTARTED`]: `why` the restart cut it off, then what it stopped.
    pub fn restart_note(cut_off: &[String], why: Option<&str>) -> Option<String> {
        let mut parts: Vec<String> = why.map(str::to_string).into_iter().collect();
        if !cut_off.is_empty() {
            let list: Vec<String> = cut_off.iter().map(|l| format!("- {l}")).collect();
            parts.push(format!("{STOPPED}\n{}", list.join("\n")));
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// Whether process `pid` runs under this session's agent, such as an
    /// `arakun` command the agent ran.
    pub fn runs_process(&self, pid: u32) -> bool {
        self.conn.as_ref().is_some_and(|c| c.holds(pid))
    }

    /// How long the running turn has been going.
    pub fn turn_elapsed(&self) -> Option<Duration> {
        self.turn_started.map(|t| t.elapsed())
    }

    /// Index of the entry that opened the running turn: the user's prompt, or
    /// the [`Entry::AutoTurn`] of a turn the agent took by itself.
    pub fn turn_entry(&self) -> Option<usize> {
        self.is_busy().then_some(self.current_turn()).flatten()
    }

    fn current_turn(&self) -> Option<usize> {
        self.auto_entry.or(self.turn_user)
    }

    /// Current mode and the available ones (Claude: Manual/Accept edits/Plan/...;
    /// Droid: Auto (Off/Low/Medium/High), Spec).
    pub fn modes(&self) -> Option<(String, Vec<Choice>)> {
        if self.backend == Backend::Native {
            return self.setting_choices(Setting::Mode);
        }
        if let Some(o) = self.config_by_category("mode") {
            return Some((o.current.clone(), o.options.clone()));
        }
        self.modes.clone()
    }

    pub fn models(&self) -> Option<(String, Vec<Choice>)> {
        if self.backend == Backend::Native {
            return self.setting_choices(Setting::Model);
        }
        if let Some(o) = self.config_by_category("model") {
            return Some((o.current.clone(), o.options.clone()));
        }
        self.models.clone()
    }

    pub fn config_options(&self) -> &[ConfigOption] {
        &self.config
    }

    /// Slash commands the agent advertised.
    pub fn commands(&self) -> &[Choice] {
        &self.commands
    }

    /// Whether the agent has said which slash commands it has yet.
    pub fn commands_known(&self) -> bool {
        self.commands_known
    }

    /// The slash commands of a server's session, as the server sent them:
    /// a viewer has no agent of its own to advertise them.
    pub fn set_remote_commands(&mut self, commands: Vec<Choice>, cx: &mut Context<Self>) {
        self.commands = commands;
        self.commands_known = true;
        // Phones that show a server's session through this app hear of them.
        cx.emit(ThreadEvent::CommandsChanged);
        self.meta_changed(cx);
    }

    pub fn usage(&self) -> &Usage {
        &self.usage
    }

    /// Files this session's finished edits and shell commands touched,
    /// absolute, in first-touched order.
    pub fn edited_files(&self) -> Vec<PathBuf> {
        edited_files(&self.entries, &self.cwd)
    }

    /// A line in the transcript from arakun itself; returns its index for `update_notice`.
    pub fn post_notice(
        &mut self,
        text: impl Into<String>,
        error: bool,
        cx: &mut Context<Self>,
    ) -> usize {
        self.post_marked_notice(text, error, None, cx)
    }

    pub fn post_marked_notice(
        &mut self,
        text: impl Into<String>,
        error: bool,
        mark: Option<NoticeMark>,
        cx: &mut Context<Self>,
    ) -> usize {
        self.push_entry(
            Entry::Notice {
                text: text.into(),
                error,
                mark,
                places: Vec::new(),
            },
            cx,
        )
    }

    /// Rewrites the notice at `ix`; posts a new one if the history changed under it.
    pub fn update_notice(
        &mut self,
        ix: usize,
        text: impl Into<String>,
        error: bool,
        mark: Option<NoticeMark>,
        places: Vec<NoticePlace>,
        cx: &mut Context<Self>,
    ) {
        let notice = Entry::Notice {
            text: text.into(),
            error,
            mark,
            places,
        };
        match self.entries.get_mut(ix) {
            Some(entry)
                if matches!(
                    &**entry,
                    Entry::Notice {
                        mark: Some(NoticeMark::Busy),
                        ..
                    }
                ) =>
            {
                *entry = Arc::new(notice);
                self.entries_changed(ix, cx);
            }
            _ => {
                self.push_entry(notice, cx);
            }
        }
    }

    /// Whether the latest turn changed files with its edit tools.
    pub fn turn_edited(&self) -> bool {
        let start = self.turn_prompt().map_or(0, |i| i + 1);
        self.entries[start..].iter().any(|e| {
            matches!(&**e, Entry::Tool(t) if t.status == ToolStatus::Completed
                && (matches!(t.kind.as_str(), "edit" | "delete" | "move")
                    || t.content.iter().any(|c| matches!(c, ToolContent::Diff { .. }))))
        })
    }

    /// When the latest turn was sent, if it ran a shell command, which may
    /// have changed files its edit tools never saw.
    pub fn turn_shell_since(&self) -> Option<u64> {
        let start = self.turn_prompt()?;
        let Entry::User { at, .. } = &*self.entries[start] else {
            return None;
        };
        self.entries[start + 1..]
            .iter()
            .any(|e| matches!(&**e, Entry::Tool(t) if t.kind == "execute"))
            .then_some(*at)
    }

    /// The prompt that started the latest turn. The prompt Arakun sends after a
    /// usage limit continues that turn, so its work counts with it.
    fn turn_prompt(&self) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|e| matches!(&**e, Entry::User { text, .. } if text != limit_wait::PROMPT))
    }

    /// Lines added and removed across every edit this session made.
    pub fn diff_stats(&self) -> (u32, u32) {
        self.entries.iter().fold((0, 0), |(a, r), e| match &**e {
            Entry::Tool(t) if t.status == ToolStatus::Completed => (a + t.added, r + t.removed),
            Entry::User { shell_changes, .. } => shell_changes
                .iter()
                .fold((a, r), |(a, r), c| (a + c.added, r + c.removed)),
            _ => (a, r),
        })
    }

    pub fn meta(&self) -> SessionMeta {
        let mut meta = self.meta.clone();
        meta.session_id = self.session_id.clone();
        meta.settings = self.kept_settings();
        meta
    }

    /// The settings to keep with the session. One that waits for the agent
    /// counts as set, and what was saved stands until the agent says its own.
    /// None for Droid, which keeps them itself, or for a server's session.
    pub(super) fn kept_settings(&self) -> BTreeMap<String, String> {
        if self.remote || self.backend == Backend::Native {
            return BTreeMap::new();
        }
        let mut kept = self.meta.settings.clone();
        for s in RESUMED_SETTINGS {
            let waiting = self.want_config.iter().find(|(w, _)| *w == s);
            let now = waiting
                .map(|(_, v)| v.clone())
                .or_else(|| self.acp_setting(s).map(|(v, _)| v));
            if let Some(v) = now.filter(|v| !v.is_empty()) {
                kept.insert(s.key().into(), v);
            }
        }
        kept
    }

    /// A native setting in the shape ACP modes and models use, minus disabled choices.
    fn setting_choices(&self, s: Setting) -> Option<(String, Vec<Choice>)> {
        let (current, options) = self.setting(s)?;
        let choices = options
            .into_iter()
            .filter(|o| o.disabled.is_none())
            .map(|o| Choice {
                id: o.id,
                name: o.name,
                description: o.detail,
            })
            .collect();
        Some((current, choices))
    }

    /// The ACP setting's value and choices, from the agent's config options (or
    /// its older modes and models lists).
    fn acp_setting(&self, s: Setting) -> Option<(String, Vec<SettingOption>)> {
        if let Some(o) = acp_option(&self.config, s) {
            return Some(acp_setting_options(o, s));
        }
        let (current, choices) = match s {
            Setting::Mode => self.modes.as_ref()?,
            Setting::Model => self.models.as_ref()?,
            _ => return None,
        };
        let option = ConfigOption {
            id: String::new(),
            name: String::new(),
            category: None,
            current: current.clone(),
            options: choices.clone(),
        };
        Some(acp_setting_options(&option, s))
    }

    fn acp_setting_label(&self, s: Setting) -> Option<String> {
        let (current, options) = self.acp_setting(s)?;
        Some(acp_label(s, &current, &options))
    }

    fn config_by_category(&self, category: &str) -> Option<&ConfigOption> {
        self.config
            .iter()
            .find(|o| o.category.as_deref() == Some(category) || o.id == category)
    }

    /// Kills the agent now instead of when the entity is dropped.
    pub fn shutdown(&mut self) {
        // Dropping the route ends what the agent waits on as cancelled.
        self.secrets = secret_card::Secrets::default();
        self.automation_asks.clear();
        self._setup = None;
        self._prompt = None;
        self._pump = None;
        self._connect = None;
        self.conn = None;
        self.lease = None;
        self.caller = None;
        self.tasks.clear();
        self._quiet = None;
        self._linger = None;
    }

    // ---- persistence -----------------------------------------------------

    /// A snapshot to save or send. The entries are shared, not copied: an entry
    /// that changes later is copied then (see `Arc::make_mut`).
    pub fn transcript(&self, cx: &App) -> Transcript {
        let (entries, queue) = self.saved_parts();
        Transcript {
            queue,
            ..self.transcript_of(entries, cx)
        }
    }

    /// The transcript as it is, with `entries` in place of its own.
    pub(super) fn transcript_of(&self, entries: Vec<Arc<Entry>>, cx: &App) -> Transcript {
        Transcript {
            version: crate::stored::FORMAT,
            meta: self.meta(),
            entries,
            usage: self.usage.clone(),
            fork_point: self.fork_point.clone(),
            interrupted: self.is_busy(),
            resume: false,
            restart_note: None,
            queue: self.queue.clone(),
            handoff: self.handoff.clone(),
            notes: self.notes.clone(),
            subagents: self.subagent_records(cx),
        }
    }

    /// Takes the totals a saved transcript had, unless the session already counts its own.
    fn restore_usage(&mut self, saved: Usage) {
        if self.usage.total_tokens() > 0
            || self.usage.cost.is_some()
            || self.usage.credits.is_some()
        {
            return;
        }
        let estimate = self.usage.cost_estimate;
        self.usage = Usage {
            cost_estimate: estimate,
            limit: None,
            ..saved
        };
    }

    /// Written so only the owner can read it: it holds the whole chat.
    pub fn save_transcript(&self, path: &Path, cx: &App) -> Result<()> {
        crate::durable::write_private(path, &self.transcript(cx).to_file_bytes()?)
            .with_context(|| format!("writing {}", path.display()))
    }

    pub fn read_transcript(path: &Path) -> Result<Transcript> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let mut t: Transcript = match serde_json::from_slice(&bytes) {
            Ok(t) => t,
            Err(_) if crate::stored::is_newer(&bytes) => return Err(Problem::Newer.into()),
            Err(e) => return Err(Problem::Unreadable(e.to_string()).into()),
        };
        if t.version > crate::stored::FORMAT {
            return Err(Problem::Newer.into());
        }
        strip_saved_hints(&mut t.entries);
        Ok(t)
    }

    /// Replaces the history with a saved transcript. Call right after [`Thread::start`]
    /// (or use [`Thread::restore`]); a later `session/load` replay is then ignored.
    pub fn load_transcript(&mut self, path: &Path, cx: &mut Context<Self>) -> Result<()> {
        let t = Self::read_transcript(path)?;
        if self.meta.title.is_empty() {
            self.meta.title = t.meta.title;
            self.title_locked = !self.meta.title.is_empty();
            cx.emit(ThreadEvent::TitleChanged);
        }
        self.meta.created = self.meta.created.min(t.meta.created);
        let mut entries = t.entries;
        fill_replaced_history(&mut entries, &self.cwd);
        self.set_entries(entries);
        self.load_subagents(t.subagents, true, cx);
        self.restore_usage(t.usage);
        self.fork_point = self.fork_point.take().or(t.fork_point);
        cx.emit(ThreadEvent::Reset);
        cx.notify();
        Ok(())
    }

    fn set_entries(&mut self, mut entries: Vec<Arc<Entry>>) {
        // Whatever was still going when the transcript was saved is not anymore.
        for e in &mut entries {
            if let Entry::Notice {
                mark: Some(NoticeMark::Busy),
                ..
            } = &**e
                && let Entry::Notice { mark, .. } = Arc::make_mut(e)
            {
                *mark = None;
            }
        }
        self.entries = entries;
        self.native.blocks.clear();
        self.native.cursors = Default::default();
        self.tool_index = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match &**e {
                Entry::Tool(t) => Some((t.id.clone(), i)),
                _ => None,
            })
            .collect();
        self.suppress_replay = !self.entries.is_empty();
    }

    // ---- change plumbing -------------------------------------------------

    fn entries_changed(&mut self, from: usize, cx: &mut Context<Self>) {
        let from = self.grown.take().map_or(from, |g| g.min(from));
        self.meta.updated = unix_now();
        if self.turn_started.is_some()
            && let Some(Entry::Tool(t)) = self.entries.get(from).map(Arc::as_ref)
            && matches!(t.status, ToolStatus::Completed | ToolStatus::Failed)
        {
            let turn = self.current_turn().map_or(0, |ix| ix + 1);
            self.stuck = loops::detect(
                self.entries.get(turn..).unwrap_or(&[]),
                &self.stuck_dismissed,
            );
        }
        cx.emit(ThreadEvent::EntriesChanged { from });
        cx.notify();
    }

    /// Entry `ix`'s text grew by a streamed chunk. On a software renderer each
    /// frame costs tens of milliseconds of CPU, so the chunks that arrive
    /// before the motion clock's next tick redraw the window once, on that tick.
    fn grew(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !crate::ui::motion::streams_on_tick() {
            return self.entries_changed(ix, cx);
        }
        self.grown = Some(self.grown.map_or(ix, |g| g.min(ix)));
        if self.grown_flush.is_none() {
            self.grown_flush = Some(cx.spawn(async move |this, cx| {
                crate::ui::motion::next_tick().await;
                let _ = this.update(cx, |t, cx| {
                    t.grown_flush = None;
                    if let Some(ix) = t.grown {
                        t.entries_changed(ix, cx);
                    }
                });
            }));
        }
    }

    fn meta_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    fn set_status(&mut self, status: ThreadStatus, cx: &mut Context<Self>) {
        if status == ThreadStatus::Idle && self.handoff_sent {
            self.handoff = None;
            self.handoff_sent = false;
        }
        if self.status != status {
            self.status = status;
            cx.emit(ThreadEvent::StatusChanged);
            cx.notify();
        }
    }

    fn push_entry(&mut self, entry: Entry, cx: &mut Context<Self>) -> usize {
        let ix = self.entries.len();
        if let Entry::Tool(t) = &entry {
            self.tool_index.insert(t.id.clone(), ix);
        }
        self.entries.push(Arc::new(entry));
        self.entries_changed(ix, cx);
        ix
    }

    fn notice(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.post_marked_notice(text, error, None, cx);
    }

    /// Notes a new failure. The report of an earlier one is not this one's, so
    /// feedback must not link it.
    fn record_failure(&mut self, at: FailedAt) {
        self.status_detail = None;
        self.failed_at = Some(at);
        self.failure_unreported = true;
        self.error_event = None;
    }

    fn fail(&mut self, at: FailedAt, message: String, cx: &mut Context<Self>) {
        self.record_failure(at);
        self.set_status(ThreadStatus::Error(message), cx);
    }

    // ---- connection ------------------------------------------------------

    fn connect(&mut self, cx: &mut Context<Self>) {
        // A server's session: its agent runs there, never here.
        if self.remote || self.opening.waits_for_folder() {
            return;
        }
        self.opening.step_started();
        self.conn = None;
        self.lease = None;
        self.caller = None;
        self._pump = None;
        self._setup = None;
        self._prompt = None;
        (self.prompting, self.held, self.auto_turn) = (false, false, false);
        self.tasks.clear();
        self._quiet = None;
        self._linger = None;
        self.permissions.clear();
        self.native.questions.clear();
        self.needs_login = false;
        self.needs_install = None;
        #[cfg(feature = "bots")]
        {
            let root = crate::bots::store::root();
            if crate::bots::session::in_bots_folder(&root, &self.cwd) && !self.cwd.is_dir() {
                let folder = self.cwd.display().to_string();
                let why = t!("agent-thread-bot-folder-gone", folder = folder).to_string();
                return self.fail(FailedAt::Spawn, why, cx);
            }
            self.read_bot_files();
        }
        self.status_detail = Some(starting_line(self.kind));
        self.set_status(ThreadStatus::Connecting, cx);
        let kind = self.kind;
        let native = self.backend == Backend::Native;
        let cwd = self.cwd.clone();
        #[cfg(feature = "bots")]
        let gate_cwd = cwd.clone();
        let install = self.take_install_approval();
        let pinned = self.meta.seat.clone();
        let pinned_key = self.meta.seat_key.clone();
        let secret_token = self.open_secret_route(cx);
        let services = self.secrets.has_services();
        self._connect = Some(cx.spawn(async move |this, cx| {
            let (progress_tx, mut progress_rx) = fmpsc::unbounded::<String>();
            let resolve = cx.background_executor().spawn(async move {
                let server = |sandboxed: bool| {
                    let token = secret_token.as_deref()?;
                    let mut server = super::secret::McpCommand::for_chat(token, sandboxed)?;
                    if services {
                        server.with_services(!super::secret::offered_to(kind));
                    }
                    Some(server)
                };
                // Other tools' tokens and keys stay out of an agent outside
                // the sandbox too; inside, `Session::wrap` drops them.
                let scrub = |spec: &mut launch::LaunchSpec| {
                    // The project's saved secrets set as variables (Settings ›
                    // Project) are set here, so the scrub below keeps them.
                    spec.env.extend(super::saved_secret::env_for(&cwd));
                    let set: Vec<String> = spec.env.iter().map(|(k, _)| k.clone()).collect();
                    spec.unset
                        .extend(super::sandbox::scrubbed(kind, &cwd, false, &set));
                };
                // Droid's own protocol goes through the same sandbox as ACP.
                let mut spec = if native {
                    launch::resolve_droid_native(Some(&cwd))?
                } else {
                    launch::resolve(kind, Some(&cwd), install, &|line| {
                        let _ = progress_tx.unbounded_send(line);
                    })?
                };
                let sandboxed = super::sandbox::wanted(&cwd).map_err(|e| {
                    anyhow!("{e}. The sandbox won't start an agent in a Git folder it can't trust.")
                })?;
                let server = server(sandboxed);
                if kind == AgentKind::Codex
                    && let Some(server) = &server
                {
                    launch::codex_add_mcp(&mut spec, super::secret::SERVER, server.codex());
                }
                // Each Claude Code session on a seat of its own, in its own
                // environment only; none in the sandbox. See `seats`.
                let seat = (kind == AgentKind::Claude).then(|| {
                    seats::assign(pinned.as_deref(), pinned_key.as_deref(), sandboxed)
                });
                if let Some(seats::Seating::On(seat)) = &seat {
                    let (set, unset) = seat.env();
                    spec.env.extend(set);
                    spec.unset.extend(unset);
                }
                if !sandboxed {
                    scrub(&mut spec);
                    return Ok((spec, seat, None, server));
                }
                // Its tools would run in arakun itself, outside any sandbox.
                if kind == AgentKind::WorkersAi {
                    anyhow::bail!(
                        "Workers AI runs its tools inside arakun, which has no sandbox for them yet. Turn off Sandbox agents in Settings › Project to use it here."
                    );
                }
                spec.env.extend(super::saved_secret::env_for(&cwd));
                let sandbox = super::sandbox::Session::new(kind, &cwd)?;
                let spec = sandbox.wrap(spec);
                Ok((spec, seat, Some(Arc::new(sandbox)), server))
            });
            let progress = {
                let this = this.clone();
                cx.spawn(async move |cx| {
                    while let Some(line) = progress_rx.next().await {
                        let _ = this.update(cx, |t, cx| {
                            t.status_detail = Some(line.into());
                            cx.notify();
                        });
                    }
                })
            };
            let spec = resolve.await;
            progress.await;
            #[cfg(feature = "bots")]
            let spec = {
                let gate_of = |t: &mut Self| {
                    t.started_with = t.bot_lets();
                    Some((t.gated_by()?, t.arakun_id.clone()))
                };
                let bot = this.update(cx, |t, _| gate_of(t)).ok().flatten();
                match (bot, spec) {
                    (Some((bot, id)), Ok((mut spec, seat, sandbox, mut server))) => {
                        let (cwd, sandboxed) = (gate_cwd, sandbox.is_some());
                        let gated = cx
                            .background_spawn(async move {
                                let own = server.as_mut();
                                gate(&mut spec, kind, &bot, &cwd, sandboxed, id, own)
                                    .map(|()| (spec, server))
                            })
                            .await;
                        gated.map(|(spec, server)| (spec, seat, sandbox, server))
                    }
                    (_, spec) => spec,
                }
            };
            let _ = this.update(cx, |t, cx| match spec {
                Ok((spec, seat, sandbox, server)) => {
                    t.secrets.server = server;
                    match seat {
                        Some(seats::Seating::On(seat)) => t.take_seat(seat, cx),
                        // Off its seat for this run; the pin stays for the next.
                        Some(seats::Seating::Off(Some(text))) => t.notice(text, false, cx),
                        _ => {}
                    }
                    t.sandbox = sandbox;
                    t.launch(spec, cx)
                }
                Err(e) => {
                    t.needs_install = e.downcast_ref::<launch::AdapterInstall>().cloned();
                    t.fail(FailedAt::Resolve, format!("{e:#}"), cx)
                }
            });
        }));
    }

    /// The session runs on `seat` from now on: saved with it (once a seat is
    /// saved, it stays) and counted as live there.
    fn take_seat(&mut self, seat: seats::Assignment, cx: &mut Context<Self>) {
        // `assign` counted it live when it picked; a pin it kept, here.
        let lease = seat.lease.unwrap_or_else(|| seats::lease(&seat.seat));
        self.lease = Some(lease);
        if self.meta.seat.as_deref() != Some(seat.seat.as_str()) || self.meta.seat_key != seat.key {
            self.meta.seat = Some(seat.seat);
            self.meta.seat_key = seat.key;
            self.meta_changed(cx);
        }
        if let Some(text) = seat.notice {
            self.notice(text, false, cx);
        }
    }

    /// This session does work for `bot`: the agent process it starts next is
    /// held to what the person lets that bot do.
    #[cfg(feature = "bots")]
    pub fn set_works_for(&mut self, bot: &str) {
        self.works_for = Some(bot.to_string());
    }

    /// The bot whose gate this session's agent goes through.
    #[cfg(feature = "bots")]
    fn gated_by(&self) -> Option<String> {
        let own = || crate::bots::session::bot_of(&crate::bots::store::root(), &self.cwd);
        self.works_for.clone().or_else(own)
    }

    /// What the person lets this session's bot do and use, as its agent is
    /// told when it starts.
    #[cfg(feature = "bots")]
    fn bot_lets(&self) -> Option<Value> {
        let bot = self.gated_by()?;
        let bot = crate::bots::store::record(&crate::bots::store::root(), &bot).load();
        Some(json!([bot.autonomy, bot.repos, bot.connections]))
    }

    /// Whether the person changed that since, so the agent starts again with
    /// the same session before the next prompt: it has no other way to get a
    /// service it was not started with. Never while it does something.
    #[cfg(feature = "bots")]
    fn bot_changed(&self) -> bool {
        self.status == ThreadStatus::Idle
            && self.queue.is_empty()
            && self.tasks.running() == 0
            && crate::bots::own_tools::can_hold(self.kind)
            && self.bot_lets() != self.started_with
    }

    /// The name to give this session before its first turn, when it works for
    /// a bot on Codex. The adapter asks a model for the name of one without,
    /// in a session of its own that none of what holds the bot reaches: it has
    /// every service of the person's Codex.
    #[cfg(feature = "bots")]
    fn title_for_gate(&self) -> Option<String> {
        let bot = self.gated_by().filter(|_| self.kind == AgentKind::Codex)?;
        let prompt = || self.queue.first().map(|p| attach::title(p, 80));
        let known = Some(self.meta.title.clone()).filter(|t| !t.is_empty());
        let title = known.or_else(prompt).filter(|t| !t.is_empty());
        Some(title.unwrap_or(bot))
    }

    /// The seat the agent process runs on, while it runs.
    pub fn seat(&self) -> Option<&str> {
        self.lease.as_ref().map(seats::Lease::seat)
    }

    /// Spawns on the main thread on purpose: PR_SET_PDEATHSIG fires when the
    /// *thread* that forked exits, and the main thread lives as long as arakun.
    fn launch(&mut self, mut spec: launch::LaunchSpec, cx: &mut Context<Self>) {
        if let Some(id) = &self.arakun_id {
            self.secrets.named(id);
            spec.env.push((super::SESSION_VAR.into(), id.into()));
        }
        // `arakun bot` in a bot's chat works on that bot.
        #[cfg(feature = "bots")]
        if let Some(bot) = crate::bots::session::bot_of(&crate::bots::store::root(), &self.cwd) {
            spec.env
                .push((crate::bots::session::ENV_VAR.into(), bot.into()));
        }
        // Only a sandboxed agent has to prove who it is: the app's own socket
        // takes a session at its word.
        self.caller = match (&self.sandbox, &self.arakun_id) {
            (Some(_), Some(id)) => super::caller::Token::open(id),
            _ => None,
        };
        if let Some(token) = &self.caller {
            spec.env
                .push((super::caller::VAR.into(), token.as_str().into()));
        }
        let dialect = match self.backend {
            Backend::Acp => Dialect::Acp,
            Backend::Native => Dialect::Factory,
        };
        let spawned = if self.kind == AgentKind::WorkersAi {
            Connection::in_process(self.kind, super::workers_ai::serve)
        } else {
            Connection::spawn(self.kind, &spec, &self.cwd, dialect)
        };
        match spawned {
            Ok((conn, rx)) => self.set_up(conn, rx, cx),
            Err(e) => {
                self.lease = None;
                self.caller = None;
                self.fail(FailedAt::Spawn, format!("{e:#}"), cx)
            }
        }
    }

    /// Sets the session up with the agent behind `conn`: goes on with the one
    /// it had when the agent can resume it, else starts a new one.
    fn set_up(
        &mut self,
        conn: Connection,
        mut rx: fmpsc::UnboundedReceiver<Incoming>,
        cx: &mut Context<Self>,
    ) {
        let conn = Rc::new(conn);
        self.conn = Some(conn.clone());
        self.status_detail = Some(t!("agent-thread-connecting", agent = self.kind.label()));
        cx.notify();
        self._pump = Some(cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.next().await {
                if this.update(cx, |t, cx| t.incoming(msg, cx)).is_err() {
                    break;
                }
            }
        }));
        if self.backend == Backend::Native {
            return self.native_setup(conn, cx);
        }
        let cwd = self.cwd.display().to_string();
        let resume = self.session_id.clone();
        if resume.is_some() {
            self.meta.settings = self.kept_settings();
            let kept = |s: Setting| Some((s, self.meta.settings.get(s.key())?.clone()));
            self.want_config = RESUMED_SETTINGS.into_iter().filter_map(kept).collect();
        }
        let have_history = self.suppress_replay;
        let kind = self.kind;
        let choice = self.auth_choice.take();
        // Droid gets the arakun hint on its command line, OpenCode and Codex in
        // their environment (`launch::resolve`); Claude's adapter takes it here.
        let servers = self.acp_mcp_servers();
        #[cfg(feature = "bots")]
        let mut options = held_options(&self.cwd, self.gated_by().as_deref());
        #[cfg(not(feature = "bots"))]
        let mut options = claude_options(&self.cwd);
        if self.lean {
            options["disallowedTools"] = json!(LEAN_WITHOUT);
        }
        let meta = match self.kind {
            AgentKind::Claude => json!({
                "systemPrompt": {"append": claude_system_hint(&self.cwd, self.meta.focus, self.captain)},
                "claudeCode": {"options": options},
            }),
            // Arakun's own agent words its system prompt for the focus (`workers_ai::focus_in`).
            AgentKind::WorkersAi => json!({"arakun": {"focus": self.meta.focus}}),
            _ => json!({}),
        };
        self._setup = Some(cx.spawn(async move |this, cx| {
            let init = conn
                .request(
                    "initialize",
                    json!({
                        "protocolVersion": 1,
                        "clientCapabilities": client_capabilities(),
                        "clientInfo": {"name": "arakun", "title": "arakun", "version": env!("ARAKUN_VERSION")}
                    }),
                )
                .await;
            let init = match init {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |t, cx| {
                        let msg = t.initialize_message(&e);
                        t.fail(FailedAt::Initialize(e.code), msg, cx)
                    });
                    return;
                }
            };
            let caps = &init["agentCapabilities"];
            let load = caps["loadSession"].as_bool().unwrap_or(false);
            let resume_cap = caps["sessionCapabilities"].get("resume").is_some();
            let image = caps["promptCapabilities"]["image"].as_bool().unwrap_or(false);
            let embedded = caps["promptCapabilities"]["embeddedContext"]
                .as_bool()
                .unwrap_or(false);
            let fork = caps["sessionCapabilities"].get("fork").is_some();
            let quota = caps.get("quota").is_some_and(Value::is_object);
            let rename = [&init["_meta"], &caps["_meta"]].iter().any(|m| {
                m["jetbrains"]["air"]["capabilities"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|c| c.as_str() == Some("sessionRename")))
            });
            // A registry agent says how it signs in; the session footer and
            // its connection offer these.
            let methods = auth::parse(&init);
            if let AgentKind::Registry(_) = kind {
                auth::remember(kind, methods.clone());
            }
            let _ = this.update(cx, |t, _| {
                t.caps = Caps {
                    load,
                    resume: resume_cap,
                    image,
                    pdf: embedded && t.kind == AgentKind::Claude,
                    fork,
                    rename,
                    quota,
                };
                let info = &init["agentInfo"];
                t.agent_title = str_of(info, "title")
                    .or_else(|| str_of(info, "name"))
                    .map(|n| match str_of(info, "version") {
                        Some(v) => format!("{n} {v}"),
                        None => n,
                    });
            });

            let mut session = None;
            if let Some(id) = resume {
                let params =
                    json!({"sessionId": id, "cwd": cwd, "mcpServers": servers, "_meta": meta});
                // With a transcript on screen a plain resume is enough; replaying
                // the whole history over ACP would only be thrown away.
                if have_history && resume_cap {
                    match conn.request("session/resume", params.clone()).await {
                        Ok(v) => session = Some((id.clone(), v)),
                        // l10n: a trace line for the log.
                        Err(e) => log_note(&format!("session/resume failed: {e}")),
                    }
                }
                if session.is_none() && load {
                    let _ = this.update(cx, |t, cx| {
                        t.replaying = true;
                        t.status_detail = Some(t!("agent-thread-loading-session"));
                        cx.notify();
                    });
                    let r = conn.request("session/load", params).await;
                    let _ = this.update(cx, |t, _| t.replaying = false);
                    match r {
                        Ok(v) => session = Some((id.clone(), v)),
                        // l10n: a trace line for the log.
                        Err(e) => log_note(&format!("session/load failed: {e}")),
                    }
                }
                if session.is_none() {
                    let _ = this.update(cx, |t, cx| {
                        t.notice(
                            t!("agent-thread-reopen-failed").to_string(),
                            false,
                            cx,
                        )
                    });
                }
            }
            let fresh = session.is_none();
            if fresh {
                let method = match kind {
                    AgentKind::Registry(id) => {
                        let kept = cx
                            .background_spawn(crate::guard::task_or_default(async move {
                                auth::kept(id.as_str())
                            }))
                            .await
                            .map(|k| k.method);
                        auth::chosen(choice.as_deref(), kept.as_deref(), &methods)
                    }
                    _ => None,
                };
                if method.is_some() {
                    let _ = this.update(cx, |t, cx| {
                        t.status_detail =
                            Some(t!("agent-thread-signing-in", agent = t.kind.label()));
                        cx.notify();
                    });
                }
                let params = json!({"cwd": cwd, "mcpServers": servers, "_meta": meta});
                let made = auth::new_session(&conn, method.as_deref(), params).await;
                if let AgentKind::Registry(_) = kind {
                    match &made {
                        Ok(_) => auth::report(kind, crate::connection::Status::Ready { who: None }),
                        Err(e) if e.code == RpcError::AUTH_REQUIRED => {
                            auth::report(kind, crate::connection::Status::NeedsSignIn)
                        }
                        Err(_) => {}
                    }
                }
                match made {
                    Ok(v) => match str_of(&v, "sessionId") {
                        Some(id) => session = Some((id, v)),
                        None => {
                            let _ = this.update(cx, |t, cx| {
                                let msg = crate::t!("agent-thread-no-session-id").to_string();
                                t.fail(FailedAt::Session(None), msg, cx)
                            });
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = this.update(cx, |t, cx| {
                            let what = match method {
                                Some(_) => t!("agent-thread-sign-in-failed"),
                                None => t!("agent-thread-start-failed"),
                            };
                            let msg = t.describe_error(&e, &what);
                            t.fail(FailedAt::Session(Some(e.code)), msg, cx)
                        });
                        return;
                    }
                }
            }
            let Some((id, v)) = session else { return };
            #[cfg(feature = "bots")]
            {
                let title = this.read_with(cx, |t, _| t.title_for_gate());
                if let Ok(Some(title)) = title
                    && let Err(e) = conn
                        .request("_session/rename", json!({"sessionId": id, "title": title}))
                        .await
                {
                    let _ = this.update(cx, |t, cx| {
                        let msg = t!("bots-gate-failed", why = e.to_string()).to_string();
                        t.fail(FailedAt::Session(Some(e.code)), msg, cx)
                    });
                    return;
                }
            }
            let _ = this.update(cx, |t, cx| {
                // What a new session starts with is OpenCode's default; a reopened one has its own.
                if fresh && t.kind == AgentKind::OpenCode {
                    super::catalog::remember_opencode_options(&v["configOptions"]);
                }
                if fresh
                    && matches!(
                        t.kind,
                        AgentKind::Codex
                            | AgentKind::Devin
                            | AgentKind::GrokBuild
                            | AgentKind::Antigravity
                    )
                {
                    let raw = v["configOptions"].clone();
                    let kind = t.kind;
                    cx.background_spawn(crate::guard::task(async move {
                        match kind {
                            AgentKind::Codex => super::catalog::remember_codex_options(&raw),
                            AgentKind::Devin => super::catalog::remember_devin_options(&raw),
                            AgentKind::GrokBuild => super::catalog::remember_grok_build_options(&raw),
                            _ => super::catalog::remember_antigravity_options(&raw),
                        }
                    }))
                    .detach();
                }
                t.session_ready(id, &v, cx)
            });
        }));
    }

    fn session_ready(&mut self, id: String, v: &Value, cx: &mut Context<Self>) {
        self.session_id = Some(id);
        self.meta.session_id = self.session_id.clone();
        self.suppress_replay = false;
        self.apply_session_state(v);
        self.status_detail = None;
        self.set_status(ThreadStatus::Idle, cx);
        self.meta_changed(cx);
        self.apply_wanted_config(cx);
        self.acp_session_ready(cx);
        self.drain_queue(cx);
    }

    fn apply_session_state(&mut self, v: &Value) {
        if let Some(m) = v.get("modes").filter(|m| m.is_object()) {
            self.modes = Some((
                str_of(m, "currentModeId").unwrap_or_default(),
                parse_choices(m.get("availableModes"), "id"),
            ));
        }
        if let Some(m) = v.get("models").filter(|m| m.is_object()) {
            self.models = Some((
                str_of(m, "currentModelId").unwrap_or_default(),
                parse_choices(m.get("availableModels"), "modelId"),
            ));
        }
        if let Some(c) = v.get("configOptions").filter(|c| c.is_array()) {
            self.config = parse_config(c);
            if self.kind == AgentKind::Claude {
                super::catalog::remember_claude_options(c);
            }
        }
    }

    fn initialize_message(&mut self, e: &RpcError) -> String {
        let msg = crate::t!("agent-thread-initialize-failed", error = e.to_string()).to_string();
        if e.code == RpcError::AUTH_REQUIRED || self.says_signed_out(&e.message) {
            return self.not_signed_in(&msg);
        }
        msg
    }

    fn exit_message(&mut self, status: &dyn std::fmt::Display, stderr_tail: &str) -> String {
        let tail: Vec<&str> = stderr_tail.lines().rev().take(6).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        let mut msg = format!("{} exited ({status}).", self.kind.label());
        if !tail.is_empty() {
            msg.push('\n');
            msg.push_str(&tail.join("\n"));
        }
        if self.says_signed_out(&tail.join("\n")) {
            return self.not_signed_in(&msg);
        }
        msg
    }

    /// Whether the agent's connection reads `said` as a sign-in that is
    /// missing or ran out.
    fn says_signed_out(&self, said: &str) -> bool {
        use crate::connection::Connection as _;
        crate::connection::agents::AgentConnection::new(self.kind)
            .classify(said)
            .is_some()
    }

    /// Says the agent is not signed in and how to sign in, with what failed
    /// under it: a wording matched by mistake still shows the real cause.
    fn not_signed_in(&mut self, failed: &str) -> String {
        self.needs_login = true;
        let mut msg = match &self.auth_hint {
            Some(hint) => t!(
                "agent-thread-not-signed-in-hint",
                agent = self.kind.label(),
                hint = hint.as_str()
            ),
            None => t!("agent-thread-not-signed-in", agent = self.kind.label()),
        }
        .to_string();
        msg.push(' ');
        msg.push_str(&self.kind.login_hint());
        msg.push('\n');
        msg.push_str(failed);
        msg
    }

    fn describe_error(&mut self, e: &RpcError, what: &str) -> String {
        let failed = match self.failure.take() {
            Some(failure) => format!("{what}: {failure}"),
            None => format!("{what}: {e}"),
        };
        let said = &e.message;
        if e.code == RpcError::AUTH_REQUIRED || self.says_signed_out(said) {
            return self.not_signed_in(&failed);
        }
        failed
    }

    /// Where the session failed, while it shows the error.
    pub fn failed_at(&self) -> Option<FailedAt> {
        self.failed_at
            .filter(|_| matches!(self.status, ThreadStatus::Error(_)))
    }

    /// The failure to send to crash reports, once each. A disconnect waits: the
    /// process's exit follows it within moments and brings the exit code. When
    /// `closing`, nothing will follow, so a waiting disconnect goes out as it is.
    pub fn take_failure_report(&mut self, closing: bool) -> Option<FailedAt> {
        let at = self.failed_at()?;
        if !self.failure_unreported || (at == FailedAt::Disconnected && !closing) {
            return None;
        }
        self.failure_unreported = false;
        Some(at)
    }

    pub fn set_error_event(&mut self, event: Option<String>) {
        self.error_event = event;
    }

    pub fn error_event(&self) -> Option<&str> {
        self.error_event.as_deref()
    }

    pub fn needs_login(&self) -> bool {
        self.needs_login && matches!(self.status, ThreadStatus::Error(_))
    }

    /// The adapter the session waits for, while it waits for the user to agree.
    pub fn needs_install(&self) -> Option<&launch::AdapterInstall> {
        self.needs_install
            .as_ref()
            .filter(|_| matches!(self.status, ThreadStatus::Error(_)))
    }

    /// Whether the session is still in the state a phone notice of `kind`
    /// is about: waiting for the user, or not at work again. A notice that
    /// waits for the user to leave goes only while this holds.
    pub fn still(&self, kind: crate::phone::notify::Kind) -> bool {
        use crate::phone::notify::Kind;
        match kind {
            Kind::Input => {
                self.pending_permission().is_some()
                    || self.pending_question().is_some()
                    || self.needs_install().is_some()
            }
            Kind::Done | Kind::Error => self.status != ThreadStatus::Working,
        }
    }

    /// Spends the user's yes on one attempt: a later reconnect asks again if the
    /// adapter is gone by then.
    fn take_install_approval(&mut self) -> bool {
        std::mem::take(&mut self.install_approved)
    }

    /// The user agreed to install the adapter [`Self::needs_install`] names.
    pub fn install_adapter(&mut self, cx: &mut Context<Self>) {
        self.install_approved = true;
        self.connect(cx);
    }

    /// Asks whoever hosts the thread to run the agent's sign-in in a terminal.
    pub fn request_login(&mut self, cx: &mut Context<Self>) {
        cx.emit(ThreadEvent::LoginRequested);
    }

    /// The ways a registry agent that is not signed in says it signs in.
    pub fn sign_in_methods(&self) -> Vec<auth::Method> {
        match self.kind {
            AgentKind::Registry(_) if self.needs_login() && !self.remote => {
                auth::methods(self.kind)
            }
            _ => Vec::new(),
        }
    }

    /// Signs in with one of [`Self::sign_in_methods`]: starts the agent again
    /// and calls `authenticate` before `session/new`, or runs a terminal
    /// method in a terminal. A key method's key is kept first
    /// ([`Self::submit_key`]).
    pub fn sign_in_with(&mut self, method: &str, cx: &mut Context<Self>) {
        let Some(m) = auth::methods(self.kind)
            .into_iter()
            .find(|m| m.id == method)
        else {
            return;
        };
        let auth::How::Terminal { args, env } = m.how else {
            self.auth_choice = Some(m.id);
            return self.connect(cx);
        };
        let kind = self.kind;
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task(async move {
                    auth::terminal(kind, &args, &env)
                }))
                .await;
            let _ = this.update(cx, |t, cx| match found {
                Ok((command, env)) => cx.emit(ThreadEvent::TerminalSignIn { command, env }),
                Err(e) => t.notice(
                    t!(
                        "agent-thread-sign-in-terminal-failed",
                        why = format!("{e:#}")
                    )
                    .to_string(),
                    true,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Keeps the key typed for a registry agent, then signs in with the method
    /// that takes it. The error says what was wrong with it.
    pub fn submit_key(
        &mut self,
        values: &[(&str, &str)],
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        use crate::connection::Connection as _;
        crate::connection::agents::AgentConnection::new(self.kind).submit(values)?;
        if let AgentKind::Registry(id) = self.kind
            && let Some(kept) = auth::kept(id.as_str())
        {
            self.sign_in_with(&kept.method, cx);
        }
        Ok(())
    }

    /// Whether [`Self::retry`] can do anything here. A server's session runs
    /// its agent there: started here, it would run on this computer instead.
    pub fn can_retry(&self) -> bool {
        !self.remote
    }

    /// Reconnects after an error, or re-sends the prompt that failed.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if !self.can_retry() {
            return;
        }
        self.stop_limit_wait();
        if self.retry_folder(cx) {
            return;
        }
        match (
            &self.status,
            self.conn.is_some() && self.session_id.is_some(),
        ) {
            (ThreadStatus::Error(_), false) | (ThreadStatus::Connecting, false) => self.connect(cx),
            (ThreadStatus::Error(_), true) => {
                if let Some(text) = self.last_prompt.clone() {
                    // Reuses the prompt's entry: what the retry brings shows
                    // after any turn the agent took by itself since, in that
                    // turn's segment. Pushing the prompt again would show it
                    // twice and send its notes again.
                    self.start_turn(text, false, cx);
                } else {
                    self.set_status(ThreadStatus::Idle, cx);
                    self.drain_queue(cx);
                }
            }
            _ => {}
        }
    }

    // ---- prompting -------------------------------------------------------

    /// Whether a prompt can go out now. Settings picked before the session existed
    /// go out before the first prompt.
    fn ready(&self) -> bool {
        self.conn.is_some() && self.session_id.is_some() && !self.applying_config
    }

    /// Has the next prompt the user sends tell the agent `note`, without the
    /// chat showing it.
    pub fn add_note(&mut self, note: String) {
        // A note handed back by `take_notes` can reach the same thread twice.
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// Takes back a note no prompt has taken yet; whether it was still waiting.
    pub fn remove_note(&mut self, note: &str) -> bool {
        let before = self.notes.len();
        self.notes.retain(|n| n != note);
        self.notes.len() != before
    }

    /// The notes no prompt has taken yet. The transcript doesn't keep them, so
    /// whoever stops this thread has to.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// `prompt` without the notes it arrived with, which wait for the agent
    /// instead. A server gets a prompt and its notes as one text, and kept
    /// whole the chat would show them as typed.
    fn take_prompt_notes(&mut self, mut prompt: String) -> String {
        for note in super::chart::take_hints(&mut prompt) {
            self.add_note(note);
        }
        prompt.trim().to_string()
    }

    /// `text` with the notes waiting for the next prompt, each in a hint the
    /// chat doesn't show. They go with this prompt only.
    fn with_notes(&mut self, mut text: String) -> String {
        for note in std::mem::take(&mut self.notes) {
            text.push_str(&super::chart::hint(&note));
        }
        text
    }

    /// Makes this viewer the face of a session on a server.
    pub fn set_remote(&mut self) {
        self.remote = true;
    }

    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// What signs the agent in on the session's server, as its `state` says
    /// it (`phone::wire::sign_in`), or `None` once it is signed in.
    pub fn set_remote_sign_in(&mut self, line: Option<String>, cx: &mut Context<Self>) {
        if self.remote_sign_in != line {
            self.remote_sign_in = line;
            cx.notify();
        }
    }

    /// The line to run in a terminal on the session's server to sign its
    /// agent in, while it is not.
    pub fn remote_sign_in(&self) -> Option<&str> {
        self.remote_sign_in.as_deref().filter(|_| self.remote)
    }

    /// The server's queue for its session, as its `state` says it: shown as
    /// this session's own, while the server keeps and sends it.
    pub fn set_remote_queue(
        &mut self,
        queue: Vec<String>,
        paused: bool,
        sending_now: usize,
        cx: &mut Context<Self>,
    ) {
        if self.queue == queue && self.queue_paused == paused && self.urgent == sending_now {
            return;
        }
        self.urgent = sending_now.min(queue.len());
        self.queue = queue;
        self.queue_paused = paused && !self.queue.is_empty();
        self.meta_changed(cx);
    }

    pub fn fetched_images(&self) -> &HashMap<String, PathBuf> {
        &self.fetched_images
    }

    /// A copy of an image the server's session names arrived.
    pub fn image_fetched(&mut self, link: String, file: PathBuf, cx: &mut Context<Self>) {
        self.fetched_images.insert(link, file);
        cx.notify();
    }

    /// What the user did did not reach the server: the questionnaire can be
    /// answered again, and a rewind asked for is off.
    pub fn remote_undelivered(&mut self, cx: &mut Context<Self>) {
        self.native.remote_answered = None;
        self.remote_secret_undelivered();
        self.set_remote_rewind_plan(None, None, cx);
    }

    /// What a server's session waits on, as the server words it
    /// (`phone::wire::permission` and `question`): shown with the same cards
    /// as a session here, and answered through [`ThreadEvent::Remote`].
    pub fn set_remote_asks(
        &mut self,
        permission: &Value,
        question: &Value,
        cx: &mut Context<Self>,
    ) {
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
        let permission = permission["options"]
            .as_array()
            .map(|options| PermissionRequest {
                rpc_id: Value::Null,
                tool_call_id: text(permission, "tool_call_id"),
                title: text(permission, "title"),
                options: options
                    .iter()
                    .map(|o| PermissionOption {
                        id: text(o, "id"),
                        name: text(o, "name"),
                        kind: text(o, "kind"),
                    })
                    .collect(),
                plan: None,
                session: None,
                secret: permission["secret"].as_str().map(str::to_string),
                keychain: None,
                automation: None,
                fs_read: None,
            });
        let question = native::remote_question(question);
        let asked = permission.is_some() && self.permissions.is_empty();
        self.permissions = permission.into_iter().collect();
        self.native.questions = question.into_iter().collect();
        // Another questionnaire, or none: the one answered is done with.
        let front = self
            .native
            .questions
            .front()
            .map(native::AskUserRequest::remote_key);
        if self.native.remote_answered != front {
            self.native.remote_answered = None;
        }
        if asked {
            cx.emit(ThreadEvent::NeedsPermission);
        }
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    #[cfg(feature = "bots")]
    fn read_bot_files(&mut self) {
        let root = crate::bots::store::root();
        self.bot_files = crate::bots::session::Files::read(&root, &self.cwd);
    }

    /// The turn that ended may have changed what the bot remembers.
    #[cfg(feature = "bots")]
    fn note_learned(&mut self) {
        self.read_bot_files();
        let Some(before) = self.memory_before.take() else {
            return;
        };
        let root = crate::bots::store::root();
        let Some(bot) = crate::bots::session::bot_of(&root, &self.cwd) else {
            return;
        };
        let asked = self.entries.iter().rev().find_map(|e| match &**e {
            Entry::User { at, .. } => Some(*at),
            _ => None,
        });
        let session = self.session_id.as_deref().unwrap_or_default();
        self.learned.extend(crate::bots::memory::note(
            &root,
            &bot,
            &before,
            session,
            asked.unwrap_or(0),
        ));
    }

    /// What the bot remembered in the turn whose prompt was sent `at`.
    #[cfg(feature = "bots")]
    pub fn learned_at(&self, at: u64) -> impl Iterator<Item = &crate::bots::memory::Learned> {
        let session = self.session_id.as_deref().unwrap_or_default();
        self.learned
            .iter()
            .filter(move |l| l.turn == at && l.session == session)
    }

    /// The person takes back what the bot remembered in change `id`.
    #[cfg(feature = "bots")]
    pub fn undo_learned(&mut self, id: u32, cx: &mut Context<Self>) {
        let root = crate::bots::store::root();
        let Some(bot) = crate::bots::session::bot_of(&root, &self.cwd) else {
            return;
        };
        match crate::bots::memory::undo(&root, &bot, id) {
            Ok(l) => self.add_note(crate::bots::memory::undone_note(&l)),
            Err(e) => eprintln!("arakun: could not undo what {bot} remembered: {e}"),
        }
        self.learned = crate::bots::memory::list(&root, &bot);
        // The note says what changed.
        self.read_bot_files();
        cx.notify();
    }

    /// Whether this turn is the first-run turn of a bot not yet greeted.
    #[cfg(feature = "bots")]
    fn bot_first_run_due(&self) -> bool {
        crate::bots::session::bot_at(&crate::bots::store::root(), &self.cwd)
            .is_some_and(|b| !b.greeted)
    }

    /// Sends a prompt, or queues it while the agent is busy or still starting.
    pub fn send(&mut self, prompt: String, cx: &mut Context<Self>) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        if self.remote {
            cx.emit(ThreadEvent::Remote(RemoteAction::Send {
                text: prompt,
                now: false,
            }));
            return;
        }
        let prompt = self.take_prompt_notes(prompt);
        if prompt.is_empty() {
            return;
        }
        self.user_took_over();
        // What was held for the user goes on after this prompt.
        if std::mem::take(&mut self.on_hold) {
            self.queue_paused = false;
        }
        // The user moved on: the card's question is no longer theirs to answer.
        self.cancel_secrets(super::secret::Why::NewMessage, cx);
        self.cancel_automation_asks(super::secret::Why::NewMessage, cx);
        if !self.title_locked && self.meta.title.is_empty() {
            self.meta.title = summarize(&prompt);
            cx.emit(ThreadEvent::TitleChanged);
        }
        if self.open_with(&prompt, cx) {
            return;
        }
        // One sent while the first still waits goes after it.
        let ready = self.ready() && !self.is_opening();
        // A turn the agent took by itself takes the prompt in (Claude's adapter queues it).
        let free = self.auto_turn && !self.cancelling && self.status == ThreadStatus::Working;
        // A rewind under way would drop it with the prompts it goes back over.
        let rewinding = self.native.rewind.as_ref().is_some_and(|p| p.running);
        #[cfg(feature = "bots")]
        if ready && !rewinding && self.bot_changed() {
            // The agent kept nothing of a session without a turn.
            if self.entries.is_empty() {
                self.session_id = None;
            }
            self.queue.push(prompt);
            self.connect(cx);
            return self.meta_changed(cx);
        }
        match self.status {
            _ if rewinding => {
                self.queue.push(prompt);
                self.meta_changed(cx);
            }
            ThreadStatus::Idle | ThreadStatus::Error(_) if ready => {
                self.start_turn(prompt, true, cx)
            }
            ThreadStatus::Working if ready && free => self.start_turn(prompt, true, cx),
            _ => {
                self.queue.push(prompt);
                if matches!(self.status, ThreadStatus::Error(_)) && self.conn.is_none() {
                    self.connect(cx);
                }
                self.meta_changed(cx);
            }
        }
    }

    fn start_turn(&mut self, text: String, push_user: bool, cx: &mut Context<Self>) {
        let (Some(conn), Some(session_id)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        if let Some(plan) = self.native.rewind.take() {
            cx.emit(ThreadEvent::RewindChanged { entry: plan.entry });
        }
        // What the agent did on its own so far is logged as its own turn.
        if std::mem::take(&mut self.auto_turn) {
            let elapsed = self
                .turn_started
                .take()
                .map(|t| t.elapsed().as_millis() as u64);
            self.log_turn_usage(elapsed, cx);
            self.close_auto_entry(elapsed, cx);
        }
        let held = std::mem::take(&mut self.held);
        let message_id = (self.backend == Backend::Native).then(uuid_v4);
        let rewind_id = message_id.clone().or_else(|| self.acp_rewind_point());
        let user_ix = if push_user {
            Some(self.push_entry(
                Entry::User {
                    text: text.clone(),
                    at: unix_now(),
                    elapsed_ms: None,
                    message_id: rewind_id,
                    tokens: None,
                    shell_changes: Vec::new(),
                },
                cx,
            ))
        } else {
            if let Some(ix) = self.turn_user
                && self.backend == Backend::Native
                && let Some(Entry::User { message_id: id, .. }) =
                    self.entries.get_mut(ix).map(Arc::make_mut)
            {
                *id = message_id.clone();
            }
            self.turn_user
        };
        self.turn_user = user_ix;
        self.native.cursors.prompt_shown(user_ix);
        // A retry resends `last_prompt`, which already carries it.
        let handoff = self.handoff.as_ref().filter(|_| push_user);
        let first_here = handoff.is_some();
        // A retry resends a first prompt that already carried it.
        let carries_handoff = first_here || (!push_user && self.handoff_sent);
        let text = match handoff {
            Some(h) => {
                self.handoff_sent = true;
                format!(
                    "{h}

{text}"
                )
            }
            None => text,
        };
        // Added after the user entry, so the chat doesn't show them; `last_prompt`
        // keeps them for a retry.
        let text = if push_user {
            self.with_notes(text)
        } else {
            text
        };
        self.turn_started = Some(Instant::now());
        if push_user || self.turn_tree.is_none() {
            let cwd = self.cwd.clone();
            let meta = self.checkpoint_meta(checkpoint::Kind::TurnStart);
            self.turn_tree = Some(
                cx.background_spawn(crate::guard::task(async move { turn_start(&cwd, meta) }))
                    .shared(),
            );
        }
        self.turn_tokens = self.usage.total_tokens();
        self.turn_usage = self.usage.clone();
        self.turn_tools.clear();
        self.turn_from = self.entries.len();
        self.last_prompt = Some(text.clone());
        self.last_message_id = None;
        self.cancelling = false;
        self.stuck = None;
        self.stuck_dismissed.clear();
        self.rethink = None;
        self.set_status(ThreadStatus::Working, cx);
        let images = attach::images(&text, &self.cwd);
        let first = first_here
            || self
                .entries
                .iter()
                .filter(|e| matches!(&***e, Entry::User { .. }))
                .count()
                <= 1;
        #[allow(unused_mut)]
        let mut hint = if first {
            first_prompt_hint(self.kind, self.meta.focus)
        } else {
            String::new()
        };
        #[cfg(feature = "bots")]
        {
            let root = crate::bots::store::root();
            self.memory_before = crate::bots::session::bot_of(&root, &self.cwd)
                .map(|bot| crate::bots::memory::read(&root, &bot));
            // Work for its group is no chat with the person.
            self.bot_first_run =
                self.bot_first_run_due() && crate::bots::group::given(&text).is_none();
            if self.bot_first_run {
                hint.push_str(&super::chart::hint(crate::bots::session::FIRST_RUN));
            }
            let now = crate::bots::session::Files::read(&root, &self.cwd);
            let known = self.bot_files.as_ref();
            if let Some(told) = known.zip(now.as_ref()).and_then(|(k, n)| k.changed(n)) {
                hint.push_str(&super::chart::hint(&told));
            }
            self.bot_files = now;
        }
        if let Some(message_id) = message_id {
            return self.native_send(&conn, format!("{text}{hint}"), message_id, images, cx);
        }
        if !images.is_empty() && !self.caps.image {
            self.notice(
                t!("agent-thread-no-images", agent = self.kind.label()).to_string(),
                false,
                cx,
            );
        }
        let images = if self.caps.image { images } else { Vec::new() };
        // An agent that takes no PDFs still has their paths in the text.
        let documents = if self.caps.pdf {
            attach::documents(&text, &self.cwd)
        } else {
            Vec::new()
        };
        // The held prompt is answered once this one goes out; its response still
        // carries what it used.
        if held && let Some(old) = self._prompt.take() {
            old.detach();
        }
        self.prompt_seq += 1;
        self.prompting = true;
        let seq = self.prompt_seq;
        self._prompt = Some(cx.spawn(async move |this, cx| {
            let blocks = cx
                .background_spawn(crate::guard::task(async move {
                    images
                        .iter()
                        .map(|p| attach::acp_block(p))
                        .chain(documents.iter().map(|p| attach::acp_document_block(p)))
                        .collect::<Vec<_>>()
                }))
                .await;
            let mut prompt = vec![json!({"type": "text", "text": text})];
            if !hint.is_empty() {
                prompt.push(json!({"type": "text", "text": hint.trim_start()}));
            }
            for block in blocks {
                match block {
                    Ok(b) => prompt.push(b),
                    Err(e) => {
                        let _ = this.update(cx, |t, cx| {
                            let why = e.to_string();
                            t.notice(
                                t!("agent-thread-not-attached", error = why).to_string(),
                                false,
                                cx,
                            )
                        });
                    }
                }
            }
            // Stopped while the attachments were read: a `session/cancel` sent
            // before the prompt would not stop it, so it does not go out at all.
            let stopped = this
                .update(cx, |t, _| t.prompt_seq != seq || t.cancelling)
                .unwrap_or(true);
            if stopped {
                let cancelled = Ok(json!({"stopReason": "cancelled"}));
                let _ = this.update(cx, |t, cx| {
                    // The agent never got the handoff: the next prompt carries it.
                    if carries_handoff && t.prompt_seq == seq {
                        t.handoff_sent = false;
                    }
                    t.prompt_done(seq, cancelled, cx)
                });
                return;
            }
            let request = conn.request(
                "session/prompt",
                json!({"sessionId": session_id, "prompt": prompt}),
            );
            let result = request.await;
            let _ = this.update(cx, |t, cx| t.prompt_done(seq, result, cx));
        }));
    }

    /// An ACP prompt's response. One that went out before the last prompt was
    /// held for background subagents: the turn it belongs to is long settled.
    fn prompt_done(&mut self, seq: u64, result: Result<Value, RpcError>, cx: &mut Context<Self>) {
        if seq != self.prompt_seq {
            if let Ok(v) = &result {
                self.add_turn_tokens(v);
                self.meta_changed(cx);
            }
            return;
        }
        self.prompting = false;
        if !std::mem::take(&mut self.held) {
            if self.auto_turn {
                self.auto_turn = false;
                self.turn_started = self.turn_started.or(Some(Instant::now()));
            }
            return self.finish_turn(result, cx);
        }
        // The background work the response waited for is done; the turn was
        // the user's again since the agent's own part ended.
        let cancelled = std::mem::take(&mut self.cancelling);
        let ok = !cancelled
            && result
                .as_ref()
                .is_ok_and(|v| v["stopReason"].as_str() != Some("cancelled"));
        match &result {
            Ok(v) => {
                self.add_turn_tokens(v);
                if cancelled || v["stopReason"].as_str() == Some("cancelled") {
                    self.notice("Stopped", false, cx);
                }
            }
            Err(e) if e.code != RpcError::DISCONNECTED => {
                let msg = self.describe_error(e, &t!("agent-thread-turn-failed"));
                self.notice(msg, true, cx);
            }
            Err(_) => {}
        }
        if self.auto_turn {
            self.end_auto_turn(cx);
        } else {
            self.log_turn_usage(None, cx);
            if self.status == ThreadStatus::Working {
                let status = self.resting_status();
                self.set_status(status, cx);
            }
            self.meta_changed(cx);
            cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
            // A prompt sent now while the subagents stopped waits for this.
            self.drain_queue(cx);
            // A stop or a failure has its own notice.
            if ok {
                self.settle_if_done(cx);
            }
        }
    }

    /// The prompt's own work ended (Claude's adapter reports the main loop's
    /// result) while subagents it started run on: the adapter holds the
    /// response until they finish, but the user need not wait for it.
    fn release_turn(&mut self, cx: &mut Context<Self>) {
        self.held = true;
        self.stamp_turn(cx);
        let status = self.resting_status();
        self.set_status(status, cx);
        cx.emit(ThreadEvent::Finished {
            stop_reason: "end_turn".into(),
        });
        self.drain_queue(cx);
    }

    /// The agent works with no prompt of ours running: it took a turn by itself.
    fn wake(&mut self, cx: &mut Context<Self>) {
        let rest = super::tasks::Rest {
            prompted: self.prompt_running(),
            auto_turn: self.auto_turn,
            cancelling: self.cancelling,
            resting: matches!(
                self.status,
                ThreadStatus::Idle | ThreadStatus::Error(_) | ThreadStatus::NeedsInput
            ),
        };
        if super::tasks::wakes(rest) && self.parent.is_none() && self.conn.is_some() {
            self.begin_auto_turn(cx);
        }
    }

    /// Output came with no turn running: the agent took one by itself.
    fn begin_auto_turn(&mut self, cx: &mut Context<Self>) {
        self.auto_turn = true;
        // What it does from here on is this turn's, not the last prompt's.
        let ix = self.push_entry(
            Entry::AutoTurn {
                at: unix_now(),
                elapsed_ms: None,
                tokens: None,
                cause: self.tasks.turn_cause().map(str::to_string),
            },
            cx,
        );
        self.auto_entry = Some(ix);
        self.turn_started = Some(Instant::now());
        self.turn_tokens = self.usage.total_tokens();
        self.turn_usage = self.usage.clone();
        self.turn_tools.clear();
        self.turn_from = self.entries.len();
        // A question still open keeps the session waiting on the person.
        let status = self.resting_status();
        self.set_status(status, cx);
        // Droid says when every turn ends, its own too.
        if self.backend != Backend::Native {
            self.watch_quiet(cx);
        }
    }

    /// Ends the turn the agent took by itself once it has been quiet for a while,
    /// for agents that don't say when such a turn ends. A call still running
    /// holds it, unless it only stands for a command left in the background.
    fn watch_quiet(&mut self, cx: &mut Context<Self>) {
        self._quiet = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(super::tasks::QUIET / 3)
                    .await;
                let done = this.update(cx, |t, cx| {
                    if !t.auto_turn || t.prompt_running() {
                        return true;
                    }
                    let calls_running = t
                        .tool_started
                        .keys()
                        .any(|id| !t.tasks.is_background_call(id));
                    let quiet_for = t.last_event.map(|at| at.elapsed());
                    if super::tasks::quiet_over(quiet_for, calls_running, t.tasks.owns_turn()) {
                        t.end_auto_turn(cx);
                        return true;
                    }
                    false
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        }));
    }

    /// Claude's adapter reports a background task or a turn of its own.
    fn task_update(&mut self, u: &Value, cx: &mut Context<Self>) {
        use super::tasks::Change;
        match self.tasks.update(u) {
            Change::TurnStarted => {
                self.wake(cx);
                self.stamp_cause(cx);
            }
            Change::Cause => self.stamp_cause(cx),
            Change::TurnEnded if self.auto_turn && !self.prompt_running() => self.end_auto_turn(cx),
            Change::Work => {
                self.meta_changed(cx);
                cx.emit(ThreadEvent::SubagentsChanged { spawned: None });
                if self.tasks.running() == 0 {
                    self._linger = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(super::tasks::QUIET).await;
                        let _ = this.update(cx, |_, cx| {
                            cx.emit(ThreadEvent::SubagentsChanged { spawned: None })
                        });
                    }));
                }
            }
            Change::TurnEnded | Change::Nothing => {}
        }
    }

    /// Puts what woke the agent on the turn it takes by itself, which output
    /// may have opened before the agent said.
    fn stamp_cause(&mut self, cx: &mut Context<Self>) {
        let (Some(ix), Some(new)) = (self.auto_entry, self.tasks.turn_cause()) else {
            return;
        };
        let new = new.to_string();
        if let Some(Entry::AutoTurn { cause, .. }) = self.entries.get_mut(ix).map(Arc::make_mut)
            && cause.as_ref() != Some(&new)
        {
            *cause = Some(new);
            self.entries_changed(ix, cx);
        }
    }

    /// The work held past the turn is done with no turn after it: say so once.
    pub(super) fn settle_if_done(&mut self, cx: &mut Context<Self>) {
        // An agent that exited, or a replay, ends nothing.
        if self.parent.is_none()
            && self.conn.is_some()
            && !self.replaying
            && !self.prompting
            && !self.is_busy()
            && !self.in_background()
        {
            cx.emit(ThreadEvent::Settled);
        }
    }

    fn end_auto_turn(&mut self, cx: &mut Context<Self>) {
        self.auto_turn = false;
        self._quiet = None;
        self.cancel_secrets(super::secret::Why::TurnEnded, cx);
        self.set_retry(None, cx);
        let elapsed = self
            .turn_started
            .take()
            .map(|t| t.elapsed().as_millis() as u64);
        self.log_turn_usage(elapsed, cx);
        self.close_auto_entry(elapsed, cx);
        let status = self.resting_status();
        self.set_status(status, cx);
        self.meta_changed(cx);
        cx.emit(ThreadEvent::Finished {
            stop_reason: "end_turn".into(),
        });
        self.drain_queue(cx);
    }

    /// Stamps the turn the agent took by itself with how long it took and
    /// what it used, or drops its entry if the turn left nothing.
    fn close_auto_entry(&mut self, elapsed: Option<u64>, cx: &mut Context<Self>) {
        let Some(ix) = self.auto_entry.take() else {
            return;
        };
        let used = self.usage.total_tokens().saturating_sub(self.turn_tokens);
        if close_auto_turn(&mut self.entries, ix, elapsed, used) {
            self.entries_changed(ix, cx);
        }
    }

    /// What the session is doing once nothing waits for the user.
    pub(super) fn resting_status(&self) -> ThreadStatus {
        let asking = !self.permissions.is_empty()
            || !self.native.questions.is_empty()
            || self.pending_secret().is_some();
        let working = (self.backend == Backend::Native && !self.rests_after_ask())
            || self.prompt_running()
            || self.auto_turn
            || self.cancelling
            || self.native.compacting;
        if asking {
            ThreadStatus::NeedsInput
        } else if working {
            ThreadStatus::Working
        } else {
            ThreadStatus::Idle
        }
    }

    /// What an unanswered permission request gets when the turn goes away.
    fn permission_cancelled(&self) -> Value {
        match self.backend {
            Backend::Acp => json!({"outcome": {"outcome": "cancelled"}}),
            Backend::Native => json!({"selectedOption": "cancel"}),
        }
    }

    /// Stamps the turn's duration on its prompt and drops requests nobody
    /// answered, but those of subagents still running and those about an
    /// automation.
    fn settle_turn(&mut self, cx: &mut Context<Self>) {
        self.stamp_turn(cx);
        let reply = self.permission_cancelled();
        let asks = std::mem::take(&mut self.permissions);
        let running = |p: &PermissionRequest| {
            p.session
                .as_deref()
                .and_then(|s| self.subagent(s))
                .is_some_and(|s| s.state.is_running())
        };
        // A command can wait longer than the agent waits for it.
        let stays = |p: &PermissionRequest| p.automation.is_some() || running(p);
        let (keep, gone): (Vec<_>, Vec<_>) = asks.into_iter().partition(stays);
        self.permissions = keep.into();
        for req in gone {
            self.reply_to(&req, &reply, cx);
            self.forget_in_child(&req, cx);
        }
        self.drop_questions(true, cx);
    }

    /// Stamps the turn's duration and usage on its prompt.
    fn stamp_turn(&mut self, cx: &mut Context<Self>) {
        self.set_retry(None, cx);
        self.stuck = None;
        let from = self.current_turn().unwrap_or(0);
        if let Some(url) = self
            .entries
            .get(from..)
            .and_then(|e| e.iter().rev().find_map(|e| pr_in_entry(e)))
            && self.meta.pr.as_deref() != Some(url.as_str())
        {
            self.meta.pr = Some(url);
            self.meta_changed(cx);
        }
        let elapsed = self
            .turn_started
            .take()
            .map(|t| t.elapsed().as_millis() as u64);
        self.log_turn_usage(elapsed, cx);
        // Droid ends the turns it takes by itself like a prompted one.
        if self.auto_entry.is_some() {
            return self.close_auto_entry(elapsed, cx);
        }
        let used = self.usage.total_tokens().saturating_sub(self.turn_tokens);
        if let Some(ix) = self.turn_user
            && let Some(Entry::User {
                elapsed_ms, tokens, ..
            }) = self.entries.get_mut(ix).map(Arc::make_mut)
        {
            *elapsed_ms = elapsed;
            if used > 0 {
                *tokens = Some(used);
            }
            self.entries_changed(ix, cx);
        }
        self.diff_shell_changes(cx);
    }

    /// What a checkpoint of this session's open turn says. None when
    /// checkpoints are turned off: the turn's files are then written and not
    /// kept.
    fn checkpoint_meta(&self, kind: checkpoint::Kind) -> Option<checkpoint::Meta> {
        if !crate::settings::checkpoints() {
            return None;
        }
        // Turns are counted by their prompts, the open one included.
        let through = self.turn_user.map_or(self.entries.len(), |ix| ix + 1);
        let turn = self
            .entries
            .iter()
            .take(through)
            .filter(|e| matches!(&***e, Entry::User { .. }))
            .count()
            .max(1);
        Some(checkpoint::Meta::turn(
            kind,
            self.arakun_id.clone(),
            u32::try_from(turn).unwrap_or(u32::MAX),
        ))
    }

    /// Once a turn settles, takes its end checkpoint, and after a turn that
    /// ran shell commands compares the checkout with how it was when the turn
    /// started.
    fn diff_shell_changes(&mut self, cx: &mut Context<Self>) {
        let Some(start) = self.turn_tree.take() else {
            return;
        };
        let Some(ix) = self.turn_user else {
            return;
        };
        let ran_shell = self
            .entries
            .get(ix + 1..)
            .unwrap_or(&[])
            .iter()
            .any(|e| matches!(&**e, Entry::Tool(t) if t.kind == "execute"));
        let meta = self.checkpoint_meta(checkpoint::Kind::TurnEnd);
        let who = history::Who {
            session: self.arakun_id.clone(),
            turn: meta.as_ref().and_then(|m| m.turn),
            agent: Some(self.kind().id().to_string()),
            model: self.models().map(|(current, _)| current),
        };
        let cwd = self.cwd.clone();
        if !ran_shell {
            // Nothing to show: the edit tools reported their own diffs.
            if meta.is_some() {
                cx.background_spawn(crate::guard::task(async move {
                    if let Some(before) = start.await {
                        turn_end(&cwd, &before, meta, who);
                    }
                }))
                .detach();
            }
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            let Some(before) = start.await else {
                return;
            };
            let changes = cx
                .background_spawn(crate::guard::task(async move {
                    turn_end(&cwd, &before, meta, who)
                        .map(|after| shell_diff::changes(&before.files, &after))
                        .unwrap_or_default()
                }))
                .await;
            let _ = this.update(cx, |t, cx| t.set_shell_changes(ix, changes, cx));
        });
        self.shell_pending = Some(task.shared());
    }

    fn set_shell_changes(
        &mut self,
        ix: usize,
        mut changes: Vec<ShellChange>,
        cx: &mut Context<Self>,
    ) {
        let Some(after) = self.entries.get(ix + 1..) else {
            return;
        };
        let turn = &after[..after
            .iter()
            .position(|e| matches!(&**e, Entry::User { .. }))
            .unwrap_or(after.len())];
        // What the edit tools changed already shows with their own diffs.
        let edited: Vec<PathBuf> = turn
            .iter()
            .filter_map(|e| match &**e {
                Entry::Tool(t) => Some(t.content.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|c| match c {
                ToolContent::Diff { path, .. } => Some(if path.is_relative() {
                    self.cwd.join(path)
                } else {
                    path.clone()
                }),
                _ => None,
            })
            .collect();
        changes.retain(|c| !edited.contains(&c.path));
        if changes.is_empty() {
            return;
        }
        let Some(Entry::User { shell_changes, .. }) = self.entries.get_mut(ix).map(Arc::make_mut)
        else {
            return;
        };
        *shell_changes = changes;
        self.entries_changed(ix, cx);
        cx.emit(ThreadEvent::ShellChanges);
    }

    /// Resolves once the last settled turn's shell changes are in.
    pub fn shell_pending(&self) -> Option<Shared<Task<()>>> {
        self.shell_pending.clone()
    }

    /// Adds what an ACP prompt response says the turn used. Claude's adapter
    /// lists the turn by model in `_meta.quota.model_usage`, subagents and
    /// compaction included, which the flat `usage` leaves out.
    fn add_turn_tokens(&mut self, v: &Value) {
        if let Some(tools) = v["_meta"]["arakun"]["tools"].as_object() {
            for (k, u) in tools {
                if let Ok(u) = serde_json::from_value::<ledger::ToolUse>(u.clone()) {
                    self.turn_tools.entry(k.clone()).or_default().add(u);
                }
            }
        }
        let rows: Vec<&Value> = v["_meta"]["quota"]["model_usage"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| &r["token_count"])
                    .filter(|t| t.is_object())
                    .collect()
            })
            .unwrap_or_default();
        let n = |t: &Value, k: &str| t[k].as_u64().unwrap_or(0);
        if !rows.is_empty() {
            for t in rows {
                self.usage.input_tokens += n(t, "inputTokens");
                self.usage.output_tokens += n(t, "outputTokens");
                self.usage.cache_read_tokens += n(t, "cachedInputTokens");
                self.usage.cache_write_tokens += n(t, "cachedWriteTokens");
            }
            return;
        }
        let u = &v["usage"];
        if u.is_object() {
            self.usage.input_tokens += n(u, "inputTokens");
            self.usage.output_tokens += n(u, "outputTokens");
            self.usage.cache_read_tokens += n(u, "cachedReadTokens");
            self.usage.cache_write_tokens += n(u, "cachedWriteTokens");
            self.usage.thinking_tokens += n(u, "thoughtTokens");
        }
    }

    /// The session's cost from the running total Claude Code just reported.
    /// A resumed session's total goes on from the saved one (newer Claude
    /// Code), or starts over at zero, as it also does after a /clear.
    fn session_cost(&mut self, reported: f64) -> f64 {
        const EPS: f64 = 1e-9;
        match self.cost_seen {
            None => {
                let saved = self.usage.cost.as_ref().map_or(0., |c| c.0);
                self.cost_base = if reported + EPS >= saved { 0. } else { saved };
            }
            Some(prev) if reported + EPS < prev => self.cost_base += prev,
            Some(_) => {}
        }
        self.cost_seen = Some(reported);
        self.cost_base + reported
    }

    /// Appends what the settled turn used to the usage log.
    fn log_turn_usage(&mut self, elapsed_ms: Option<u64>, cx: &mut Context<Self>) {
        self.last_turn_ms = elapsed_ms;
        let (now, before) = (&self.usage, &self.turn_usage);
        let model = match self.backend {
            Backend::Native => self.native.settings.as_ref().map(|s| s.model_id.clone()),
            Backend::Acp => now.model.clone(),
        };
        let turn = ledger::Turn {
            at: unix_now(),
            agent: self.kind,
            session: self.session_id.clone().unwrap_or_default(),
            cwd: self.cwd.clone(),
            model,
            input: now.input_tokens.saturating_sub(before.input_tokens),
            output: now.output_tokens.saturating_sub(before.output_tokens),
            cache_read: now
                .cache_read_tokens
                .saturating_sub(before.cache_read_tokens),
            cache_write: now
                .cache_write_tokens
                .saturating_sub(before.cache_write_tokens),
            cost: match (&now.cost, &before.cost) {
                (Some(a), Some(b)) => (a.0 - b.0).max(0.),
                (Some(a), None) => a.0,
                _ => 0.,
            },
            cost_estimate: now.cost_estimate,
            credits: now
                .credits
                .unwrap_or(0)
                .saturating_sub(before.credits.unwrap_or(0)),
            ms: elapsed_ms.unwrap_or(0),
            tools: std::mem::take(&mut self.turn_tools),
        };
        self.turn_usage = self.usage.clone();
        if turn.is_empty() {
            return;
        }
        self.usage.replied_at = Some(turn.at);
        cx.background_spawn(crate::guard::task(async move {
            if let Err(e) = ledger::append(&turn) {
                eprintln!("arakun: could not log usage: {e}");
            }
        }))
        .detach();
    }
    fn finish_turn(&mut self, result: Result<Value, RpcError>, cx: &mut Context<Self>) {
        // Usage first, so the settled turn is stamped with what it used.
        if let Ok(v) = result.as_ref() {
            self.add_turn_tokens(v);
        }
        self.settle_turn(cx);
        #[cfg(feature = "bots")]
        self.note_learned();
        self.tool_started.clear();
        let cancelled = std::mem::take(&mut self.cancelling);
        let stopped = match &result {
            Ok(v) => v["stopReason"].as_str() == Some("cancelled"),
            Err(e) => cancelled && e.code != RpcError::DISCONNECTED,
        };
        if stopped {
            self.stop_task_subagents(cx);
        }
        // When the usage limit that ended the turn resets.
        let mut limit_reset = None;
        let stop_reason = match result {
            Ok(v) => {
                // Claude's adapter puts a turn's terminal failure (usage limit, API
                // error) on the prompt response, not in an update, and leaves the
                // error text out of the transcript.
                let failure = &v["_meta"]["jetbrains"]["air"]["sessionFailure"];
                if failure.is_object() {
                    limit_reset = limit_wait::failure_reset(failure, self.rejected_reset());
                    self.session_failure(failure, cx);
                }
                let stop = str_of(&v, "stopReason").unwrap_or_else(|| "end_turn".into());
                match stop.as_str() {
                    "cancelled" => self.notice("Stopped", false, cx),
                    "refusal" => self.notice(t!("agent-thread-refused").to_string(), true, cx),
                    "max_tokens" => {
                        self.notice(t!("agent-thread-token-limit").to_string(), true, cx)
                    }
                    "max_turn_requests" => {
                        self.notice(t!("agent-thread-too-many-requests").to_string(), true, cx)
                    }
                    _ => {}
                }
                #[cfg(feature = "bots")]
                if std::mem::take(&mut self.bot_first_run)
                    && stop == "end_turn"
                    && !failure.is_object()
                {
                    crate::bots::session::mark_greeted(&crate::bots::store::root(), &self.cwd);
                }
                self.set_status(ThreadStatus::Idle, cx);
                stop
            }
            Err(e) if cancelled && e.code != RpcError::DISCONNECTED => {
                self.notice("Stopped", false, cx);
                self.set_status(ThreadStatus::Idle, cx);
                "cancelled".into()
            }
            Err(e) => {
                limit_reset = limit_wait::error_reset(&e);
                let (at, msg) = if e.code == RpcError::DISCONNECTED {
                    let msg = t!("agent-thread-stopped-responding", agent = self.kind.label())
                        .to_string();
                    (FailedAt::Disconnected, msg)
                } else {
                    (
                        FailedAt::Turn(e.code),
                        self.describe_error(&e, &t!("agent-thread-turn-failed")),
                    )
                };
                self.fail(at, msg, cx);
                "error".into()
            }
        };
        let after_limit = limit_reset
            .filter(|_| !cancelled)
            .map(|at| limit_wait::next(at, unix_now(), self.limit_continues));
        if let Some(failure) = self.failure.take()
            && self.status == ThreadStatus::Idle
        {
            // The wait's notice gives the time, in the app's format.
            let failure = match after_limit {
                Some(limit_wait::Next::Wait { .. }) => limit_wait::without_reset_time(&failure),
                _ => failure,
            };
            self.notice(failure, true, cx);
        }
        if let Some(next) = after_limit {
            self.wait_for_limit(next, cx);
        }
        // A subagent still running may still be asking.
        if self.status == ThreadStatus::Idle && !self.permissions.is_empty() {
            self.set_status(ThreadStatus::NeedsInput, cx);
        }
        // No tool call waits on a card after its turn.
        self.cancel_secrets(super::secret::Why::TurnEnded, cx);
        cx.emit(ThreadEvent::Finished { stop_reason });
        if self.status == ThreadStatus::Idle {
            self.drain_queue(cx);
        }
    }

    /// Queues a prompt that isn't the user's when the agent can't take it now,
    /// added to the queued one `joins` picks so it reads both in one turn. Unlike
    /// [`Self::send`] it leaves an open question and the wait for a usage limit
    /// alone, and it waits, paused, in a session the user stopped. False when
    /// it can go now, or a server keeps the queue.
    pub fn queue_if_busy(
        &mut self,
        text: &str,
        joins: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.remote {
            return false;
        }
        let busy = self.queue_paused
            || self.on_hold
            || self.limit_due.is_some()
            || matches!(
                self.status,
                ThreadStatus::Working | ThreadStatus::NeedsInput
            );
        match self.queue.iter_mut().find(|q| joins(q)) {
            Some(waiting) => *waiting = format!("{waiting}\n\n{text}"),
            None if busy => self.queue.push(text.into()),
            None => return false,
        }
        self.queue_paused |= self.on_hold;
        self.meta_changed(cx);
        true
    }

    fn drain_queue(&mut self, cx: &mut Context<Self>) {
        // A prompt sent before the limit resets would only hit it again.
        if self.status != ThreadStatus::Idle || self.applying_config || self.limit_due.is_some() {
            return;
        }
        if let Some(prompt) = self.rethink.take() {
            return self.start_turn(prompt, true, cx);
        }
        if self.send_opening(cx) {
            return;
        }
        let Some(next) = take_next(&mut self.queue, &mut self.urgent, self.queue_paused) else {
            return;
        };
        self.meta_changed(cx);
        self.start_turn(next, true, cx);
    }

    /// Stops the running turn (`session/cancel`), and the subagents running in
    /// the background with it. Queued prompts wait until resumed, those sent
    /// now too: they stay in the queue. With none queued, what other sessions
    /// send from then on waits the same way ([`Self::hold`]). With no turn
    /// running, the queue goes on.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.remote {
            cx.emit(ThreadEvent::Remote(RemoteAction::Cancel));
            return;
        }
        // First: with its turn over, a session may wait on nothing else.
        self.cancel_automation_asks(super::secret::Why::Stopped, cx);
        self.urgent = 0;
        self.drop_limit_wait(cx);
        let stopping = self.is_busy() || self.in_background();
        if pauses_on_cancel(stopping, self.queue.len()) {
            self.queue_paused = true;
            self.meta_changed(cx);
        }
        if holds_on_cancel(stopping, self.queue.len(), self.rethink.is_some()) {
            self.hold(cx);
        }
        if !stopping {
            return;
        }
        let (Some(conn), Some(id)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        match self.backend {
            Backend::Acp => conn.notify("session/cancel", json!({"sessionId": id})),
            Backend::Native => self.native_cancel(&conn, cx),
        }
        let reply = self.permission_cancelled();
        for req in std::mem::take(&mut self.permissions) {
            self.reply_to(&req, &reply, cx);
            self.forget_in_child(&req, cx);
        }
        // ACP asks the client to answer what it still waits on once it cancels;
        // an AskUserQuestion form left open would hold the turn.
        self.drop_questions(false, cx);
        self.cancel_secrets(super::secret::Why::Stopped, cx);
        if self.auto_turn && !self.prompting {
            // No response ends a turn the agent took by itself.
            self.notice("Stopped", false, cx);
            self.end_auto_turn(cx);
        } else if self.prompting || (self.backend == Backend::Native && self.is_busy()) {
            // A held prompt too: it answers once the subagents stopped.
            self.cancelling = true;
            self.set_status(ThreadStatus::Working, cx);
        }
        cx.notify();
    }

    /// Has what other sessions send wait in the queue, paused, until the user
    /// writes to this one or resumes its queue: they stopped it, or the swarm
    /// it leads. The queue's own pause does that once prompts wait in it.
    pub fn hold(&mut self, cx: &mut Context<Self>) {
        if self.remote {
            return;
        }
        if self.queue.is_empty() {
            self.on_hold = true;
        } else {
            self.queue_paused = true;
        }
        self.meta_changed(cx);
    }

    /// Interrupts the running turn and sends this queued prompt as soon as it stopped,
    /// after any sent now before it. It stays in the queue until then, so an error or a
    /// restart in between does not lose it. The rest of the queue carries on after it,
    /// unless it was paused already.
    pub fn send_now(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.queue.len() {
            return;
        }
        if ix >= self.urgent {
            let prompt = self.queue.remove(ix);
            put_next(&mut self.queue, &mut self.urgent, prompt);
            self.meta_changed(cx);
        }
        self.stop_for_urgent(cx);
    }

    /// Like `send`, but a running turn is stopped first instead of the prompt
    /// waiting in the queue behind it.
    pub fn interrupt_with(&mut self, prompt: String, cx: &mut Context<Self>) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        // The server holds the queue and the turn: it stops one for the other.
        if self.remote {
            cx.emit(ThreadEvent::Remote(RemoteAction::Send {
                text: prompt,
                now: true,
            }));
            return;
        }
        let prompt = self.take_prompt_notes(prompt);
        if prompt.is_empty() {
            return;
        }
        if !self.is_busy() {
            return self.send(prompt, cx);
        }
        put_next(&mut self.queue, &mut self.urgent, prompt);
        self.meta_changed(cx);
        self.stop_for_urgent(cx);
    }

    /// Stops the running turn for the prompts sent now, or sends them if none runs.
    fn stop_for_urgent(&mut self, cx: &mut Context<Self>) {
        self.user_took_over();
        if self.cancelling && self.is_busy() {
            // Already stopping: these go once it stopped.
        } else if self.is_busy() {
            let (paused, urgent) = (self.queue_paused, self.urgent);
            self.cancel(cx);
            // `cancel` pauses the queue and forgets what goes now, as Esc should.
            (self.queue_paused, self.urgent) = (paused, urgent);
            // A turn the agent took by itself stops at once.
            if !self.is_busy() {
                self.drain_queue(cx);
            }
        } else if matches!(self.status, ThreadStatus::Error(_)) && self.conn.is_none() {
            self.connect(cx);
        } else if matches!(self.status, ThreadStatus::Error(_)) && self.ready() {
            // After a failed turn the queue waits, but a prompt sent now goes, as `send` would.
            if let Some(next) = take_next(&mut self.queue, &mut self.urgent, true) {
                self.meta_changed(cx);
                self.start_turn(next, true, cx);
            }
        } else {
            self.drain_queue(cx);
        }
        cx.notify();
    }

    /// Sends the queued prompt `text` now, or drops it. `index` is where it was
    /// seen: on a server the queue may have moved since, so one moved is looked
    /// for by its text, and one that went already is left alone.
    pub fn unqueue(&mut self, index: usize, text: &str, now: bool, cx: &mut Context<Self>) {
        if self.remote {
            cx.emit(ThreadEvent::Remote(RemoteAction::Unqueue {
                index,
                text: text.to_string(),
                now,
            }));
            return;
        }
        let Some(ix) = queued_at(&self.queue, index, text) else {
            return;
        };
        if now {
            self.send_now(ix, cx);
        } else {
            self.remove_queued(ix, cx);
        }
    }

    pub fn remove_queued(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.queue.len() {
            self.queue.remove(ix);
            if ix < self.urgent {
                self.urgent -= 1;
            }
            if self.queue.is_empty() {
                self.queue_paused = false;
            }
            self.meta_changed(cx);
        }
    }

    /// What the running turn keeps repeating, if it seems to go in circles.
    pub fn stuck(&self) -> Option<&Stuck> {
        self.stuck
            .as_ref()
            .filter(|_| self.is_busy() && !self.cancelling)
    }

    /// Stops a turn that goes in circles and, once it stopped, asks the agent to step back.
    pub fn rethink(&mut self, cx: &mut Context<Self>) {
        let Some(stuck) = self.stuck.take() else {
            return;
        };
        self.rethink = Some(stuck.prompt());
        if self.is_busy() {
            self.cancel(cx);
        } else {
            self.drain_queue(cx);
        }
    }

    /// Leaves the turn alone and stops pointing out this pattern until the next prompt.
    pub fn keep_going(&mut self, cx: &mut Context<Self>) {
        if let Some(stuck) = self.stuck.take() {
            self.stuck_dismissed.push(stuck.key);
            cx.notify();
        }
    }

    /// When the turn a usage limit ended continues by itself (unix seconds).
    pub fn limit_due(&self) -> Option<u64> {
        self.limit_due
    }

    /// The reset of the plan window the turn's `rate_limit_event` rejected.
    fn rejected_reset(&self) -> Option<u64> {
        self.usage
            .limit
            .as_ref()
            .filter(|l| l.status == LimitStatus::Rejected)
            .and_then(|l| l.resets_at)
    }

    /// The usage limit ended the turn: unless `next` says otherwise, the turn
    /// continues once it resets, and the chat says so, since it spends the
    /// plan's usage while nobody watches.
    fn wait_for_limit(&mut self, next: limit_wait::Next, cx: &mut Context<Self>) {
        let due = match next {
            limit_wait::Next::Wait { due } => due,
            limit_wait::Next::TooMany => {
                let text = t!(
                    "agent-thread-limit-stopped-continuing",
                    count = limit_wait::MAX_CONTINUES
                );
                self.notice(text.to_string(), false, cx);
                return;
            }
            // The failure's own notice says when it resets.
            limit_wait::Next::TooFar => return,
        };
        self.limit_due = Some(due);
        let time = crate::when::clock(due);
        let text = t!(
            "agent-thread-limit-waiting",
            agent = self.kind.label(),
            time = time
        );
        self.notice(text.to_string(), false, cx);
        self._limit_wait = Some(cx.spawn(async move |this, cx| {
            while let Some(wait) = limit_wait::sleep(due, unix_now()) {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |t, cx| t.continue_after_limit(false, cx));
        }));
        self.meta_changed(cx);
    }

    /// Continues the turn the usage limit ended: once the limit reset, or
    /// `now` when the user asks, which does not count toward the
    /// continuations in a row.
    pub fn continue_after_limit(&mut self, now: bool, cx: &mut Context<Self>) {
        if !self.stop_limit_wait() {
            return;
        }
        self.meta_changed(cx);
        if !now {
            self.limit_continues += 1;
        }
        let text = t!("agent-thread-limit-continuing", agent = self.kind.label());
        self.notice(text.to_string(), false, cx);
        let prompt = limit_wait::PROMPT.to_string();
        let free = matches!(self.status, ThreadStatus::Idle | ThreadStatus::Error(_));
        if free && self.ready() {
            // A turn of its own, so the notices above stay in sight and what it
            // spends is counted apart.
            return self.start_turn(prompt, true, cx);
        }
        // A turn the agent took by itself, or a restart, is under way: the
        // prompt goes once that is over.
        self.rethink = Some(prompt);
        if matches!(self.status, ThreadStatus::Error(_)) && self.conn.is_none() {
            self.connect(cx);
        }
    }

    /// The turn the usage limit ended stays stopped. The queue waits too,
    /// paused, for the user to send it.
    pub fn dont_continue(&mut self, cx: &mut Context<Self>) {
        self.drop_limit_wait(cx);
    }

    /// The turn the usage limit ended will not continue (Don't continue, Stop,
    /// a rewind): the queue stays paused, and what waited for the turn's end
    /// hears it ended.
    pub(super) fn drop_limit_wait(&mut self, cx: &mut Context<Self>) {
        if !self.stop_limit_wait() {
            return;
        }
        if !self.queue.is_empty() {
            self.queue_paused = true;
        }
        cx.emit(ThreadEvent::LimitWaitDropped);
        self.meta_changed(cx);
    }

    /// The user sends a prompt themselves: it goes instead of the
    /// continuation, and later turns may continue by themselves again.
    fn user_took_over(&mut self) {
        self.stop_limit_wait();
        self.limit_continues = 0;
    }

    /// Ends the wait for the usage limit, and drops a continuation held for a
    /// turn the agent took by itself; whether either was there.
    fn stop_limit_wait(&mut self) -> bool {
        self._limit_wait = None;
        let held = self.rethink.as_deref() == Some(limit_wait::PROMPT);
        if held {
            self.rethink = None;
        }
        self.limit_due.take().is_some() || held
    }

    pub fn check_offer(&self) -> Option<&str> {
        self.check_offer.as_deref()
    }

    pub fn check_offered(&self) -> bool {
        self.check_offered
    }

    /// The sandbox the agent runs in, so what runs for it can run there too.
    pub fn sandbox(&self) -> Option<Arc<super::sandbox::Session>> {
        self.sandbox.clone()
    }

    /// Whether this session's agent runs now, and outside a sandbox. One that
    /// has not started yet starts as its folder's project says then.
    pub fn runs_unsandboxed(&self) -> bool {
        self.conn.is_some() && self.sandbox.is_none()
    }

    /// Offers `command` as the project's check, once per session.
    pub fn offer_check(&mut self, command: String, cx: &mut Context<Self>) {
        if self.check_offered {
            return;
        }
        self.check_offered = true;
        self.check_offer = Some(command);
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    pub fn answer_check_offer(&mut self, answer: CheckAnswer, cx: &mut Context<Self>) {
        if let Some(command) = self.check_offer.take() {
            cx.emit(ThreadEvent::CheckOffer { command, answer });
            cx.notify();
        }
    }

    /// The pull request arakun offers to watch, while the offer stands.
    pub fn watch_offer(&self) -> Option<&str> {
        self.watch_offer.as_deref()
    }

    /// Offers to watch the pull request at `url`; a newer one replaces it.
    pub fn offer_watch(&mut self, url: String, cx: &mut Context<Self>) {
        self.watch_offer = Some(url);
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    /// Takes the offer away without an answer: the watch was set elsewhere.
    pub fn drop_watch_offer(&mut self, cx: &mut Context<Self>) {
        if self.watch_offer.take().is_some() {
            cx.notify();
        }
    }

    pub fn answer_watch_offer(&mut self, watch: bool, cx: &mut Context<Self>) {
        if let Some(url) = self.watch_offer.take() {
            cx.emit(ThreadEvent::WatchOffer { url, watch });
            cx.notify();
        }
    }

    pub fn resume_queue(&mut self, cx: &mut Context<Self>) {
        if self.remote {
            cx.emit(ThreadEvent::Remote(RemoteAction::ResumeQueue));
            return;
        }
        self.queue_paused = false;
        self.on_hold = false;
        self.meta_changed(cx);
        self.drain_queue(cx);
    }

    // ---- permissions -----------------------------------------------------

    pub fn respond_permission(&mut self, option_id: &str, cx: &mut Context<Self>) {
        let Some(req) = self.permissions.pop_front() else {
            return;
        };
        if self.remote {
            cx.emit(ThreadEvent::Remote(RemoteAction::Permission {
                option: option_id.into(),
                call: req.tool_call_id,
            }));
            cx.notify();
            return;
        }
        let option_id = self.secret_answer(&req, option_id, cx);
        let reply = match self.backend {
            Backend::Acp => json!({"outcome": {"outcome": "selected", "optionId": option_id}}),
            Backend::Native => json!({"selectedOption": option_id}),
        };
        self.answer(req, reply, cx);
    }

    /// What the user's answer to a secret file's card means: "for this
    /// session" lets the agent read secret files from now on and answers the
    /// agent's own allow option, and an allowed tool call may read its file
    /// through `fs/read_text_file` without a second card. The option to send.
    fn secret_answer(
        &mut self,
        req: &PermissionRequest,
        option_id: &str,
        cx: &mut Context<Self>,
    ) -> String {
        let Some(secret) = req.secret.clone() else {
            return option_id.to_string();
        };
        let session = option_id == super::secret_reads::SESSION;
        let option_id = if session {
            let theirs: Vec<PermissionOption> = req
                .options
                .iter()
                .filter(|o| o.id != super::secret_reads::SESSION)
                .cloned()
                .collect();
            allow_option(&theirs)
                .map(|o| o.id.clone())
                .unwrap_or_default()
        } else {
            option_id.to_string()
        };
        let allowed = session
            || req
                .options
                .iter()
                .any(|o| o.id == option_id && o.is_allow());
        if !allowed || req.fs_read.is_some() && !session {
            return option_id;
        }
        let path = confine(&self.cwd, &secret).ok();
        let mark = move |t: &mut Thread| {
            t.secrets_allowed |= session;
            t.secret_reads_allowed.extend(path);
        };
        // Requests come to the root thread, which keeps the answer.
        match self.parent.clone() {
            Some(parent) => cx.defer(move |cx| {
                let _ = parent.update(cx, |p, _| mark(p));
            }),
            None => mark(self),
        }
        option_id
    }

    /// Sends the answer to a permission request. A subagent's thread holds a
    /// copy of what its session asks the parent; either answers it, and the
    /// other drops its copy.
    fn answer(&mut self, req: PermissionRequest, reply: Value, cx: &mut Context<Self>) {
        match self.parent.clone() {
            Some(parent) => {
                let id = req.rpc_id.clone();
                cx.defer(move |cx| {
                    let _ = parent.update(cx, |p, cx| p.answer_for_child(&id, reply, cx));
                });
            }
            None => {
                self.reply_to(&req, &reply, cx);
                self.forget_in_child(&req, cx);
            }
        }
        self.after_input(&req.tool_call_id, cx);
    }

    /// The user answered a subagent's request in the subagent's own view.
    fn answer_for_child(&mut self, rpc_id: &Value, reply: Value, cx: &mut Context<Self>) {
        let Some(at) = self.permissions.iter().position(|p| &p.rpc_id == rpc_id) else {
            return;
        };
        let Some(req) = self.permissions.remove(at) else {
            return;
        };
        self.reply_to(&req, &reply, cx);
        self.after_input(&req.tool_call_id, cx);
    }

    /// Drops the subagent's copy of a request answered here.
    fn forget_in_child(&mut self, req: &PermissionRequest, cx: &mut Context<Self>) {
        let Some(child) = req
            .session
            .as_deref()
            .and_then(|s| self.subagent(s))
            .map(|s| s.thread.clone())
        else {
            return;
        };
        let id = req.rpc_id.clone();
        child.update(cx, |c, cx| {
            if let Some(at) = c.permissions.iter().position(|p| p.rpc_id == id)
                && let Some(req) = c.permissions.remove(at)
            {
                c.after_input(&req.tool_call_id, cx);
            }
        });
    }

    /// Picks the agent's first allow option (normally "allow once").
    pub fn allow_permission(&mut self, cx: &mut Context<Self>) {
        let id = self
            .pending_permission()
            .and_then(|p| allow_option(&p.options))
            .map(|o| o.id.clone());
        if let Some(id) = id {
            self.respond_permission(&id, cx);
        }
    }

    /// The Arakun session this thread runs: the next agent process it
    /// starts gets it as [`super::SESSION_VAR`], so `arakun agent new` run
    /// from it can say which session opened the new one.
    pub fn set_arakun_id(&mut self, id: &str) {
        self.arakun_id = Some(id.to_string());
    }

    /// Whether the next agent process goes without the tools a worker rarely
    /// needs. The same on every start, or the agent's prompt cache is lost.
    pub fn set_lean(&mut self, on: bool) {
        self.lean = on;
    }

    /// Whether this session leads a swarm, as its saved state says. Set
    /// before the agent starts: Claude's next process is told how to lead in
    /// its system prompt.
    pub fn set_captain(&mut self, on: bool) {
        self.captain = on;
    }

    /// Turns leading a swarm on or off, and tells the agent with the next
    /// prompt.
    pub fn lead_swarm(&mut self, on: bool) {
        self.captain = on;
        let lead = captain_note(self.kind, &self.cwd);
        let stop = super::swarm::STOP_LEADING.to_string();
        let (told, unsaid) = if on { (lead, stop) } else { (stop, lead) };
        // A note no prompt took yet was never heard: taking it back is enough.
        if self.remove_note(&unsaid) {
            return;
        }
        // No process yet: Claude's next one reads it in its system prompt.
        if on && self.kind == AgentKind::Claude && self.conn.is_none() {
            return;
        }
        self.add_note(told);
    }

    /// Picks the agent's first reject option, or answers "cancelled" if it offered none.
    pub fn set_auto_allow(&mut self, on: bool) {
        self.auto_allow = on;
    }

    pub fn reject_permission(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.pending_permission() else {
            return;
        };
        match p
            .options
            .iter()
            .find(|o| !o.is_allow())
            .map(|o| o.id.clone())
        {
            Some(id) => self.respond_permission(&id, cx),
            None => {
                let req = self.permissions.pop_front().unwrap();
                let reply = self.permission_cancelled();
                self.answer(req, reply, cx);
            }
        }
    }

    /// Rejects the pending call but lets the turn go on, the agent told `why`.
    /// Only arakun's own agents (Workers AI) read that; others stop as on a reject.
    pub fn decline_permission(&mut self, why: &str, cx: &mut Context<Self>) {
        let id = self
            .pending_permission()
            .and_then(|p| p.options.iter().find(|o| !o.is_allow()))
            .map(|o| o.id.clone());
        let (Some(id), Backend::Acp) = (id, self.backend) else {
            return self.reject_permission(cx);
        };
        let req = self.permissions.pop_front().unwrap();
        let outcome = json!({"outcome": "selected", "optionId": id});
        self.answer(
            req,
            json!({"outcome": outcome, "_meta": {"arakun": {"continue": true, "why": why}}}),
            cx,
        );
    }

    // ---- modes and models ------------------------------------------------

    pub fn set_mode(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_setting(Setting::Mode, id, cx);
    }

    pub fn set_model(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_setting(Setting::Model, id, cx);
    }

    /// An ACP session's setting: a config option when the agent has one for it,
    /// else the older `session/set_mode` and `session/set_model`.
    fn acp_set_setting(&mut self, s: Setting, value: &str, cx: &mut Context<Self>) {
        if self.session_id.is_none() || self.applying_config {
            self.want_config.retain(|(w, _)| *w != s);
            self.want_config.push((s, value.to_string()));
            return;
        }
        if let Some(id) = acp_option(&self.config, s).map(|o| o.id.clone()) {
            return self.set_config(&id, value, cx);
        }
        let (slot, method, key) = match s {
            Setting::Mode => (self.modes.as_mut(), "session/set_mode", "modeId"),
            Setting::Model => (self.models.as_mut(), "session/set_model", "modelId"),
            _ => return,
        };
        if let Some((current, _)) = slot {
            *current = value.to_string();
            self.call(method, json!({ key: value }), cx);
            self.meta_changed(cx);
        }
    }

    /// Sends the settings that wait for the agent, one after another (a model
    /// change can change the efforts on offer), then lets the first prompt go.
    fn apply_wanted_config(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(session)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        if self.want_config.is_empty() || self.backend == Backend::Native {
            return;
        }
        self.applying_config = true;
        cx.spawn(async move |this, cx| {
            // Each stays in the list until the agent has it: a save meanwhile
            // still counts it, and one picked meanwhile goes last.
            let mut given = None;
            while let Ok(Some((s, value))) = this.update(cx, |t, _| {
                t.want_config.retain(|w| Some(w) != given.as_ref());
                t.want_config.first().cloned()
            }) {
                given = Some((s, value.clone()));
                let request = this.update(cx, |t, _| {
                    let (method, params) = if let Some(o) = acp_option(&t.config, s) {
                        // Claude's adapter also runs a model its list leaves out,
                        // so the one a resumed session was on goes out all the same.
                        let offered = o.options.iter().any(|c| c.id == value)
                            || (s == Setting::Model
                                && t.meta.settings.get(s.key()) == Some(&value));
                        if o.current == value || !offered {
                            return None;
                        }
                        (
                            "session/set_config_option",
                            json!({"configId": o.id, "value": value}),
                        )
                    } else {
                        let (list, method, key) = match s {
                            Setting::Mode => (&t.modes, "session/set_mode", "modeId"),
                            Setting::Model => (&t.models, "session/set_model", "modelId"),
                            _ => return None,
                        };
                        let (current, choices) = list.as_ref()?;
                        if *current == value || !choices.iter().any(|c| c.id == value) {
                            return None;
                        }
                        (method, json!({ key: value }))
                    };
                    let mut params = params;
                    params["sessionId"] = json!(session);
                    Some((method, value.clone(), conn.request(method, params)))
                });
                let Ok(Some((method, value, request))) = request else {
                    continue;
                };
                let result = request.await;
                // What is left goes to the next process.
                if matches!(&result, Err(e) if e.code == RpcError::DISCONNECTED) {
                    break;
                }
                let _ = this.update(cx, |t, cx| match result {
                    Ok(v) => {
                        t.apply_session_state(&v);
                        let slot = match s {
                            _ if acp_option(&t.config, s).is_some() => None,
                            Setting::Mode => t.modes.as_mut(),
                            Setting::Model => t.models.as_mut(),
                            _ => None,
                        };
                        if let Some((current, _)) = slot {
                            *current = value;
                        }
                        t.meta_changed(cx);
                    }
                    Err(e) => t.notice(format!("{method} failed: {e}"), true, cx),
                });
            }
            let _ = this.update(cx, |t, cx| {
                t.applying_config = false;
                t.meta_changed(cx);
                t.drain_queue(cx);
            });
        })
        .detach();
    }

    pub fn set_config(&mut self, config_id: &str, value: &str, cx: &mut Context<Self>) {
        if let Some(o) = self.config.iter_mut().find(|o| o.id == config_id) {
            o.current = value.to_string();
        }
        self.call(
            "session/set_config_option",
            json!({"configId": config_id, "value": value}),
            cx,
        );
        self.meta_changed(cx);
    }

    /// A session-scoped request whose result may carry fresh session state.
    fn call(&mut self, method: &'static str, mut params: Value, cx: &mut Context<Self>) {
        let (Some(conn), Some(id)) = (&self.conn, &self.session_id) else {
            return;
        };
        params["sessionId"] = json!(id);
        let request = conn.request(method, params);
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |t, cx| match result {
                Ok(v) => {
                    t.apply_session_state(&v);
                    t.meta_changed(cx);
                }
                Err(e) => t.notice(format!("{method} failed: {e}"), true, cx),
            });
        })
        .detach();
    }

    // ---- incoming --------------------------------------------------------

    fn incoming(&mut self, msg: Incoming, cx: &mut Context<Self>) {
        match msg {
            Incoming::Notification { method, params } if self.backend == Backend::Native => {
                self.native_notification(&method, &params, cx)
            }
            Incoming::Request { id, method, params } if self.backend == Backend::Native => {
                self.native_request(id, &method, params, cx)
            }
            Incoming::Notification { method, params } => match method.as_str() {
                "session/update" => match params["sessionId"].as_str() {
                    // Another session's: a subagent's, else not ours to show.
                    Some(id) if self.session_id.as_deref().is_some_and(|mine| mine != id) => {
                        self.child_update(id, &params["update"], cx)
                    }
                    _ => self.update(&params["update"], cx),
                },
                // Workers AI (arakun's own agent): a line for the transcript.
                "_arakun/notice" => {
                    let text = str_of(&params, "text").unwrap_or_default();
                    if !text.trim().is_empty() {
                        self.notice(text, params["error"].as_bool().unwrap_or(false), cx);
                    }
                }
                // The connection's status follows it, not only the hint.
                "_auth/status_update" => {
                    self.auth_hint = auth::status_update(self.kind, &params);
                }
                "quota/status_update" => self.acp_quota(params, cx),
                _ => {}
            },
            Incoming::Request { id, method, params } => self.request(id, &method, params, cx),
            Incoming::Closed {
                status,
                stderr_tail,
            } => {
                self.conn = None;
                self.lease = None;
                self.caller = None;
                self.permissions.clear();
                self.automation_asks.clear();
                self.native.questions.clear();
                self._prompt = None;
                self.turn_started = None;
                self.tool_started.clear();
                (self.prompting, self.held, self.auto_turn) = (false, false, false);
                self.auto_entry = None;
                self.tasks.clear();
                self._quiet = None;
                self._linger = None;
                self.stop_subagents(cx);
                let msg = self.exit_message(&status, &stderr_tail);
                self.fail(FailedAt::Exited(exit_code(&status)), msg, cx);
            }
        }
    }

    fn request(&mut self, id: Value, method: &str, params: Value, cx: &mut Context<Self>) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        match method {
            "session/request_permission" => {
                let tool = &params["toolCall"];
                let tool_call_id = str_of(tool, "toolCallId").unwrap_or_default();
                // A subagent's call is in its own transcript; the request shows in both.
                let child = self.asking_child(&params);
                let known = |t: &Thread| {
                    t.tool_index
                        .get(&tool_call_id)
                        .and_then(|&i| match &*t.entries[i] {
                            Entry::Tool(t) => Some(t.title.clone()),
                            _ => None,
                        })
                };
                let known_title = match &child {
                    Some((_, thread)) => {
                        if !tool_call_id.is_empty() && known(thread.read(cx)).is_none() {
                            thread.update(cx, |c, cx| c.upsert_tool(tool, cx));
                        }
                        known(thread.read(cx))
                    }
                    None => {
                        if !tool_call_id.is_empty() && !self.tool_index.contains_key(&tool_call_id)
                        {
                            self.upsert_tool(tool, cx);
                        }
                        known(self)
                    }
                };
                let title = str_of(tool, "title")
                    .or(known_title)
                    .unwrap_or_else(|| t!("agent-thread-run-a-tool").to_string());
                let options: Vec<PermissionOption> = params["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        Some(PermissionOption {
                            id: str_of(o, "optionId")?,
                            name: str_of(o, "name").unwrap_or_default(),
                            kind: str_of(o, "kind").unwrap_or_default(),
                        })
                    })
                    .collect();
                // Claude's ExitPlanMode carries the plan it asks to carry out.
                let plan = str_of(&tool["rawInput"], "plan")
                    .filter(|p| !p.trim().is_empty())
                    .map(|plan| SpecPlan {
                        title: String::new(),
                        plan,
                    });
                let secret = match &child {
                    Some((_, thread)) => thread.read(cx).tool_secret(&tool_call_id),
                    None => self.tool_secret(&tool_call_id),
                }
                .or_else(|| super::secret_reads::request_reads(tool));
                let mut options = options;
                let ask = super::secret_reads::Ask {
                    secret: secret.is_some(),
                    command: tool["rawInput"]["command"].is_string(),
                    auto_allow: self.auto_allow,
                    secrets_allowed: self.secrets_allowed,
                };
                if ask.offers_session() {
                    options.push(super::secret_reads::session_option());
                }
                // Nobody is there to answer: the tool call stays in the log as allowed.
                if ask.answers_itself()
                    && let Some(o) = allow_option(&options)
                {
                    conn.respond(
                        id,
                        json!({"outcome": {"outcome": "selected", "optionId": o.id}}),
                    );
                    if let Some(&ix) = self.tool_index.get(&tool_call_id) {
                        self.entries_changed(ix, cx);
                    }
                    return;
                }
                let req = PermissionRequest {
                    rpc_id: id,
                    tool_call_id: tool_call_id.clone(),
                    title,
                    options,
                    plan,
                    session: child.as_ref().map(|(id, _)| id.clone()),
                    secret,
                    keychain: None,
                    automation: None,
                    fs_read: None,
                };
                if let Some((_, thread)) = &child {
                    let copy = req.clone();
                    thread.update(cx, |c, cx| {
                        c.permissions.push_back(copy);
                        if let Some(&ix) = c.tool_index.get(&tool_call_id) {
                            c.entries_changed(ix, cx);
                        }
                        c.set_status(ThreadStatus::NeedsInput, cx);
                        cx.emit(ThreadEvent::NeedsPermission);
                    });
                }
                self.permissions.push_back(req);
                if let Some(&ix) = self.tool_index.get(&tool_call_id) {
                    self.entries_changed(ix, cx);
                }
                self.set_status(ThreadStatus::NeedsInput, cx);
                cx.emit(ThreadEvent::NeedsPermission);
                cx.notify();
            }
            "elicitation/create" => {
                let Some(mut req) = AskUserRequest::from_form(id.clone(), &params) else {
                    conn.respond(id, json!({"action": "decline"}));
                    return;
                };
                let tool_call_id = req.tool_call_id.clone();
                // A subagent's question shows in its own transcript too.
                if let Some((session, thread)) = self.asking_child(&params) {
                    req.session = Some(session);
                    let copy = req.clone();
                    thread.update(cx, |c, cx| {
                        c.native.questions.push_back(copy);
                        if let Some(&ix) = c.tool_index.get(&tool_call_id) {
                            c.entries_changed(ix, cx);
                        }
                        c.set_status(ThreadStatus::NeedsInput, cx);
                        cx.emit(ThreadEvent::NeedsPermission);
                    });
                }
                self.native.questions.push_back(req);
                if let Some(&ix) = self.tool_index.get(&tool_call_id) {
                    self.entries_changed(ix, cx);
                }
                self.set_status(ThreadStatus::NeedsInput, cx);
                cx.emit(ThreadEvent::NeedsPermission);
                cx.notify();
            }
            // Off the main thread: a big file, or one on a slow disk, would freeze the window.
            "fs/read_text_file" => {
                if let Some(secret) = self.secret_fs_read(&params) {
                    self.ask_fs_read(id, params, secret, cx);
                    return;
                }
                self.serve_fs_read(id, params, cx);
            }
            // Checked here, written off the main thread: a sandboxed write starts a
            // process, and a big file on a slow disk would freeze the window too.
            "fs/write_text_file" => {
                let checked = self.writable_path(&params);
                let sandbox = self.sandbox.clone();
                let content = params["content"].as_str().unwrap_or("").to_string();
                let conn = Rc::downgrade(&conn);
                cx.spawn(async move |_, cx| {
                    let written = match checked {
                        Ok(path) => {
                            cx.background_spawn(crate::guard::task(async move {
                                write_text(&path, sandbox.as_deref(), &content)
                            }))
                            .await
                        }
                        Err(e) => Err(e),
                    };
                    let Some(conn) = conn.upgrade() else {
                        return;
                    };
                    match written {
                        Ok(()) => conn.respond(id, json!({})),
                        Err(e) => conn.respond_error(id, -32002, &format!("{e:#}")),
                    }
                })
                .detach();
            }
            // l10n: a JSON-RPC error to the agent.
            _ => conn.respond_error(id, -32601, &format!("method not found: {method}")),
        }
    }

    /// Answers the agent's `fs/read_text_file`. Off the main thread: a big
    /// file, or one on a slow disk, would freeze the window.
    fn serve_fs_read(&mut self, id: Value, params: Value, cx: &mut Context<Self>) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let cwd = self.cwd.clone();
        let sandbox = self.sandbox.clone();
        let conn = Rc::downgrade(&conn);
        cx.spawn(async move |_, cx| {
            let read = cx
                .background_spawn(crate::guard::task(async move {
                    read_file(&cwd, sandbox.as_deref(), &params)
                }))
                .await;
            // The agent may have gone in the meantime.
            let Some(conn) = conn.upgrade() else {
                return;
            };
            match read {
                Ok(content) => conn.respond(id, json!({"content": content})),
                Err(e) => conn.respond_error(id, -32002, &format!("{e:#}")),
            }
        })
        .detach();
    }

    /// The secret file an `fs/read_text_file` asks for, as the card names it,
    /// unless the user already let the agent read it.
    fn secret_fs_read(&mut self, params: &Value) -> Option<String> {
        let path = confine(&self.cwd, params["path"].as_str().unwrap_or("")).ok()?;
        let shown = path.strip_prefix(&self.cwd).unwrap_or(&path);
        if !crate::secrets::asks_to_read(shown) {
            return None;
        }
        // Allowed once for this file, by the card of the tool call that reads it.
        if self.secrets_allowed || self.secret_reads_allowed.remove(&path) {
            return None;
        }
        Some(shown.display().to_string())
    }

    /// Asks the user before Arakun answers an `fs/read_text_file` of a secret
    /// file. Auto-allow doesn't answer it: nobody would see what was read.
    fn ask_fs_read(&mut self, id: Value, params: Value, secret: String, cx: &mut Context<Self>) {
        // The tool call reading it, when the agent said which; its row gets the card.
        let tool_call_id = self
            .entries
            .iter()
            .rev()
            .find_map(|e| match &**e {
                Entry::Tool(t)
                    if t.secret.as_deref() == Some(secret.as_str())
                        && matches!(t.status, ToolStatus::Pending | ToolStatus::InProgress) =>
                {
                    Some(t.id.clone())
                }
                _ => None,
            })
            .unwrap_or_default();
        self.permissions.push_back(PermissionRequest {
            rpc_id: id,
            tool_call_id: tool_call_id.clone(),
            title: format!("Read {secret}"),
            options: super::secret_reads::fs_read_options(),
            plan: None,
            session: None,
            secret: Some(secret),
            keychain: None,
            automation: None,
            fs_read: Some(params),
        });
        if let Some(&ix) = self.tool_index.get(&tool_call_id) {
            self.entries_changed(ix, cx);
        }
        self.set_status(ThreadStatus::NeedsInput, cx);
        cx.emit(ThreadEvent::NeedsPermission);
        cx.notify();
    }

    /// Sends `reply` to the request `req` answers. Arakun's own ask before an
    /// `fs/read_text_file` reads the file once allowed, and refuses it otherwise.
    fn reply_to(&mut self, req: &PermissionRequest, reply: &Value, cx: &mut Context<Self>) {
        if req.keychain.is_some() {
            let chosen = reply["outcome"]["optionId"]
                .as_str()
                .or_else(|| reply["selectedOption"].as_str());
            self.keychain_answered(chosen, cx);
            return;
        }
        if req.automation.is_some() {
            let chosen = reply["outcome"]["optionId"]
                .as_str()
                .or_else(|| reply["selectedOption"].as_str());
            self.automation_answered(&req.tool_call_id, chosen);
            return;
        }
        let Some(params) = req.fs_read.clone() else {
            if let Some(conn) = &self.conn {
                conn.respond(req.rpc_id.clone(), reply.clone());
            }
            return;
        };
        let chosen = reply["outcome"]["optionId"].as_str();
        let allowed = req
            .options
            .iter()
            .any(|o| Some(o.id.as_str()) == chosen && o.is_allow());
        if allowed {
            self.serve_fs_read(req.rpc_id.clone(), params, cx);
        } else if let Some(conn) = &self.conn {
            // l10n: a JSON-RPC error to the agent.
            let file = req.secret.as_deref().unwrap_or("the file");
            conn.respond_error(
                req.rpc_id.clone(),
                -32002,
                // l10n: a JSON-RPC error to the agent.
                &format!("the user did not let the agent read {file}, which holds secrets"),
            );
        }
    }

    /// The secret file the tool call `id` reads, if it is one.
    fn tool_secret(&self, id: &str) -> Option<String> {
        match &**self.entries.get(*self.tool_index.get(id)?)? {
            Entry::Tool(t) => t.secret.clone(),
            _ => None,
        }
    }

    /// The subagent whose session a request came on, when it is not this one.
    fn asking_child(&self, params: &Value) -> Option<(String, Entity<Thread>)> {
        params["sessionId"]
            .as_str()
            .filter(|s| self.session_id.as_deref() != Some(*s))
            .and_then(|s| self.subagents.iter().find(|c| c.id == s))
            .map(|c| (c.id.clone(), c.thread.clone()))
    }

    /// Where the agent's `fs/write_text_file` goes, if it may write there.
    fn writable_path(&self, params: &Value) -> Result<PathBuf> {
        let path = confine(&self.cwd, params["path"].as_str().unwrap_or(""))?;
        if self.sandbox.as_ref().is_some_and(|s| !s.may_write(&path)) {
            return Err(anyhow!(
                "the sandbox does not let the agent write {}",
                path.display()
            ));
        }
        Ok(path)
    }

    // ---- session/update --------------------------------------------------

    fn update(&mut self, u: &Value, cx: &mut Context<Self>) {
        let Some(kind) = u["sessionUpdate"].as_str() else {
            return;
        };
        let history = matches!(
            kind,
            "user_message_chunk"
                | "agent_message_chunk"
                | "agent_thought_chunk"
                | "tool_call"
                | "tool_call_update"
                | "plan"
                | "subagent_spawned"
                | "subagent_state_update"
                | "subagent_update"
                | "session_message"
        );
        if history && self.replaying && self.suppress_replay {
            return;
        }
        if !self.replaying && is_agent_event(kind) {
            self.last_event = Some(Instant::now());
        }
        if matches!(
            kind,
            "agent_message_chunk" | "agent_thought_chunk" | "tool_call"
        ) {
            self.set_retry(None, cx);
        }
        // Nobody prompted this: the agent goes on by itself, as Claude does once
        // a background subagent or command finishes.
        if super::tasks::starts_turn(kind) && !self.replaying {
            self.wake(cx);
        }
        self.native
            .cursors
            .update(u, self.replaying && self.suppress_replay);
        match kind {
            "user_message_chunk" => {
                self.append_text(0, u, cx);
                // An image alone adds no entry.
                let shown = !content_text(&u["content"]).is_empty();
                let last = self.entries.len().checked_sub(1).filter(|_| shown);
                self.native.cursors.prompt_shown(last);
            }
            "agent_message_chunk" => self.append_text(1, u, cx),
            "agent_thought_chunk" => self.append_text(2, u, cx),
            "tool_call" | "tool_call_update" => {
                if !self.replaying {
                    self.tasks.note_tool(u);
                }
                self.upsert_tool(u, cx)
            }
            "plan" => {
                let entries: Vec<PlanEntry> =
                    serde_json::from_value(u["entries"].clone()).unwrap_or_default();
                self.set_plan(entries, cx);
            }
            "available_commands_update" => {
                self.commands = parse_choices(u.get("availableCommands"), "name");
                self.commands_known = true;
                cx.emit(ThreadEvent::CommandsChanged);
                self.meta_changed(cx);
            }
            "current_mode_update" => {
                let id = str_of(u, "currentModeId").unwrap_or_default();
                if let Some((current, _)) = self.modes.as_mut() {
                    *current = id.clone();
                }
                if let Some(o) = self
                    .config
                    .iter_mut()
                    .find(|o| o.category.as_deref() == Some("mode"))
                {
                    o.current = id;
                }
                self.meta_changed(cx);
            }
            // The model of a subagent that has no session of its own here.
            "config_option_update" if u["_meta"]["claudeCode"]["parentToolUseId"].is_string() => {}
            "config_option_update" => {
                // An update may carry only the options that changed (Claude's
                // adapter sends just the agent while a subagent runs): the
                // others keep what they had.
                merge_config(&mut self.config, parse_config(&u["configOptions"]));
                if self.kind == AgentKind::Claude {
                    super::catalog::remember_claude_options(&u["configOptions"]);
                }
                self.meta_changed(cx);
            }
            "session_info_update" => {
                let failure = &u["_meta"]["jetbrains"]["air"]["sessionFailure"];
                if failure.is_object() {
                    if !self.replaying {
                        self.session_failure(failure, cx);
                    }
                    return;
                }
                if let Some(title) = str_of(u, "title").filter(|t| !t.trim().is_empty()) {
                    self.meta.title = title;
                    self.title_locked = true;
                    cx.emit(ThreadEvent::TitleChanged);
                    cx.notify();
                }
            }
            "compaction_update" => self.acp_compaction_update(u, cx),
            "subagent_spawned" | "subagent_state_update" | "subagent_update" => {
                self.subagent_update(u, None, cx)
            }
            "async_task_spawned" | "async_task_state_update" | "async_task_progress"
                if !self.replaying =>
            {
                self.task_update(u, cx)
            }
            "session_message" => self.session_message(u, cx),
            "usage_update" => {
                self.usage.context_used = u["used"].as_u64();
                self.usage.context_size = u["size"].as_u64();
                if let Some(c) = u.get("cost").filter(|c| c.is_object())
                    && let Some(amount) = c["amount"].as_f64().filter(|a| a.is_finite() && *a >= 0.)
                {
                    let currency = str_of(c, "currency").unwrap_or_else(|| "USD".into());
                    self.usage.cost = Some((self.session_cost(amount), currency));
                }
                if let Some(model) =
                    str_of(&u["_meta"], "_claude/model").or_else(|| str_of(&u["_meta"], "model"))
                {
                    self.usage.model = Some(model);
                }
                if let Some(limit) = u["_meta"]
                    .get("_claude/rateLimit")
                    .and_then(PlanLimit::from_json)
                {
                    self.usage.limit = Some(limit);
                }
                self.fill_compacted_after(cx);
                self.meta_changed(cx);
                // Claude's adapter reports a cost once a turn's work ends, with
                // who started it.
                let origin = u["_meta"]["_claude/origin"]["kind"].as_str();
                if u.get("cost").is_some_and(Value::is_object)
                    && self.parent.is_none()
                    && origin == Some("human")
                    && self.prompting
                    && !self.held
                    && !self.auto_turn
                    && !self.cancelling
                    && self.running_subagents() > 0
                {
                    self.release_turn(cx)
                }
            }
            _ => {}
        }
    }

    /// Claude's adapter (JetBrains AIR `sessionFailure`): a warning while the
    /// turn runs is a retry in progress; anything else is an error to show.
    fn session_failure(&mut self, f: &Value, cx: &mut Context<Self>) {
        let title = str_of(f, "title").unwrap_or_default();
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        if f["severity"].as_str() == Some("warning") {
            if self.is_busy() {
                self.set_retry(Some(retry_label(title)), cx);
            } else {
                self.notice(title.to_string(), false, cx);
            }
            return;
        }
        self.set_retry(None, cx);
        let mut text = title.to_string();
        if let Some(details) = str_of(f, "details").filter(|d| !d.trim().is_empty()) {
            text.push('\n');
            text.push_str(details.trim());
        }
        if self.is_busy() {
            self.failure = Some(text);
        } else {
            self.notice(text, true, cx);
        }
    }

    /// The plan lives once per turn: a newer one replaces it in place.
    fn set_plan(&mut self, entries: Vec<PlanEntry>, cx: &mut Context<Self>) {
        match turn_plan(&self.entries) {
            Some(ix) => {
                self.entries[ix] = Arc::new(Entry::Plan { entries });
                self.entries_changed(ix, cx);
            }
            None => {
                self.push_entry(Entry::Plan { entries }, cx);
            }
        }
    }

    /// role: 0 user, 1 agent, 2 thought.
    fn append_text(&mut self, role: u8, u: &Value, cx: &mut Context<Self>) {
        let text = content_text(&u["content"]);
        if text.is_empty() {
            return;
        }
        if role == 0 && !self.title_locked && self.meta.title.is_empty() {
            self.meta.title = summarize(&text);
            cx.emit(ThreadEvent::TitleChanged);
        }
        let message_id = str_of(u, "messageId");
        let new_message = message_id.is_some()
            && self.last_message_id.is_some()
            && message_id != self.last_message_id;
        if role == 1 && message_id.is_some() {
            self.fork_point = message_id.clone();
        }
        let user_rewind = (role == 0).then(|| self.acp_rewind_point()).flatten();
        if message_id.is_some() {
            self.last_message_id = message_id;
        }
        let last = self.entries.len().wrapping_sub(1);
        // Only the entry that grows is copied, and only if a saved transcript still shares it.
        let grows = matches!(
            (role, self.entries.last().map(Arc::as_ref)),
            (0, Some(Entry::User { .. }))
                | (1, Some(Entry::Agent { .. }))
                | (2, Some(Entry::Thought { .. }))
        ) && !(role == 1 && new_message);
        let last_entry = self.entries.last_mut().filter(|_| grows).map(Arc::make_mut);
        let target = match (role, last_entry) {
            (0, Some(Entry::User { text, .. })) => Some(text),
            (1, Some(Entry::Agent { text })) if !new_message => Some(text),
            (2, Some(Entry::Thought { text })) => Some(text),
            _ => None,
        };
        match target {
            Some(existing) => {
                existing.push_str(&text);
                if role == 0 {
                    super::chart::strip_hint(existing);
                }
                self.grew(last, cx);
            }
            None => {
                let entry = match role {
                    0 => Entry::User {
                        text: {
                            let mut text = text;
                            super::chart::strip_hint(&mut text);
                            text
                        },
                        at: unix_now(),
                        elapsed_ms: None,
                        message_id: user_rewind,
                        tokens: None,
                        shell_changes: Vec::new(),
                    },
                    1 => Entry::Agent { text },
                    _ => Entry::Thought { text },
                };
                self.push_entry(entry, cx);
            }
        }
    }

    fn upsert_tool(&mut self, u: &Value, cx: &mut Context<Self>) {
        let Some(id) = str_of(u, "toolCallId") else {
            return;
        };
        let ix = match self.tool_index.get(&id) {
            Some(&ix) => ix,
            None => self.push_entry(
                Entry::Tool(ToolCall {
                    id: id.clone(),
                    title: String::new(),
                    kind: "other".into(),
                    status: ToolStatus::Pending,
                    content: Vec::new(),
                    locations: Vec::new(),
                    raw_input: None,
                    raw_output: None,
                    added: 0,
                    removed: 0,
                    terminal_output: String::new(),
                    terminal_dropped_lines: 0,
                    exit_code: None,
                    elapsed_ms: None,
                    parent: None,
                    tool_name: None,
                    secret: None,
                    images: Vec::new(),
                }),
                cx,
            ),
        };
        let Some(Entry::Tool(t)) = self.entries.get_mut(ix).map(Arc::make_mut) else {
            return;
        };
        if let Some(title) = str_of(u, "title") {
            t.title = title;
        }
        let claude = &u["_meta"]["claudeCode"];
        if let Some(parent) = str_of(claude, "parentToolUseId") {
            t.parent = Some(parent);
        }
        if let Some(name) = str_of(claude, "toolName") {
            t.tool_name = Some(name);
        }
        if let Some(kind) = str_of(u, "kind") {
            t.kind = kind;
        }
        if let Some(status) = u["status"].as_str() {
            t.status = parse_tool_status(status);
        }
        let status = t.status;
        self.clock_tool(&id, status);
        let Some(Entry::Tool(t)) = self.entries.get_mut(ix).map(Arc::make_mut) else {
            return;
        };
        if let Some(content) = u.get("content").filter(|c| c.is_array()) {
            // The session's id keeps two sessions from sharing one file, which
            // deleting either would take from the other.
            let session = self.meta.session_id.as_deref().unwrap_or_default();
            let dir = crate::paths::store(crate::paths::PASTES);
            (t.content, t.images) = parse_tool_content_keeping(content, |block| {
                attach::save_tool_image(&dir, session, block)
            });
            recount(t);
        }
        if let Some(locations) = u["locations"].as_array() {
            t.locations = locations
                .iter()
                .filter_map(|l| str_of(l, "path").map(PathBuf::from))
                .collect();
        }
        if let Some(input) = u.get("rawInput").filter(|v| !v.is_null()) {
            t.raw_input = Some(input.clone());
        }
        if let Some(output) = u.get("rawOutput").filter(|v| !v.is_null()) {
            t.raw_output = Some(match output.as_str() {
                Some(s) => s.to_string(),
                None => serde_json::to_string_pretty(output).unwrap_or_default(),
            });
        }
        let meta = &u["_meta"];
        for key in ["terminal_output", "terminal_output_delta"] {
            if let Some(data) = meta[key]["data"].as_str() {
                t.push_terminal_output(data);
            }
        }
        if let Some(code) = meta["terminal_exit"]["exit_code"].as_i64() {
            t.exit_code = Some(code);
        }
        if t.secret.is_none() {
            t.secret = super::secret_reads::tool_reads(t);
        }
        if self.native.secret_answered.contains(&id) {
            self.mask_answered(ix);
        }
        self.fill_replaced(ix);
        self.entries_changed(ix, cx);
        self.mirror_subagent(ix, cx);
    }

    /// What a tool call that asked for a password says back, as "Answered".
    pub(super) fn mask_answered(&mut self, ix: usize) {
        if let Some(Entry::Tool(t)) = self.entries.get_mut(ix).map(Arc::make_mut) {
            t.hide_answer();
        }
    }

    /// A write that replaces a whole file comes without the text it replaces,
    /// which would count every line as new. So the file is read the first time
    /// the call shows up, before it runs, and stands in for the missing text.
    fn fill_replaced(&mut self, ix: usize) {
        let Some(Entry::Tool(t)) = self.entries.get_mut(ix).map(Arc::make_mut) else {
            return;
        };
        let done = matches!(t.status, ToolStatus::Completed | ToolStatus::Failed);
        let abs = |p: &Path| {
            if p.is_relative() {
                self.cwd.join(p)
            } else {
                p.to_path_buf()
            }
        };
        let has_diff = t
            .content
            .iter()
            .any(|c| matches!(c, ToolContent::Diff { .. }));
        let mut wanted: Vec<PathBuf> = t
            .content
            .iter()
            .filter_map(|c| match c {
                ToolContent::Diff {
                    path,
                    old_text: None,
                    ..
                } => Some(abs(path)),
                _ => None,
            })
            .collect();
        // ACP agents may send the diff only once the write is done.
        if !has_diff && t.kind == "edit" {
            wanted.extend(t.locations.iter().map(|p| abs(p)));
        }
        if !done {
            for path in wanted {
                self.replaced
                    .entry((t.id.clone(), path.clone()))
                    .or_insert_with(|| read_small_text(&path));
            }
        }
        let mut filled = false;
        for c in &mut t.content {
            if let ToolContent::Diff {
                path,
                old_text: old @ None,
                ..
            } = c
                && let Some(Some(before)) = self.replaced.get(&(t.id.clone(), abs(path)))
            {
                *old = Some(before.clone());
                filled = true;
            }
        }
        if filled {
            recount(t);
        }
        if done {
            let id = t.id.clone();
            self.replaced.retain(|(tool, _), _| *tool != id);
        }
    }
}

/// Resolves an agent-supplied path, refusing anything outside the session folder
/// `cwd` (including through symlinks).
fn confine(cwd: &Path, raw: &str) -> Result<PathBuf> {
    let path = Path::new(raw);
    let path = lexical_normalize(&if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    });
    let root = crate::platform::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let mut existing = path.as_path();
    while !existing.exists() {
        existing = existing.parent().ok_or_else(|| anyhow!("bad path {raw}"))?;
    }
    let mut real = crate::platform::canonicalize(existing)?;
    // `join("")` would append a trailing slash and break reads of existing files.
    let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
    if !rest.as_os_str().is_empty() {
        real = real.join(rest);
    }
    if !real.starts_with(&root) {
        return Err(anyhow!(
            "{raw} is outside the session folder {}",
            root.display()
        ));
    }
    Ok(real)
}

/// Writes the agent's `fs/write_text_file`. Runs off the main thread.
fn write_text(path: &Path, sandbox: Option<&super::sandbox::Session>, content: &str) -> Result<()> {
    // Written from inside: checked paths can still be swapped for links.
    if let Some(s) = sandbox {
        return s.write(path, content.as_bytes());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))
}

/// Most of a file the agent gets in one answer. A bigger file would freeze the
/// window while the reply is built, and the agent can read it in parts.
const READ_MAX: usize = 8 << 20;

/// Answers the agent's `fs/read_text_file`: the whole file, or `limit` lines
/// from `line` (1-based). Runs off the main thread.
fn read_file(
    cwd: &Path,
    sandbox: Option<&super::sandbox::Session>,
    params: &Value,
) -> Result<String> {
    let path = confine(cwd, params["path"].as_str().unwrap_or(""))?;
    if sandbox.is_some_and(|s| !s.may_read(&path)) {
        return Err(anyhow!("{} is hidden from the sandbox", path.display()));
    }
    let line = params["line"].as_u64().map(|l| l.max(1) as usize);
    let limit = params["limit"].as_u64().map(|l| l as usize);
    match sandbox {
        // Read from inside: checked paths can still be swapped for links.
        Some(s) => {
            let bytes = s.read(&path, SANDBOX_READ_MAX)?;
            let len = bytes.len() as u64;
            read_lines(std::io::Cursor::new(bytes), len, &path, line, limit)
        }
        None => read_text(&path, line, limit),
    }
}

/// Most of a file read through a sandbox, which can't stream it.
const SANDBOX_READ_MAX: usize = 8 * READ_MAX;

fn read_text(path: &Path, line: Option<usize>, limit: Option<usize>) -> Result<String> {
    let meta = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    // Reading a FIFO or a device could wait or go on for good.
    if !meta.is_file() {
        return Err(anyhow!("{} is not a regular file", path.display()));
    }
    let file = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    read_lines(std::io::BufReader::new(file), meta.len(), path, line, limit)
}

/// `limit` lines from `line` of `r`, whose size is `len`.
fn read_lines(
    mut r: impl std::io::BufRead,
    len: u64,
    path: &Path,
    line: Option<usize>,
    limit: Option<usize>,
) -> Result<String> {
    let mb = |n: u64| n.div_ceil(1 << 20);
    let too_big = || match (line, limit) {
        (None, None) => anyhow!(
            "{} is {} MB, more than the {} MB arakun reads at once. Read it in parts with `line` and `limit`.",
            path.display(),
            mb(len),
            mb(READ_MAX as u64)
        ),
        _ => anyhow!(
            "The lines asked for from {} are more than the {} MB arakun reads at once. Ask for fewer with `limit`.",
            path.display(),
            mb(READ_MAX as u64)
        ),
    };
    if line.is_none() && limit.is_none() && len > READ_MAX as u64 {
        return Err(too_big());
    }
    let read = |e| anyhow::Error::new(e).context(format!("reading {}", path.display()));
    // Lines before `line` are skipped without keeping them.
    let mut skipped = 0;
    while skipped + 1 < line.unwrap_or(1) {
        let buf = r.fill_buf().map_err(read)?;
        if buf.is_empty() {
            break;
        }
        let n = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => {
                skipped += 1;
                i + 1
            }
            None => buf.len(),
        };
        r.consume(n);
    }
    let mut out = Vec::new();
    let mut taken = 0;
    while limit.is_none_or(|n| taken < n) {
        let buf = r.fill_buf().map_err(read)?;
        if buf.is_empty() {
            break;
        }
        let n = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => {
                taken += 1;
                i + 1
            }
            None => buf.len(),
        };
        // The file grew past the check above, or the lines asked for are too many.
        if out.len() + n > READ_MAX {
            return Err(too_big());
        }
        out.extend_from_slice(&buf[..n]);
        r.consume(n);
    }
    String::from_utf8(out)
        .map_err(|e| read(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

fn recount(t: &mut ToolCall) {
    let (mut added, mut removed) = (0, 0);
    for c in &t.content {
        if let ToolContent::Diff {
            old_text, new_text, ..
        } = c
        {
            let (a, r) = diff::stats(&diff::line_diff(
                old_text.as_deref().unwrap_or(""),
                new_text,
            ));
            added += a;
            removed += r;
        }
    }
    t.added = added;
    t.removed = removed;
}

/// Transcripts saved before writes carried the text they replaced count every
/// rewritten line as new. Rebuilds the missing text from the session's own
/// history (the last write or edit of that file), else from the file as git
/// had it when the turn began. New files keep counting in full.
fn fill_replaced_history(entries: &mut [Arc<Entry>], cwd: &Path) {
    let missing = entries.iter().any(|e| {
        matches!(&**e, Entry::Tool(t) if t.content.iter().any(|c| matches!(c, ToolContent::Diff { old_text: None, .. })))
    });
    if !missing {
        return;
    }
    let git = |dir: &Path, args: &[&str]| -> Option<String> {
        let out = crate::platform::output_within(
            crate::git::git(dir).args(args),
            None,
            crate::platform::GIT_LOCAL,
        )
        .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())
            .flatten()
    };
    let top = git(cwd, &["rev-parse", "--show-toplevel"]).map(|s| PathBuf::from(s.trim()));
    let mut revs: HashMap<u64, Option<String>> = HashMap::new();
    let mut known: HashMap<PathBuf, String> = HashMap::new();
    let mut turn_at = 0;
    for e in entries.iter_mut() {
        // The entries were just read from a file, so nothing else holds them and this copies nothing.
        let t = match Arc::make_mut(e) {
            Entry::User { at, .. } => {
                turn_at = *at;
                continue;
            }
            Entry::Tool(t) if t.status == ToolStatus::Completed => t,
            _ => continue,
        };
        let mut filled = false;
        for c in &mut t.content {
            let ToolContent::Diff {
                path,
                old_text,
                new_text,
            } = c
            else {
                continue;
            };
            let abs = if path.is_relative() {
                cwd.join(&*path)
            } else {
                path.clone()
            };
            match old_text {
                Some(old) => {
                    if let Some(k) = known.get_mut(&abs)
                        && let Some(at) = k.find(old.as_str())
                    {
                        k.replace_range(at..at + old.len(), new_text);
                    }
                }
                None => {
                    let before = known.get(&abs).cloned().or_else(|| {
                        let top = top.as_ref()?;
                        // Git resolves links in the toplevel, so resolve them in the path too.
                        let rel = match abs.strip_prefix(top) {
                            Ok(rel) => rel.to_path_buf(),
                            Err(_) => crate::platform::canonicalize(&abs)
                                .ok()?
                                .strip_prefix(top)
                                .ok()?
                                .to_path_buf(),
                        };
                        let rel = rel.to_str()?.to_string();
                        let rev = revs
                            .entry(turn_at)
                            .or_insert_with(|| {
                                git(
                                    top,
                                    &["rev-list", "-1", &format!("--before=@{turn_at}"), "HEAD"],
                                )
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                            })
                            .clone()?;
                        git(top, &["show", &format!("{rev}:{rel}")])
                    });
                    if before.is_some() {
                        *old_text = before;
                        filled = true;
                    }
                    known.insert(abs, new_text.clone());
                }
            }
        }
        if filled {
            recount(t);
        }
    }
}
/// A text file's contents, unless it is missing, binary or too big to diff.
fn read_small_text(path: &Path) -> Option<String> {
    const MAX: u64 = 4 << 20;
    if std::fs::metadata(path).ok()?.len() > MAX {
        return None;
    }
    String::from_utf8(std::fs::read(path).ok()?).ok()
}

/// "Retrying Claude, attempt 2 of 10. No response after 30s; …" →
/// "Connection error · retrying (2/10)… No response after 30s; …".
pub(super) fn retry_label(title: &str) -> String {
    let reconnect = title.starts_with("Reconnecting");
    let counts = title.split_once("attempt ").and_then(|(_, rest)| {
        let (n, rest) = rest.split_once(" of ")?;
        let m: String = rest.chars().take_while(char::is_ascii_digit).collect();
        Some((
            n.trim().parse::<u32>().ok()?,
            m.parse::<u32>().ok()?,
            rest[m.len()..].trim_start_matches('.').trim().to_string(),
        ))
    });
    let what = if reconnect {
        t!("agent-thread-connection-lost")
    } else {
        t!("agent-thread-api-error")
    };
    let what = what.as_ref();
    match counts {
        Some((n, m, tail)) if tail.is_empty() => {
            t!("agent-thread-retrying", what = what, attempt = n, of = m).to_string()
        }
        // The tail is Claude Code's own words, so it stays as it came.
        Some((n, m, tail)) => t!(
            "agent-thread-retrying-detail",
            what = what,
            attempt = n,
            of = m,
            detail = tail
        )
        .to_string(),
        None => title.to_string(),
    }
}

fn log_note(line: &str) {
    if crate::env_flag::on("ARAKUN_ACP_TRACE") {
        eprintln!("acp: {line}");
    }
}

/// The last pull request link in what the agent wrote or a tool printed.
fn pr_in_entry(e: &Entry) -> Option<String> {
    match e {
        Entry::Agent { text } => pr_url(text),
        Entry::Tool(t) => {
            let texts = t.content.iter().filter_map(|c| match c {
                ToolContent::Text { text } => Some(text.as_str()),
                _ => None,
            });
            [t.raw_output.as_deref(), Some(t.terminal_output.as_str())]
                .into_iter()
                .flatten()
                .chain(texts)
                .filter_map(pr_url)
                .next_back()
        }
        _ => None,
    }
}

/// The last `https://github.com/<owner>/<repo>/pull/<n>` in `text`, trimmed to that.
pub fn pr_url(text: &str) -> Option<String> {
    let mut found = None;
    for (at, _) in text.match_indices("https://github.com/") {
        let rest = &text[at..];
        let end = rest
            .find(|c: char| c.is_whitespace() || "<>()[]\"'`,".contains(c))
            .unwrap_or(rest.len());
        let parts: Vec<&str> = rest[..end]
            .trim_end_matches(['.', ':', ';'])
            .split('/')
            .collect();
        // https: / "" / github.com / owner / repo / pull / n
        if parts.len() >= 7 && parts[5] == "pull" {
            let n: String = parts[6].chars().take_while(char::is_ascii_digit).collect();
            if !n.is_empty() {
                found = Some(format!(
                    "https://github.com/{}/{}/pull/{n}",
                    parts[3], parts[4]
                ));
            }
        }
    }
    found
}

/// Queues a prompt sent now: after the others sent now, before the rest.
fn put_next(queue: &mut Vec<String>, urgent: &mut usize, prompt: String) {
    *urgent = (*urgent).min(queue.len());
    queue.insert(*urgent, prompt);
    *urgent += 1;
}

/// Whether a cancel pauses the queue: only when it stops a turn. With none
/// running, the prompts that wait are waiting for the agent to start, and an
/// Esc then (on a server's session too) must not hold them back.
fn pauses_on_cancel(stopping: bool, queued: usize) -> bool {
    stopping && queued > 0
}

/// Whether a cancel holds what other sessions send from then on
/// ([`Thread::hold`]): it stops a turn and nothing is queued for
/// [`pauses_on_cancel`] to pause. A report that came later would else start
/// the turn the user just stopped. Not when the agent is asked to step back
/// (`rethinks`): that stop is followed by a turn of its own.
fn holds_on_cancel(stopping: bool, queued: usize, rethinks: bool) -> bool {
    stopping && queued == 0 && !rethinks
}

/// The next queued prompt to send: one sent now goes even while the queue is paused.
fn take_next(queue: &mut Vec<String>, urgent: &mut usize, paused: bool) -> Option<String> {
    if queue.is_empty() || (paused && *urgent == 0) {
        return None;
    }
    *urgent = urgent.saturating_sub(1);
    Some(queue.remove(0))
}

/// Where `text` is in `queue`: at `index` while it is still there, else at its
/// first place. None once it went.
fn queued_at(queue: &[String], index: usize, text: &str) -> Option<usize> {
    if queue.get(index).is_some_and(|q| q == text) {
        return Some(index);
    }
    queue.iter().position(|q| q == text)
}

/// Files the finished edits in `entries` touched, and those their turns'
/// shell commands changed, absolute (relative ones are in `cwd`), in
/// first-touched order.
pub fn edited_files(entries: &[Arc<Entry>], cwd: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for e in entries.iter().map(Arc::as_ref) {
        if let Entry::User { shell_changes, .. } = e {
            for c in shell_changes {
                if !out.contains(&c.path) {
                    out.push(c.path.clone());
                }
            }
            continue;
        }
        let Entry::Tool(t) = e else { continue };
        if t.status != ToolStatus::Completed {
            continue;
        }
        let diffs = t.content.iter().filter_map(|c| match c {
            ToolContent::Diff { path, .. } => Some(path),
            _ => None,
        });
        let moved = matches!(t.kind.as_str(), "edit" | "delete" | "move").then_some(&t.locations);
        for p in diffs.chain(moved.into_iter().flatten()) {
            let p = if p.is_relative() {
                cwd.join(p)
            } else {
                p.clone()
            };
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// What `/stage` says once it ran: the text, and whether it is an error.
pub fn staged_notice(staged: Result<Vec<String>, String>) -> (String, bool) {
    match staged {
        Ok(files) if files.is_empty() => (t!("agent-thread-stage-nothing").to_string(), false),
        Ok(files) => (
            t!(
                "agent-thread-staged",
                count = files.len(),
                files = files.join(", ")
            )
            .to_string(),
            false,
        ),
        Err(e) => (t!("agent-thread-stage-failed", error = e).to_string(), true),
    }
}

/// What arakun tells an ACP agent it can do, in `initialize`.
fn client_capabilities() -> Value {
    json!({
        "fs": {"readTextFile": true, "writeTextFile": true},
        "terminal": false,
        // Claude's adapter then asks AskUserQuestion as a form.
        "elicitation": {"form": {}},
        // Claude's adapter then reports compactions as
        // `compaction_update` instead of a tool call, announces the cursor
        // before each prompt, and takes `session/rewind` to one of them.
        "session": {"compaction": {}, "cursors": {}, "rewind": {}},
        // Claude's adapter then runs each subagent as a child
        // session (AIR's form, given the extension below) and
        // answers the prompt the user may go on past.
        "subagents": {},
        // Claude's adapter then sends command output as data
        // instead of a fenced block in the tool's content.
        "_meta": {
            "terminal_output": true,
            // Claude's adapter reports API retries and failures
            // only to clients that take this extension, and
            // with `asyncTasks` the background work and the
            // turns it takes by itself, each with its end.
            "jetbrains": {"air": {"version": 1, "capabilities": ["sessionFailure", "sessionIndex", "asyncTasks"]}}
        }
    })
}

/// Whether a `session/update` of this kind shows the agent at work: what it
/// says or thinks, its tool calls, its plan, its subagents. The commands it
/// offers, its mode or its usage say nothing about progress.
fn is_agent_event(kind: &str) -> bool {
    matches!(
        kind,
        "agent_message_chunk"
            | "agent_thought_chunk"
            | "tool_call"
            | "tool_call_update"
            | "plan"
            | "subagent_spawned"
            | "subagent_state_update"
            | "subagent_update"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_client_takes_cursors_and_rewinds() {
        let session = &super::client_capabilities()["session"];
        assert!(session["cursors"].is_object());
        assert!(session["rewind"].is_object());
    }

    #[test]
    fn only_the_agents_work_counts_as_an_event() {
        use super::is_agent_event;
        for kind in [
            "agent_message_chunk",
            "tool_call_update",
            "plan",
            "subagent_update",
        ] {
            assert!(is_agent_event(kind), "{kind}");
        }
        for kind in [
            "user_message_chunk",
            "available_commands_update",
            "usage_update",
            "",
        ] {
            assert!(!is_agent_event(kind), "{kind}");
        }
    }

    #[test]
    fn a_tool_keeps_its_images_and_says_image_for_the_rest() {
        use super::{ToolContent, parse_tool_content, parse_tool_content_keeping};
        use serde_json::json;
        use std::path::PathBuf;
        let shot = json!({ "type": "image", "mimeType": "image/png", "data": "aGk=" });
        let content = json!([
            { "type": "content", "content": { "type": "text", "text": "Took it" } },
            { "type": "content", "content": shot },
            { "type": "content", "content": shot },
            { "type": "content", "content": { "type": "image", "mimeType": "image/tiff", "data": "aGk=" } },
        ]);
        let (content_kept, images) = parse_tool_content_keeping(&content, |b| {
            (b["mimeType"] == "image/png").then(|| PathBuf::from("/p/paste-1.png"))
        });
        let text = |t: &str| ToolContent::Text { text: t.into() };
        // A kept image leaves no text, and the same one twice is one.
        assert_eq!(content_kept, vec![text("Took it"), text("[image]")]);
        assert_eq!(images, vec![PathBuf::from("/p/paste-1.png")]);
        assert_eq!(
            parse_tool_content(&content),
            vec![
                text("Took it"),
                text("[image]"),
                text("[image]"),
                text("[image]")
            ]
        );
    }

    #[test]
    fn done_comes_once_the_work_held_past_the_turn_settles() {
        use super::ThreadEvent;
        let finished = |r: &str| ThreadEvent::Finished {
            stop_reason: r.into(),
        };
        assert!(finished("end_turn").is_done(false));
        // Subagents or a held prompt still run: Settled says done later.
        assert!(!finished("end_turn").is_done(true));
        assert!(ThreadEvent::Settled.is_done(false));
        assert!(!finished("cancelled").is_done(false));
        assert!(
            !finished("error").is_done(false),
            "a failure has its own notice"
        );
        assert!(!ThreadEvent::StatusChanged.is_done(false));
    }

    #[test]
    fn a_cancel_pauses_the_queue_only_when_it_stops_a_turn() {
        assert!(pauses_on_cancel(true, 2));
        assert!(!pauses_on_cancel(true, 0));
        // The first prompt, waiting for the agent to start.
        assert!(!pauses_on_cancel(false, 1));
    }

    #[test]
    fn a_cancel_with_nothing_queued_holds_what_comes_later() {
        assert!(holds_on_cancel(true, 0, false));
        // The pause of the queue holds it.
        assert!(!holds_on_cancel(true, 2, false));
        // No turn was stopped: a report starts one, as before.
        assert!(!holds_on_cancel(false, 0, false));
        // The session goes on after this stop, asked to step back.
        assert!(!holds_on_cancel(true, 0, true));
    }

    #[test]
    fn a_partial_config_update_keeps_the_other_options() {
        use super::{merge_config, parse_config};
        use serde_json::json;
        let opt = |id: &str, values: &[&str]| {
            json!({"id": id, "currentValue": values[0],
                   "options": values.iter().map(|v| json!({"value": v, "name": v})).collect::<Vec<_>>()})
        };
        let mut config = parse_config(&json!([
            opt("model", &["default", "opus"]),
            opt("agent", &["default"])
        ]));
        merge_config(
            &mut config,
            parse_config(&json!([opt("agent", &["general-purpose"])])),
        );
        assert_eq!(config.len(), 2);
        assert_eq!(config[0].options.len(), 2, "the models stay");
        assert_eq!(config[1].current, "general-purpose");
    }

    #[test]
    fn only_calls_that_run_a_subagent_are_subagents() {
        use serde_json::json;
        let call =
            |name: Option<&str>, title: &str, input: Option<serde_json::Value>| super::ToolCall {
                id: "t".into(),
                title: title.into(),
                kind: "other".into(),
                status: super::ToolStatus::InProgress,
                content: Vec::new(),
                locations: Vec::new(),
                raw_input: input,
                raw_output: None,
                added: 0,
                removed: 0,
                terminal_output: String::new(),
                terminal_dropped_lines: 0,
                exit_code: None,
                elapsed_ms: None,
                parent: None,
                tool_name: name.map(str::to_string),
                secret: None,
                images: Vec::new(),
            };
        let task_id = Some(json!({"task_id": "b1"}));
        assert!(call(Some("Agent"), "Run tests", None).is_subagent());
        assert!(call(Some("Task"), "Run tests", None).is_subagent());
        // Droid names the call only in its title.
        assert!(call(None, "Task Run tests", None).is_subagent());
        assert!(call(None, "Task", None).is_subagent());
        assert!(call(None, "x", Some(json!({"subagent_type": "Explore"}))).is_subagent());
        for name in ["TaskStop", "TaskOutput"] {
            assert!(
                !call(Some(name), name, task_id.clone()).is_subagent(),
                "{name}"
            );
            assert!(!call(None, name, task_id.clone()).is_subagent(), "{name}");
        }
    }

    #[test]
    fn command_output_keeps_its_tail_and_counts_what_it_dropped() {
        let mut t = super::ToolCall {
            id: "t".into(),
            title: String::new(),
            kind: "execute".into(),
            status: super::ToolStatus::InProgress,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: None,
            raw_output: None,
            added: 0,
            removed: 0,
            terminal_output: String::new(),
            terminal_dropped_lines: 0,
            exit_code: None,
            elapsed_ms: None,
            parent: None,
            tool_name: None,
            secret: None,
            images: Vec::new(),
        };
        let mut total = 0u64;
        for i in 0..100_000 {
            t.push_terminal_output(&format!("line {i}\n"));
            total += 1;
            assert!(t.terminal_output.len() <= 2 * super::TERMINAL_KEEP);
        }
        let kept = t.terminal_output.lines().count() as u64;
        assert_eq!(t.terminal_dropped_lines + kept, total);
        assert!(t.terminal_output.starts_with("line "));
        assert!(t.terminal_output.ends_with("line 99999\n"));
        // Output with no line breaks is cut anyway, on a character.
        t.push_terminal_output(&"é".repeat(3 * super::TERMINAL_KEEP));
        assert!(t.terminal_output.len() <= 2 * super::TERMINAL_KEEP);
        assert!(t.terminal_output.ends_with('é'));
        // A long line that ends the output keeps its end, not nothing.
        t.push_terminal_output(&format!("{}\n", "x".repeat(3 * super::TERMINAL_KEEP)));
        assert!(t.terminal_output.len() >= super::TERMINAL_KEEP);
        assert!(t.terminal_output.ends_with("x\n"));
    }

    #[test]
    fn a_server_sign_in_shows_only_on_a_session_that_runs_there() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.remote_sign_in = Some("claude /login".into());
        assert_eq!(
            t.remote_sign_in(),
            None,
            "this computer signs in its own way"
        );
        t.set_remote();
        assert_eq!(t.remote_sign_in(), Some("claude /login"));
        t.remote_sign_in = None;
        assert_eq!(t.remote_sign_in(), None);
    }

    #[test]
    fn the_cached_models_show_until_the_agent_connects() {
        let option = |id: &str| SettingOption {
            id: id.into(),
            name: id.into(),
            detail: None,
            description: None,
            disabled: None,
        };
        let cached = || Some(("sonnet".to_string(), vec![option("sonnet"), option("opus")]));
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let (current, options) = t.setting_before_connect(Setting::Model, cached()).unwrap();
        assert_eq!(current, "", "the session's model is not known yet");
        assert_eq!(options.len(), 2);
        assert_eq!(t.setting_before_connect(Setting::Model, None), None);

        t.want_config.push((Setting::Model, "opus".into()));
        let (current, _) = t.setting_before_connect(Setting::Model, cached()).unwrap();
        assert_eq!(current, "opus", "the pick waiting for the agent");

        t.session_id = Some("s".into());
        assert_eq!(
            t.setting_before_connect(Setting::Model, cached()),
            None,
            "the agent's own list from here on"
        );

        let mut remote = Thread::new(AgentKind::Claude, "/p".into(), None);
        remote.set_remote();
        assert_eq!(
            remote.setting_before_connect(Setting::Model, cached()),
            None
        );
    }

    #[test]
    fn a_server_session_shows_its_paths_against_the_servers_folder() {
        // As the app builds a viewer: no folder until the server names one.
        let mut t = Thread::new(AgentKind::Claude, PathBuf::new(), None);
        t.set_remote();
        assert_eq!(t.shown_cwd(), Path::new(""));
        t.meta.cwd = "/srv/notes".into();
        assert_eq!(t.shown_cwd(), Path::new("/srv/notes"));
        assert_eq!(t.cwd(), Path::new(""), "nothing here runs in it");
        // So the page its agent wrote gets a card.
        let page = Path::new("/srv/notes/artifacts/flow.html");
        assert!(crate::artifact::is_page(t.shown_cwd(), page));
        assert!(!crate::artifact::is_page(t.cwd(), page));

        let mut local = Thread::new(AgentKind::Claude, "/p".into(), None);
        local.meta.cwd = "/elsewhere".into();
        assert_eq!(local.shown_cwd(), Path::new("/p"));
    }

    #[test]
    fn a_state_names_no_sign_in_for_an_agent_that_is_signed_in() {
        use crate::model::Status;
        let t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let state = crate::phone::wire::state_message("s1", &t, Status::Idle, true);
        let state: Value = serde_json::from_str(&state).unwrap();
        assert!(state.as_object().unwrap().contains_key("sign_in"));
        assert_eq!(state["sign_in"], Value::Null);
    }

    #[test]
    fn a_failed_session_sends_its_reason_to_the_app_that_shows_it() {
        use crate::model::Status;
        use crate::phone::wire::{Scope, SessionHead, session_live, state_message};
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.status = ThreadStatus::Error("boom\nat line 2".into());
        let state: Value =
            serde_json::from_str(&state_message("s1", &t, Status::Error, true)).unwrap();
        assert_eq!(state["status"], "error");
        assert_eq!(state["error"], "boom\nat line 2");
        let head = SessionHead {
            id: "s1",
            title: "",
            agent: "Claude",
            status: Status::Error,
            place: "/p",
        };
        let scope = Scope {
            cwd: "/p".into(),
            key: None,
        };
        let session: Value =
            serde_json::from_str(&session_live(&head, &t, Status::Error, &scope, true)).unwrap();
        assert_eq!(session["error"], "boom\nat line 2");

        // A session that has not failed has no reason to send.
        t.status = ThreadStatus::Idle;
        let state: Value =
            serde_json::from_str(&state_message("s1", &t, Status::Idle, true)).unwrap();
        assert_eq!(state["error"], Value::Null);
    }

    #[test]
    fn a_not_signed_in_error_offers_the_sign_in_and_keeps_the_agents_words() {
        let rpc = |code: i64, message: &str| RpcError {
            code,
            message: message.into(),
            data: None,
        };
        // A wording the old check missed: no "auth" in it, and an ordinary code.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let msg = t.describe_error(&rpc(-32603, "403 forbidden: org policy"), "The turn failed");
        assert!(t.needs_login);
        let mut lines = msg.lines();
        assert!(lines.next().unwrap().contains("not signed in"), "{msg}");
        assert!(msg.contains("org policy"), "the real cause stays: {msg}");

        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let msg = t.describe_error(&rpc(-32603, "model gpt-9 not found"), "The turn failed");
        assert!(!t.needs_login);
        assert_eq!(msg, "The turn failed: model gpt-9 not found");

        // Failing to start the adapter, and the adapter exiting, are checked too.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let msg = t.initialize_message(&rpc(-32603, "401 Unauthorized"));
        assert!(t.needs_login);
        assert!(msg.contains("401 Unauthorized"), "{msg}");

        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let msg = t.exit_message(
            &"exit status: 1",
            "starting\nInvalid API key · Please run /login",
        );
        assert!(t.needs_login);
        assert!(msg.contains("exited (exit status: 1)"), "{msg}");
        assert!(msg.contains("Please run /login"), "{msg}");

        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let msg = t.exit_message(&"exit status: 127", "env: node: No such file or directory");
        assert!(!t.needs_login);
        assert_eq!(
            msg,
            "Claude Code exited (exit status: 127).\nenv: node: No such file or directory"
        );
    }

    #[test]
    fn only_a_session_on_this_computer_can_be_retried_here() {
        let local = Thread::new(AgentKind::Claude, "/p".into(), None);
        assert!(local.can_retry());
        // Retrying a server's session here would start its agent on this
        // computer instead.
        let mut viewer = Thread::new(AgentKind::Claude, PathBuf::new(), None);
        viewer.set_remote();
        assert!(!viewer.can_retry());
    }

    #[test]
    fn a_notice_still_holds_while_the_session_waits_or_rests() {
        use crate::phone::notify::Kind;
        let fresh = || {
            let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
            t.status = ThreadStatus::Idle;
            t
        };
        let t = fresh();
        assert!(!t.still(Kind::Input), "nothing is pending");
        let mut t = fresh();
        t.permissions
            .push_back(PermissionRequest::for_test("Run", None));
        assert!(t.still(Kind::Input));
        let mut t = fresh();
        t.native
            .questions
            .push_back(AskUserRequest::for_test(Vec::new()));
        assert!(t.still(Kind::Input));
        let mut t = fresh();
        t.status = ThreadStatus::Error("no adapter".into());
        t.needs_install = Some(launch::AdapterInstall {
            kind: AgentKind::Claude,
            package: "x",
            dir: "/a".into(),
        });
        assert!(t.still(Kind::Input));
        for kind in [Kind::Done, Kind::Error] {
            let mut t = fresh();
            assert!(t.still(kind));
            t.status = ThreadStatus::Error("x".into());
            assert!(t.still(kind));
            t.status = ThreadStatus::Working;
            assert!(!t.still(kind), "back at work");
        }
    }

    #[test]
    fn a_sessions_seat_is_saved_with_it_and_kept_on_resume() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        assert_eq!(t.meta().seat, None);
        t.meta.seat = Some("work".into());
        t.meta.seat_key = Some(seats::fingerprint("tok"));
        // Saved in the session list and the transcript, and read back.
        let json = serde_json::to_string(&t.meta()).unwrap();
        assert!(!json.contains("\"tok\""), "{json}");
        let meta: SessionMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(meta.seat.as_deref(), Some("work"));
        assert_eq!(meta.seat_key, Some(seats::fingerprint("tok")));
        // A resumed or restarted session starts from that meta, so `connect`
        // asks `seats::assign` for the same seat.
        let resumed = Thread::new(AgentKind::Claude, "/p".into(), Some(meta));
        assert_eq!(resumed.meta.seat.as_deref(), Some("work"));
        // Not live until its process runs.
        assert_eq!(resumed.seat(), None);
        // Sessions saved before seats existed have none.
        let old =
            r#"{"agent":"claude","session_id":"s","title":"t","cwd":"/p","created":1,"updated":2}"#;
        let old: SessionMeta = serde_json::from_str(old).unwrap();
        assert_eq!((old.seat.as_deref(), old.seat_key.as_deref()), (None, None));
        assert!(!serde_json::to_string(&old).unwrap().contains("seat"));
    }

    #[test]
    fn a_new_failure_forgets_the_earlier_report() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.record_failure(FailedAt::Disconnected);
        t.set_error_event(Some("first".into()));
        assert_eq!(t.error_event(), Some("first"));
        t.record_failure(FailedAt::Exited(Some(1)));
        assert_eq!(t.error_event(), None);
        assert_eq!(t.failed_at, Some(FailedAt::Exited(Some(1))));
    }

    #[test]
    fn a_disconnect_waits_for_the_exit_unless_closing() {
        let failed = |at| {
            let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
            t.status = ThreadStatus::Error("x".into());
            (t.failed_at, t.failure_unreported) = (Some(at), true);
            t
        };
        let mut t = failed(FailedAt::Disconnected);
        assert_eq!(t.take_failure_report(false), None);
        // The exit replaces the disconnect and is sent, once.
        t.failed_at = Some(FailedAt::Exited(Some(1)));
        assert_eq!(
            t.take_failure_report(false),
            Some(FailedAt::Exited(Some(1)))
        );
        assert_eq!(t.take_failure_report(false), None);
        assert_eq!(t.take_failure_report(true), None);

        let mut t = failed(FailedAt::Disconnected);
        assert_eq!(t.take_failure_report(true), Some(FailedAt::Disconnected));
        assert_eq!(t.take_failure_report(true), None);

        let mut t = failed(FailedAt::Turn(-32603));
        assert_eq!(t.take_failure_report(false), Some(FailedAt::Turn(-32603)));

        // A thread that is no longer in error has nothing to send.
        let mut t = failed(FailedAt::Spawn);
        t.status = ThreadStatus::Idle;
        assert_eq!(t.take_failure_report(true), None);
    }

    #[test]
    fn exit_codes_come_from_the_status() {
        use super::exit_code;
        assert_eq!(exit_code("exit status: 127"), Some(127));
        assert_eq!(exit_code("exit code: 1"), Some(1));
        assert_eq!(exit_code("exit code: 0xc0000005"), Some(0xc000_0005));
        assert_eq!(exit_code("signal: 9 (SIGKILL)"), Some(-9));
        assert_eq!(exit_code("stopped"), None);
        assert_eq!(exit_code("No such file or directory (os error 2)"), None);
    }

    use super::*;

    #[test]
    fn claude_learns_to_draw_from_its_system_prompt() {
        let hint = claude_system_hint(Path::new("/p"), crate::agent::Focus::Code, false);
        assert!(hint.ends_with(crate::agent::chart::DRAW_NOTE));
        assert!(!hint.contains("<arakun-hint>"));
    }

    #[test]
    fn claude_hears_the_sessions_focus_in_its_system_prompt() {
        use crate::agent::Focus;
        let code = claude_system_hint(Path::new("/p"), Focus::Code, false);
        let talk = claude_system_hint(Path::new("/p"), Focus::Talk, false);
        assert!(talk.starts_with(&code));
        assert!(talk.ends_with(Focus::Talk.note().unwrap()));
    }

    #[test]
    fn a_captain_on_claude_hears_how_to_lead_in_its_system_prompt() {
        use crate::agent::{Focus, swarm};
        let plain = claude_system_hint(Path::new("/p"), Focus::Talk, false);
        let captain = claude_system_hint(Path::new("/p"), Focus::Talk, true);
        assert!(captain.starts_with(&plain));
        let at_once = swarm::limits().at_once;
        assert!(captain.ends_with(&swarm::captain_note(&AgentKind::Claude, at_once, false)));
        // Before its process starts nothing rides along with a prompt.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.lead_swarm(true);
        assert!(t.captain);
        assert_eq!(t.with_notes("go".into()), "go");
    }

    #[test]
    fn other_agents_hear_how_to_lead_with_their_next_prompt() {
        use crate::agent::swarm;
        let mut t = Thread::new(AgentKind::Codex, "/p".into(), None);
        let lead = swarm::captain_note(&AgentKind::Codex, swarm::limits().at_once, false);
        t.lead_swarm(true);
        assert!(t.with_notes("go".into()).contains(&lead));
        // Heard once, it is told to stop; a note it never read is taken back.
        t.lead_swarm(false);
        assert!(!t.captain);
        assert!(t.with_notes("next".into()).contains(swarm::STOP_LEADING));
        t.lead_swarm(true);
        t.lead_swarm(false);
        assert_eq!(t.with_notes("last".into()), "last");
    }

    #[test]
    fn other_agents_hear_the_focus_with_their_first_prompt() {
        use crate::agent::{Focus, chart};
        assert_eq!(
            first_prompt_hint(AgentKind::Codex, Focus::Code),
            chart::hint(chart::DRAW_NOTE)
        );
        let research = first_prompt_hint(AgentKind::Codex, Focus::Research);
        assert!(research.contains(chart::DRAW_NOTE));
        assert!(research.contains(Focus::Research.note().unwrap()));
        assert_eq!(first_prompt_hint(AgentKind::Claude, Focus::Research), "");
    }

    #[test]
    fn a_session_saved_before_focus_resumes_as_code() {
        use crate::agent::Focus;
        let json =
            r#"{"agent":"claude","session_id":"s","title":"t","cwd":"/p","created":1,"updated":2}"#;
        let meta: SessionMeta = serde_json::from_str(json).unwrap();
        assert_eq!(meta.focus, Focus::Code);
        assert!(!serde_json::to_string(&meta).unwrap().contains("focus"));
        let talk = SessionMeta::new(AgentKind::Codex, "/p".into(), Focus::Talk);
        assert!(talk.session_id.is_none() && talk.title.is_empty());
        let back: SessionMeta =
            serde_json::from_str(&serde_json::to_string(&talk).unwrap()).unwrap();
        assert_eq!(back.focus, Focus::Talk);
    }

    #[test]
    fn notes_go_with_the_next_prompt_only_and_stay_out_of_the_chat() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.add_note("(renamed from a to b)".into());
        let sent = t.with_notes("fix it".into());
        assert!(sent.starts_with("fix it"));
        assert!(sent.contains("<arakun-hint>\n(renamed from a to b)\n</arakun-hint>"));
        // What the chat shows of it, and what a replay shows.
        let mut shown = sent.clone();
        crate::agent::chart::strip_hint(&mut shown);
        assert_eq!(shown, "fix it");
        // Used up: the prompt after it goes out as typed.
        assert_eq!(t.with_notes("and test it".into()), "and test it");
    }

    #[test]
    fn a_prompt_that_arrives_with_notes_shows_without_them() {
        // How a server gets a prompt from the app after a branch rename.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let note = "(renamed from a to b)";
        let arrived = format!("continue{}", crate::agent::chart::hint(note));
        assert_eq!(t.take_prompt_notes(arrived), "continue");
        // The note still goes to the agent, with the prompt it came with.
        assert!(t.with_notes("continue".into()).contains(note));
        // A note in front of the prompt comes out too.
        let first = format!("{} look at this", crate::agent::chart::hint(note).trim());
        assert_eq!(t.take_prompt_notes(first), "look at this");
    }

    /// A saved transcript of `t` with `user` as its one prompt, as JSON.
    fn saved_with(t: &Thread, user: &str, rest: serde_json::Value) -> serde_json::Value {
        let prompt = Entry::User {
            text: user.into(),
            at: 0,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        };
        let mut v = serde_json::json!({"version": 1, "meta": t.meta(), "entries": [prompt]});
        v.as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        v
    }

    #[test]
    fn a_saved_prompt_with_notes_opens_without_them() {
        let t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let saved = format!(
            "fix it{}",
            crate::agent::chart::hint("(renamed from a to b)")
        );
        let dir = std::env::temp_dir().join(format!("arakun-saved-hint-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.json");
        let json = saved_with(&t, &saved, serde_json::json!({}));
        std::fs::write(&path, json.to_string()).unwrap();
        // Every reader goes through here, a server showing a saved chat too.
        let read = Thread::read_transcript(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let Entry::User { text, .. } = &*read.entries[0] else {
            panic!("not a prompt")
        };
        assert_eq!(text, "fix it");
    }

    #[test]
    fn a_note_waiting_for_a_queued_prompt_is_saved_with_it() {
        let t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let rest = serde_json::json!({"queue": ["continue"], "notes": ["(renamed from a to b)"]});
        let back: Transcript = serde_json::from_value(saved_with(&t, "hi", rest)).unwrap();
        assert_eq!(back.queue, ["continue"]);
        assert_eq!(back.notes, ["(renamed from a to b)"]);
        // Saved again, it keeps the note; a transcript without one leaves it out.
        let again = serde_json::to_value(&back).unwrap();
        assert_eq!(again["notes"][0], "(renamed from a to b)");
        let none: Transcript =
            serde_json::from_value(saved_with(&t, "hi", serde_json::json!({}))).unwrap();
        assert!(serde_json::to_value(&none).unwrap().get("notes").is_none());
    }

    #[test]
    fn a_stopped_thread_hands_back_only_the_notes_no_prompt_took() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.add_note("(renamed from a to b)".into());
        // Handed back and given again, it is still one note.
        t.add_note("(renamed from a to b)".into());
        assert_eq!(t.take_notes(), ["(renamed from a to b)"]);
        t.add_note("(renamed from b to c)".into());
        t.with_notes("fix it".into());
        assert!(t.take_notes().is_empty());
    }

    #[test]
    fn an_install_approval_is_used_once() {
        let mut t = Thread::new(AgentKind::Codex, "/p".into(), None);
        assert!(!t.take_install_approval());
        t.install_approved = true;
        assert!(t.take_install_approval());
        assert!(!t.take_install_approval());
    }

    #[test]
    fn claude_cost_survives_a_resume_and_a_restart() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        assert!((t.session_cost(0.10) - 0.10).abs() < 1e-9);
        assert!((t.session_cost(0.25) - 0.25).abs() < 1e-9);
        // /clear: Claude Code counts from zero again.
        assert!((t.session_cost(0.05) - 0.30).abs() < 1e-9);

        // Reopened with $1 saved; newer Claude Code goes on from it.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.usage.cost = Some((1.0, "USD".into()));
        assert!((t.session_cost(1.2) - 1.2).abs() < 1e-9);
        // Older Claude Code starts over instead.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.usage.cost = Some((1.0, "USD".into()));
        assert!((t.session_cost(0.2) - 1.2).abs() < 1e-9);
    }

    #[test]
    fn claude_turn_tokens_come_from_the_model_rows() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.add_turn_tokens(&json!({
            "usage": {"inputTokens": 1, "outputTokens": 2, "cachedReadTokens": 3, "cachedWriteTokens": 4},
            "_meta": {"quota": {"model_usage": [
                {"model": "opus", "token_count": {"inputTokens": 10, "outputTokens": 20, "cachedInputTokens": 30, "cachedWriteTokens": 40}},
                {"model": "haiku", "token_count": {"inputTokens": 1, "outputTokens": 1, "cachedInputTokens": 0, "cachedWriteTokens": 0}}
            ]}}
        }));
        let u = &t.usage;
        assert_eq!(
            (
                u.input_tokens,
                u.output_tokens,
                u.cache_read_tokens,
                u.cache_write_tokens
            ),
            (11, 21, 30, 40)
        );
        t.add_turn_tokens(&json!({"usage": {"inputTokens": 1, "outputTokens": 2, "cachedReadTokens": 3, "cachedWriteTokens": 4}}));
        assert_eq!(t.usage.cache_write_tokens, 44);
    }

    #[cfg(feature = "bots")]
    #[test]
    fn a_bots_chat_leaves_the_persons_claude_profile_out() {
        let mut options = json!({"settings": {}});
        let mut bot = crate::bots::Bot::new("pip", "Pip", "", 1);
        bot_options(&mut options, &bot);
        assert_eq!(options["settingSources"], json!(["project", "local"]));
        assert!(options.get("additionalDirectories").is_none());
        bot.repos.push(crate::bots::record::Repo {
            name: "a/b".into(),
            path: Some(PathBuf::from("/work/app")),
        });
        bot_options(&mut options, &bot);
        let dirs = options["additionalDirectories"].as_array().unwrap();
        assert_eq!(dirs.len(), 1);
        assert!(dirs[0].as_str().unwrap().ends_with("app"));
        assert_eq!(options["settings"], json!({}));
        // One that only tells cannot edit it, and secret files still ask.
        bot.autonomy = bot.autonomy.parse("tell").unwrap();
        options["settings"] = json!({"permissions": {"ask": ["Read(.env)"]}});
        bot_options(&mut options, &bot);
        assert_eq!(
            options["settings"]["permissions"],
            json!({"ask": ["Read(.env)"], "deny": ["Edit(//work/app/**)"]})
        );
    }

    #[test]
    fn idle_compaction_waits_for_the_setting() {
        let sent = |on| claude_settings_with(on)["idleCompaction"].clone();
        assert_eq!(sent(Some(false)), json!(false));
        assert_eq!(sent(Some(true)), json!(true));
        assert_eq!(sent(None), Value::Null, "Claude Code's own setting decides");
        // The secret-file rules stay.
        assert!(claude_settings_with(None)["permissions"]["ask"].is_array());
    }

    #[test]
    fn claude_codes_own_idle_compaction_setting_is_found() {
        let dir = std::env::temp_dir().join(format!("arakun-idle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, text: &str| {
            let p = dir.join(name);
            std::fs::write(&p, text).unwrap();
            p
        };
        assert!(sets_idle_compaction(&file(
            "off.json",
            r#"{"idleCompaction": false}"#
        )));
        assert!(sets_idle_compaction(&file(
            "on.json",
            r#"{"idleCompaction": true}"#
        )));
        assert!(!sets_idle_compaction(&file(
            "other.json",
            r#"{"model": "opus"}"#
        )));
        assert!(!sets_idle_compaction(&file("broken.json", "{")));
        assert!(!sets_idle_compaction(&dir.join("missing.json")));
        let files = claude_settings_files(Path::new("/p"));
        assert_eq!(files[1], Path::new("/p/.claude/settings.json"));
        assert_eq!(files[2], Path::new("/p/.claude/settings.local.json"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_last_reply_is_saved_and_older_usage_still_reads() {
        let old: Usage = serde_json::from_str(r#"{"input_tokens": 5}"#).unwrap();
        assert_eq!(old.replied_at, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("replied_at"));
        let u = Usage {
            replied_at: Some(1_800_000_000),
            ..Usage::default()
        };
        let back: Usage = serde_json::from_str(&serde_json::to_string(&u).unwrap()).unwrap();
        assert_eq!(back.replied_at, Some(1_800_000_000));
    }

    #[test]
    fn plan_limits_and_costs_read_plainly() {
        let l = PlanLimit::from_json(&json!({"status": "allowed_warning", "rateLimitType": "five_hour", "utilization": 0.82})).unwrap();
        assert_eq!(l.label().as_deref(), Some("5h limit 82%"));
        let l = PlanLimit::from_json(&json!({"status": "allowed"})).unwrap();
        assert_eq!(l.label(), None);
        let l = PlanLimit::from_json(&json!({"status": "rejected", "rateLimitType": "seven_day"}))
            .unwrap();
        assert_eq!(l.label().as_deref(), Some("weekly limit reached"));
        // A window or status this version does not know still reads.
        let l = PlanLimit::from_json(&json!({"status": "blocked", "rateLimitType": "monthly"}))
            .unwrap();
        assert_eq!(
            (l.window, l.status),
            (LimitWindow::Unknown, LimitStatus::Unknown)
        );
        assert_eq!(l.label(), None);
        let l =
            PlanLimit::from_json(&json!({"status": "allowed_warning", "rateLimitType": "monthly"}))
                .unwrap();
        assert_eq!(l.label().as_deref(), Some("plan limit near"));
        assert_eq!(fmt_cost(0.4249, "USD", true), "≈ $0.42");
        assert_eq!(fmt_cost(0.004, "USD", false), "<$0.01");
        assert_eq!(fmt_cost(1.2, "EUR", false), "1.20 EUR");
    }
    #[test]
    fn plan_statuses_keep_their_stored_names() {
        let entries: Vec<PlanEntry> = serde_json::from_value(json!([
            {"content": "a", "status": "pending"},
            {"content": "b", "status": "in_progress"},
            {"content": "c", "status": "completed"},
            // A status from a newer agent keeps the rest of the plan.
            {"content": "d", "status": "cancelled"},
        ]))
        .unwrap();
        let statuses: Vec<_> = entries.iter().map(|e| e.status).collect();
        assert_eq!(
            statuses,
            [
                PlanStatus::Pending,
                PlanStatus::InProgress,
                PlanStatus::Completed,
                PlanStatus::Unknown
            ]
        );
        let back = serde_json::to_value(&entries[..3]).unwrap();
        assert_eq!(back[1]["status"], "in_progress");
        assert_eq!(PlanStatus::parse("completed"), PlanStatus::Completed);
        assert_eq!(PlanStatus::parse("done"), PlanStatus::Unknown);
    }
    #[test]
    fn words_api_retries() {
        assert_eq!(
            retry_label("Retrying Claude, attempt 2 of 10."),
            "API error · retrying (2/10)…"
        );
        assert_eq!(
            retry_label(
                "Reconnecting to Claude, attempt 1 of 3. No response after 30s; waiting up to 60s."
            ),
            "Connection lost · retrying (1/3)… No response after 30s; waiting up to 60s."
        );
        assert_eq!(retry_label("Something else"), "Something else");
    }

    #[test]
    fn finds_pull_request_links() {
        assert_eq!(
            pr_url(
                "Created https://github.com/a/b/pull/12.\nsee https://github.com/a/b/pull/13/files"
            ),
            Some("https://github.com/a/b/pull/13".into())
        );
        assert_eq!(pr_url("https://github.com/a/b/issues/3"), None);
    }

    #[test]
    fn edited_files_are_absolute_and_listed_once() {
        let entries = [
            write("t1", Path::new("src/a.rs"), None, "x"),
            write("t2", Path::new("/p/src/a.rs"), Some("x"), "y"),
            write("t3", Path::new("/p/b.rs"), None, "z"),
            // A file only a shell command made counts too.
            Entry::User {
                text: "generate it".into(),
                at: 1,
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: vec![ShellChange {
                    path: "/p/gen.rs".into(),
                    old: None,
                    new: "fn x() {}".into(),
                    added: 1,
                    removed: 0,
                }],
            },
        ]
        .map(Arc::new);
        assert_eq!(
            edited_files(&entries, Path::new("/p")),
            [
                PathBuf::from("/p/src/a.rs"),
                PathBuf::from("/p/b.rs"),
                PathBuf::from("/p/gen.rs")
            ]
        );
    }

    #[test]
    fn stage_says_what_it_staged() {
        assert_eq!(
            staged_notice(Ok(Vec::new())),
            (
                "Nothing this session changed is left to stage.".into(),
                false
            )
        );
        assert_eq!(
            staged_notice(Ok(vec!["a.rs".into()])),
            ("Staged 1 file this session changed: a.rs".into(), false)
        );
        assert_eq!(
            staged_notice(Err("not a repository".into())),
            ("Staging failed: not a repository".into(), true)
        );
    }

    #[test]
    fn continued_history_cannot_rewind_and_says_who_goes_on() {
        let mut running = write("t1", Path::new("/p/a.rs"), None, "x");
        if let Entry::Tool(t) = &mut running {
            t.status = ToolStatus::InProgress;
        }
        let earlier = [
            Entry::User {
                text: "fix it".into(),
                at: 1,
                elapsed_ms: None,
                message_id: Some("m1".into()),
                tokens: None,
                shell_changes: Vec::new(),
            },
            running,
            Entry::Agent {
                text: "on it".into(),
            },
        ]
        .map(Arc::new);
        let entries = continued_entries(earlier.into(), AgentKind::Claude);
        assert_eq!(entries.len(), 4);
        assert!(
            matches!(&*entries[0], Entry::User { text, message_id: None, .. } if text == "fix it")
        );
        assert!(matches!(&*entries[1], Entry::Tool(t) if t.status == ToolStatus::Failed));
        assert!(matches!(&*entries[2], Entry::Agent { text } if text == "on it"));
        assert!(
            matches!(&*entries[3], Entry::Notice { text, error: false, .. } if text == "Continued with Claude Code")
        );
    }

    #[test]
    fn a_saved_snapshot_shares_entries_and_a_change_copies_only_that_one() {
        let said = Arc::new(Entry::Agent { text: "hi".into() });
        let busy = Arc::new(Entry::Notice {
            text: "Working".into(),
            error: false,
            mark: Some(NoticeMark::Busy),
            places: Vec::new(),
        });
        let snapshot = vec![said, busy];
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.set_entries(snapshot.clone());
        assert!(Arc::ptr_eq(&t.entries[0], &snapshot[0]));
        // Clearing the busy mark copies that entry; the snapshot keeps its own.
        assert!(!Arc::ptr_eq(&t.entries[1], &snapshot[1]));
        assert!(matches!(&*t.entries[1], Entry::Notice { mark: None, .. }));
        assert!(matches!(
            &*snapshot[1],
            Entry::Notice {
                mark: Some(NoticeMark::Busy),
                ..
            }
        ));
        // An entry that needs no change stays shared when a session is continued.
        let continued = continued_entries(snapshot.clone(), AgentKind::Codex);
        assert!(Arc::ptr_eq(&continued[0], &snapshot[0]));
    }

    #[test]
    fn handoff_survives_a_reopen_and_older_transcripts_have_none() {
        let t: Transcript = serde_json::from_str(
            r#"{"version":1,"meta":{"agent":"claude","title":"","cwd":"/p","created":1,"updated":1},"entries":[],"handoff":"<handoff/>"}"#,
        )
        .unwrap();
        assert_eq!(t.handoff.as_deref(), Some("<handoff/>"));
        let old: Transcript =
            serde_json::from_str(r#"{"version":1,"meta":{"agent":"claude","title":"","cwd":"/p","created":1,"updated":1},"entries":[]}"#).unwrap();
        assert!(old.handoff.is_none());
        assert!(!serde_json::to_string(&old).unwrap().contains("handoff"));
    }

    #[test]
    fn subagents_survive_a_reopen_and_older_transcripts_have_none() {
        let t: Transcript = serde_json::from_str(
            r#"{"version":1,"meta":{"agent":"claude","title":"","cwd":"/p","created":1,"updated":1},"entries":[],
                "subagents":[{"id":"ab1","name":"Run tests","state":"running","started":5,"entries":[{"type":"agent","text":"ok"}]}]}"#,
        )
        .unwrap();
        assert_eq!(t.subagents.len(), 1);
        assert_eq!(t.subagents[0].state, SubagentState::Running);
        assert_eq!(t.subagents[0].entries.len(), 1);
        let old: Transcript =
            serde_json::from_str(r#"{"version":1,"meta":{"agent":"claude","title":"","cwd":"/p","created":1,"updated":1},"entries":[]}"#).unwrap();
        assert!(old.subagents.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("subagents"));
    }

    #[test]
    fn a_subagent_keeps_the_agent_call_that_started_it() {
        let read = |json: &str| -> SubagentRecord { serde_json::from_str(json).unwrap() };
        let r = read(
            r#"{"id":"child","name":"Explore","state":"completed","started":1,"call":"tool-1"}"#,
        );
        assert_eq!(r.call.as_deref(), Some("tool-1"));
        let back = serde_json::to_string(&r).unwrap();
        assert_eq!(read(&back).call.as_deref(), Some("tool-1"));
        // One standing alone has none, and saves none.
        let alone = read(r#"{"id":"child","name":"Explore","state":"completed","started":1}"#);
        assert!(alone.call.is_none());
        assert!(!serde_json::to_string(&alone).unwrap().contains("call"));
    }

    fn write(id: &str, path: &Path, old: Option<&str>, new: &str) -> Entry {
        let mut t = ToolCall {
            id: id.into(),
            title: String::new(),
            kind: "edit".into(),
            status: ToolStatus::Completed,
            content: vec![ToolContent::Diff {
                path: path.into(),
                old_text: old.map(Into::into),
                new_text: new.into(),
            }],
            locations: Vec::new(),
            raw_input: None,
            raw_output: None,
            added: 0,
            removed: 0,
            terminal_output: String::new(),
            terminal_dropped_lines: 0,
            exit_code: None,
            elapsed_ms: None,
            parent: None,
            tool_name: None,
            secret: None,
            images: Vec::new(),
        };
        recount(&mut t);
        Entry::Tool(t)
    }

    #[test]
    fn answered_password_hides_the_echo() {
        let Entry::Tool(mut t) = write("q", Path::new("a"), None, "hunter2") else {
            unreachable!()
        };
        t.raw_output = Some("User answered: hunter2".into());
        t.hide_answer();
        assert!(t.content.is_empty());
        assert_eq!(t.raw_output.as_deref(), Some("Answered"));
    }

    #[test]
    fn old_rewrites_count_only_what_changed() {
        let repo = std::env::temp_dir().join(format!("arakun-rewrites-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        let tracked: String = (1..=100).map(|i| format!("line {i}\n")).collect();
        std::fs::write(repo.join("a.txt"), &tracked).unwrap();
        let ok = crate::git::unpinned(&mut std::process::Command::new("sh"))
            .arg("-c")
            .arg("git init -q && git add a.txt && git -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@t commit -qm a")
            .current_dir(&repo)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let (a, b) = (repo.join("a.txt"), repo.join("new.txt"));
        let v2 = tracked.replace("line 50\n", "line 50 changed\n");
        let v3 = v2.replace("line 7\n", "line seven\n");
        let mut entries = [
            Entry::User {
                text: "go".into(),
                at: unix_now() + 5,
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            },
            // A rewrite of a tracked file, then an edit, then another rewrite.
            write("1", &a, None, &v2),
            write("2", &a, Some("line 1\n"), "first\n"),
            write("3", &a, None, &v3.replacen("line 1\n", "first\n", 1)),
            write("4", &b, None, "x\ny\n"),
        ]
        .map(Arc::new);
        fill_replaced_history(&mut entries, &repo);
        let counts: Vec<(u32, u32)> = entries[1..]
            .iter()
            .map(|e| match &**e {
                Entry::Tool(t) => (t.added, t.removed),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(counts, vec![(1, 1), (1, 1), (1, 1), (2, 0)]);
        let _ = std::fs::remove_dir_all(&repo);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn agent_reads_take_the_lines_asked_for() {
        let dir = scratch("agent-read");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\ntwo\nthree").unwrap();
        let read = |line, limit| read_text(&file, line, limit).unwrap();
        assert_eq!(read(None, None), "one\ntwo\nthree");
        assert_eq!(read(Some(2), None), "two\nthree");
        assert_eq!(read(Some(2), Some(1)), "two\n");
        assert_eq!(read(None, Some(2)), "one\ntwo\n");
        assert_eq!(read(Some(3), Some(5)), "three");
        assert_eq!(read(Some(9), None), "");
        assert_eq!(read(None, Some(0)), "");
        let params = json!({"path": "a.txt", "line": 0, "limit": 1});
        assert_eq!(read_file(&dir, None, &params).unwrap(), "one\n");
        let outside = json!({"path": "../elsewhere.txt"});
        assert!(read_file(&dir, None, &outside).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_reads_refuse_big_files_whole_but_not_in_parts() {
        let dir = scratch("agent-read-big");
        let file = dir.join("big.log");
        std::fs::write(&file, "first\nsecond\n").unwrap();
        // Sparse, so the test writes almost nothing.
        let f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        f.set_len(2 * READ_MAX as u64).unwrap();
        let whole = read_text(&file, None, None).unwrap_err().to_string();
        assert!(whole.contains("`line` and `limit`"), "{whole}");
        assert_eq!(read_text(&file, Some(2), Some(1)).unwrap(), "second\n");
        // The rest is one long line, too long to send even when asked for by lines.
        let part = read_text(&file, Some(3), Some(1)).unwrap_err().to_string();
        assert!(part.contains("`limit`"), "{part}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn agent_reads_refuse_what_is_not_a_file() {
        let dir = scratch("agent-read-fifo");
        let fifo = dir.join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success();
        assert!(made);
        // Opening the FIFO would wait for a writer forever.
        let err = read_text(&fifo, None, None).unwrap_err().to_string();
        assert!(err.contains("not a regular file"), "{err}");
        assert!(read_text(&dir, None, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_transcript_cut_off_mid_turn_reopens_with_its_tools_failed() {
        let dir = scratch("restore");
        let path = dir.join("s.json");
        let saved = |resume: bool| {
            let mut tool = match write("1", &dir.join("a.txt"), Some("a"), "b") {
                Entry::Tool(t) => t,
                _ => unreachable!(),
            };
            tool.status = ToolStatus::InProgress;
            let t = json!({
                "version": 1,
                "meta": {"agent": "claude", "title": "", "cwd": dir, "created": 1, "updated": 1},
                "entries": [Entry::Tool(tool)],
                "interrupted": true,
                "resume": resume,
            });
            std::fs::write(&path, t.to_string()).unwrap();
            Thread::read_restored(&path).unwrap().0
        };
        let t = saved(false);
        assert!(matches!(&*t.entries[0], Entry::Tool(t) if t.status == ToolStatus::Failed));
        assert!(
            matches!(&*t.entries[1], Entry::Notice { text, .. } if text.starts_with("Arakun closed"))
        );
        // `arakun restart` picks the turn up by itself, so there is nothing to say.
        let t = saved(true);
        assert_eq!(t.entries.len(), 1);
        // Saved before a restart said what it stopped.
        assert!(t.restart_note.is_none());
        assert!(Thread::read_restored(&dir.join("missing.json")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_restart_that_asked_is_not_named_as_stopped() {
        let call = |title: &str, command: Option<&str>| {
            let mut tool = match write("1", Path::new("/p/a"), None, "") {
                Entry::Tool(t) => t,
                _ => unreachable!(),
            };
            tool.title = title.into();
            tool.raw_input = command.map(|c| json!({ "command": c }));
            tool
        };
        assert!(runs_restart(&call("Restart", Some("arakun restart"))));
        assert!(runs_restart(&call(
            "x",
            Some("./target/debug/arakun restart --now")
        )));
        assert!(runs_restart(&call(
            "x",
            Some("cargo build && ~/bin/arakun restart")
        )));
        assert!(runs_restart(&call("`arakun restart`", None)));
        assert!(!runs_restart(&call("x", Some("arakun ls"))));
        assert!(!runs_restart(&call("x", Some("systemctl restart nginx"))));
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let mut asked = call("Restart Arakun", Some("arakun restart"));
        asked.status = ToolStatus::InProgress;
        let mut build = call("Build", Some("cargo build"));
        build.status = ToolStatus::InProgress;
        t.entries = vec![Arc::new(Entry::Tool(asked)), Arc::new(Entry::Tool(build))];
        assert_eq!(t.cut_off(), q(&["Build: cargo build"]));
    }

    #[test]
    fn a_restart_names_the_calls_it_cuts_off() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let call = |id: &str, title: &str, status: ToolStatus, command: Option<&str>| {
            let mut tool = match write(id, Path::new("/p/a"), None, "") {
                Entry::Tool(t) => t,
                _ => unreachable!(),
            };
            tool.title = title.into();
            tool.kind = "execute".into();
            tool.status = status;
            tool.raw_input = command.map(|c| json!({ "command": c }));
            tool
        };
        let mut child = call("sub", "Read a.rs", ToolStatus::InProgress, None);
        child.parent = Some("agent".into());
        t.entries = vec![
            Arc::new(Entry::Tool(call(
                "done",
                "ls",
                ToolStatus::Completed,
                Some("ls"),
            ))),
            Arc::new(Entry::Tool(call(
                "bg",
                "Run the checks",
                ToolStatus::Completed,
                Some("cargo test   --locked"),
            ))),
            Arc::new(Entry::Tool(call(
                "now",
                "`cargo build`",
                ToolStatus::InProgress,
                Some("cargo build"),
            ))),
            Arc::new(Entry::Tool(child)),
        ];
        t.tasks.update(&json!({
            "sessionUpdate": "async_task_spawned",
            "asyncTaskId": "task-1",
            "toolCallId": "bg",
        }));
        assert_eq!(
            t.cut_off(),
            q(&["Run the checks: cargo test --locked", "`cargo build`"])
        );
        // Once the background task ended, only the running call is left.
        t.tasks.update(&json!({
            "sessionUpdate": "async_task_state_update",
            "asyncTaskId": "task-1",
            "state": "completed",
        }));
        assert_eq!(t.cut_off(), q(&["`cargo build`"]));
    }

    fn woke(elapsed_ms: Option<u64>, tokens: Option<u64>) -> Entry {
        Entry::AutoTurn {
            at: 2,
            elapsed_ms,
            tokens,
            cause: None,
        }
    }

    #[test]
    fn a_turn_the_agent_took_by_itself_keeps_its_own_duration() {
        let user = Entry::User {
            text: "go".into(),
            at: 1,
            elapsed_ms: Some(7_000),
            message_id: None,
            tokens: Some(50),
            shell_changes: Vec::new(),
        };
        let agent = |t: &str| Entry::Agent { text: t.into() };
        let mut entries: Vec<Arc<Entry>> = [
            user.clone(),
            agent("on it"),
            woke(None, None),
            agent("done"),
        ]
        .into_iter()
        .map(Arc::new)
        .collect();
        assert!(close_auto_turn(&mut entries, 2, Some(12_000), 30));
        assert_eq!(*entries[2], woke(Some(12_000), Some(30)));
        // The prompt before it keeps what its own turn took.
        assert_eq!(*entries[0], user);
        assert_eq!(last_turn_ms(&entries), Some(12_000));
        // An index that moved touches nothing.
        assert!(!close_auto_turn(&mut entries, 0, Some(1), 0));
        assert!(!close_auto_turn(&mut entries, 9, Some(1), 0));
        assert_eq!((entries.len(), &*entries[0]), (4, &user));

        // A turn that left nothing leaves no entry either.
        entries.push(Arc::new(woke(None, None)));
        assert!(close_auto_turn(&mut entries, 4, Some(1_000), 0));
        assert_eq!(entries.len(), 4);
        assert_eq!(last_turn_ms(&entries), Some(12_000));

        // One that says what woke the agent stays, as its row.
        let said = |elapsed_ms| Entry::AutoTurn {
            at: 2,
            elapsed_ms,
            tokens: None,
            cause: Some("A scheduled wakeup fired".into()),
        };
        entries.push(Arc::new(said(None)));
        assert!(close_auto_turn(&mut entries, 4, Some(1_000), 0));
        assert_eq!(entries.len(), 5);
        assert_eq!(*entries[4], said(Some(1_000)));
    }

    #[test]
    fn a_plan_in_a_turn_the_agent_took_by_itself_is_its_own() {
        let user = Entry::User {
            text: "go".into(),
            at: 1,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        };
        let plan = Entry::Plan {
            entries: Vec::new(),
        };
        let mut entries: Vec<Arc<Entry>> = [user, plan.clone()].into_iter().map(Arc::new).collect();
        assert_eq!(turn_plan(&entries), Some(1));
        entries.push(Arc::new(woke(None, None)));
        assert_eq!(turn_plan(&entries), None);
        entries.push(Arc::new(plan));
        assert_eq!(turn_plan(&entries), Some(3));
    }

    #[test]
    fn an_auto_turn_survives_a_save() {
        let e = Entry::AutoTurn {
            at: 5,
            elapsed_ms: Some(3_000),
            tokens: None,
            cause: None,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v, json!({"type": "auto_turn", "at": 5, "elapsed_ms": 3000}));
        assert_eq!(serde_json::from_value::<Entry>(v).unwrap(), e);
        // What woke the agent is kept, and left out when there is none, so
        // a transcript saved before it reads the same.
        let woke = Entry::AutoTurn {
            at: 5,
            elapsed_ms: None,
            tokens: None,
            cause: Some("Agent \"cuota\" completed".into()),
        };
        let v = serde_json::to_value(&woke).unwrap();
        assert_eq!(v["cause"], "Agent \"cuota\" completed");
        assert_eq!(serde_json::from_value::<Entry>(v).unwrap(), woke);
    }

    #[test]
    fn a_long_command_is_cut_to_one_line() {
        let mut tool = match write("1", Path::new("/p/a"), None, "") {
            Entry::Tool(t) => t,
            _ => unreachable!(),
        };
        tool.title = "Run".into();
        tool.raw_input = Some(json!({ "command": format!("echo\n{}", "x".repeat(400)) }));
        let line = cut_off_line(&tool);
        assert!(!line.contains('\n'));
        assert_eq!(line.chars().count(), STOPPED_LINE + 1);
        assert!(line.ends_with('…'));
    }

    #[test]
    fn the_resume_prompt_says_what_the_restart_stopped() {
        assert_eq!(Thread::restart_note(&[], None), None);
        assert_eq!(resume_prompt(None), RESTARTED);
        let why = "It waited 10 minutes for running turns to finish, then restarted anyway.";
        assert_eq!(Thread::restart_note(&[], Some(why)).as_deref(), Some(why));
        let note = Thread::restart_note(&q(&["Run the checks: cargo test"]), None).unwrap();
        let prompt = resume_prompt(Some(&note));
        assert!(prompt.starts_with(RESTARTED));
        assert!(prompt.contains("restart stopped them, unless you started them detached"));
        assert!(prompt.ends_with("\n- Run the checks: cargo test"));
        let both = Thread::restart_note(&q(&["a"]), Some(why)).unwrap();
        assert!(both.starts_with(why) && both.ends_with("- a"));
    }

    fn q(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn prompts_sent_now_keep_their_order_and_go_first() {
        let (mut queue, mut urgent) = (q(&["later"]), 0);
        put_next(&mut queue, &mut urgent, "first".into());
        // A second interrupt before the turn stopped must not replace the first.
        put_next(&mut queue, &mut urgent, "second".into());
        assert_eq!(queue, q(&["first", "second", "later"]));
        assert_eq!(urgent, 2);
    }

    #[test]
    fn prompts_sent_now_go_through_a_paused_queue() {
        let (mut queue, mut urgent) = (q(&["now", "waiting"]), 1);
        assert_eq!(
            take_next(&mut queue, &mut urgent, true).as_deref(),
            Some("now")
        );
        assert_eq!(take_next(&mut queue, &mut urgent, true), None);
        assert_eq!(queue, q(&["waiting"]));
        assert_eq!(
            take_next(&mut queue, &mut urgent, false).as_deref(),
            Some("waiting")
        );
    }

    #[test]
    fn a_queued_prompt_is_found_after_the_queue_moved() {
        let queue = q(&["a", "b", "c"]);
        assert_eq!(queued_at(&queue, 1, "b"), Some(1));
        // The one in front went before the click got there.
        assert_eq!(queued_at(&queue[1..], 1, "b"), Some(0));
        // Gone already: nothing else is taken in its place.
        assert_eq!(queued_at(&queue, 1, "d"), None);
        assert_eq!(queued_at(&[], 0, "a"), None);
    }

    fn tool_entry(id: &str, kind: &str, raw: Option<&str>, terminal: &str) -> Entry {
        use serde_json::json;
        Entry::Tool(
            serde_json::from_value(json!({
                "id": id,
                "title": id,
                "kind": kind,
                "status": "in_progress",
                "raw_output": raw,
                "terminal_output": terminal,
            }))
            .expect("a tool call"),
        )
    }

    #[test]
    fn a_pull_request_is_found_in_what_the_agent_or_a_tool_printed() {
        let agent = Entry::Agent {
            text: "Opened https://github.com/a/b/pull/7".into(),
        };
        assert_eq!(
            pr_in_entry(&agent).as_deref(),
            Some("https://github.com/a/b/pull/7")
        );
        let printed = tool_entry(
            "t1",
            "execute",
            Some("see https://github.com/a/b/pull/8"),
            "",
        );
        assert_eq!(
            pr_in_entry(&printed).as_deref(),
            Some("https://github.com/a/b/pull/8")
        );
        let terminal = tool_entry("t2", "execute", None, "done https://github.com/a/b/pull/9");
        assert_eq!(
            pr_in_entry(&terminal).as_deref(),
            Some("https://github.com/a/b/pull/9")
        );
        let quiet = tool_entry("t3", "read", Some("no links"), "");
        assert_eq!(pr_in_entry(&quiet), None);
        let user = Entry::User {
            text: "https://github.com/a/b/pull/10".into(),
            at: 0,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        };
        assert_eq!(pr_in_entry(&user), None);
    }

    #[test]
    fn the_longest_running_tool_is_the_one_started_first() {
        use std::time::Duration;
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        assert!(t.longest_tool().is_none());
        t.entries
            .push(Arc::new(tool_entry("new", "edit", None, "")));
        t.entries
            .push(Arc::new(tool_entry("old", "read", None, "")));
        t.tool_index.insert("new".into(), 0);
        t.tool_index.insert("old".into(), 1);
        let now = Instant::now();
        let before = now.checked_sub(Duration::from_secs(5)).unwrap();
        t.tool_started.insert("new".into(), now);
        t.tool_started.insert("old".into(), before);
        assert_eq!(t.longest_tool(), Some(("read", before)));
        // A call with no known entry says so as "other".
        t.tool_started.remove("old");
        t.tool_started.insert("ghost".into(), before);
        assert_eq!(t.longest_tool(), Some(("other", before)));
    }

    #[test]
    fn a_call_that_ended_keeps_how_long_it_ran() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.entries
            .push(Arc::new(tool_entry("a", "execute", None, "")));
        t.tool_index.insert("a".into(), 0);
        let before = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        t.tool_started.insert("a".into(), before);
        let ran = |t: &Thread| match &*t.entries[0] {
            Entry::Tool(t) => t.elapsed_ms,
            _ => None,
        };
        t.clock_tool("a", ToolStatus::InProgress);
        assert_eq!(ran(&t), None);
        t.clock_tool("a", ToolStatus::Completed);
        let first = ran(&t);
        assert!(first.is_some_and(|ms| (5000..60_000).contains(&ms)));
        // A later update of the same call does not start it over.
        t.clock_tool("a", ToolStatus::Completed);
        assert_eq!(ran(&t), first);
    }

    /// The settings Claude's adapter reports for a session on these values. It
    /// lists the model a session is on, also one the list otherwise leaves out.
    #[cfg(target_os = "linux")]
    fn reported(model: &str, effort: &str, mode: &str) -> Value {
        let option = |id: &str, category: &str, current: &str, others: &[&str]| {
            let options: Vec<Value> = std::iter::once(&current)
                .chain(others)
                .map(|v| json!({"value": v, "name": v}))
                .collect();
            json!({"id": id, "category": category, "type": "select",
                   "currentValue": current, "options": options})
        };
        json!({"configOptions": [
            option("model", "model", model, &["default", "opus"]),
            option("effort", "thought_level", effort, &["default", "low"]),
            option("mode", "mode", mode, &["default", "plan"]),
        ]})
    }

    /// Claude's adapter resumes a session on the model `settings.json` names,
    /// the default effort and the mode of the last prompt. So does this stand-in,
    /// which notes what it is asked for.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_resumed_session_is_set_as_it_was_before_its_first_prompt() {
        use std::sync::Mutex;

        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = asked.clone();
        let (conn, rx) = Connection::in_process(AgentKind::Codex, move |rx, out| {
            let mut now = ["opus", "default", "plan"].map(String::from);
            while let Ok(line) = rx.recv() {
                let msg: Value = serde_json::from_str(&line).unwrap();
                let p = &msg["params"];
                let result = match msg["method"].as_str().unwrap_or_default() {
                    "initialize" => json!({"agentCapabilities": {
                        "sessionCapabilities": {"resume": {}},
                    }}),
                    "session/resume" => reported(&now[0], &now[1], &now[2]),
                    "session/set_config_option" => {
                        // A subagent says what it runs on.
                        let mut update = reported("sonnet", "default", "plan");
                        update["sessionUpdate"] = "config_option_update".into();
                        update["_meta"] = json!({"claudeCode": {"parentToolUseId": "agent"}});
                        out(json!({"jsonrpc": "2.0", "method": "session/update",
                                   "params": {"sessionId": "s", "update": update}}));
                        // Long enough to see what a save would keep meanwhile.
                        std::thread::sleep(Duration::from_millis(30));
                        let value = p["value"].as_str().unwrap();
                        log.lock().unwrap().push(value.into());
                        let ids = ["model", "effort", "mode"];
                        let at = ids.iter().position(|id| p["configId"] == *id).unwrap();
                        now[at] = value.into();
                        reported(&now[0], &now[1], &now[2])
                    }
                    "session/prompt" => {
                        log.lock().unwrap().push("the prompt".into());
                        json!({"stopReason": "end_turn"})
                    }
                    _ => continue,
                };
                out(json!({"jsonrpc": "2.0", "id": msg["id"], "result": result}));
            }
        })
        .unwrap();

        gpui_platform::headless().run(move |cx| {
            let mut before = Thread::new(AgentKind::Codex, "/p".into(), None);
            before.session_id = Some("s".into());
            before.apply_session_state(&reported("haiku", "low", "default"));
            let saved = serde_json::to_string(&before.meta()).unwrap();
            let thread = cx.new(|cx| {
                let saved = serde_json::from_str(&saved).unwrap();
                let mut t = Thread::new(AgentKind::Codex, "/p".into(), Some(saved));
                t.suppress_replay = true;
                t.queue.push("go on".into());
                t.set_up(conn, rx, cx);
                t
            });
            cx.spawn(async move |cx| {
                // Five seconds at most: the check below says what is missing then.
                for _ in 0..1000 {
                    cx.background_executor()
                        .timer(Duration::from_millis(5))
                        .await;
                    let ended = thread.update(cx, |t, _| {
                        assert_eq!(t.meta().settings, before.meta().settings);
                        t.status == ThreadStatus::Idle && t.last_prompt.is_some()
                    });
                    if ended {
                        break;
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert_eq!(
            *asked.lock().unwrap(),
            ["haiku", "low", "default", "the prompt"]
        );
    }

    /// The wait for a usage limit, on a real thread in a headless app: one app
    /// per process, so every case is in this one test.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_turn_the_usage_limit_ended_waits_and_continues() {
        use super::limit_wait;
        use gpui::AppContext as _;
        use serde_json::json;
        use std::cell::Cell;
        use std::rc::Rc;

        let hit = || {
            let reset = unix_now() + 3600;
            Ok(
                json!({"stopReason": "end_turn", "_meta": {"jetbrains": {"air": {"sessionFailure": {
                    "category": "limit", "severity": "error", "actions": [],
                    "title": "You've hit your session limit · resets 9:35pm", "resetsAt": reset,
                }}}}}),
            )
        };
        let done = Rc::new(Cell::new(false));
        let finished = done.clone();
        gpui_platform::headless().run(move |cx| {
            let thread = cx.new(|_| {
                let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
                t.status = ThreadStatus::Working;
                t
            });
            let dropped = Rc::new(Cell::new(0));
            let count = dropped.clone();
            cx.subscribe(&thread, move |_, ev, _| {
                if matches!(ev, ThreadEvent::LimitWaitDropped) {
                    count.set(count.get() + 1);
                }
            })
            .detach();
            let stopped_turn = |cx: &mut gpui::App| {
                thread.update(cx, |t, cx| {
                    t.status = ThreadStatus::Working;
                    t.finish_turn(hit(), cx);
                })
            };

            // The limit ends the turn: it waits, says when, and the
            // adapter's own time leaves the failure.
            stopped_turn(cx);
            thread.update(cx, |t, _| {
                assert!(t.limit_due().is_some());
                let notices: Vec<_> = t
                    .entries
                    .iter()
                    .filter_map(|e| match &**e {
                        Entry::Notice { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(notices[0], "You've hit your session limit");
                assert!(notices[1].contains("continues this turn at"), "{notices:?}");
            });

            // Stop ends it, pauses the queue, and lets the chains go.
            thread.update(cx, |t, cx| {
                t.queue.push("next".into());
                t.cancel(cx);
                assert!(t.limit_due().is_none());
                assert!(t.queue_paused);
            });

            // Reports of other sessions wait with it, in one prompt.
            thread.update(cx, |t, cx| {
                let report = |q: &str| q.starts_with("report");
                t.status = ThreadStatus::Idle;
                (t.queue, t.queue_paused) = (Vec::new(), false);
                assert!(!t.queue_if_busy("report 0", report, cx), "it can go now");
                for busy in [ThreadStatus::NeedsInput, ThreadStatus::Working] {
                    t.status = busy;
                    assert!(t.queue_if_busy("report 0", report, cx));
                    t.queue.clear();
                }
                t.finish_turn(hit(), cx);
                assert!(t.queue_if_busy("report 1", report, cx));
                assert!(t.queue_if_busy("report 2", report, cx));
                assert_eq!(t.queue, q(&["report 1\n\nreport 2"]));
                assert!(t.limit_due().is_some(), "only the user ends the wait");
                t.queue.clear();
            });

            // A message of the user's goes instead, and starts the count over.
            stopped_turn(cx);
            thread.update(cx, |t, cx| {
                t.limit_continues = 2;
                t.send("go on".into(), cx);
                assert!(t.limit_due().is_none());
                assert_eq!(t.limit_continues, 0);
            });

            // A stop with nothing queued holds the reports that come after
            // it, paused; the user's next message sends them.
            thread.update(cx, |t, cx| {
                let report = |q: &str| q.starts_with("report");
                let waiting = std::mem::take(&mut t.queue);
                t.status = ThreadStatus::Working;
                t.cancel(cx);
                assert!(t.on_hold() && !t.queue_paused);
                t.status = ThreadStatus::Idle;
                assert!(t.queue_if_busy("report 3", report, cx));
                assert!(t.queue_if_busy("report 4", report, cx));
                assert_eq!(t.queue, q(&["report 3\n\nreport 4"]));
                assert!(t.queue_paused && t.on_hold());
                // Not connected here, so the message waits behind them.
                t.send("go on".into(), cx);
                assert!(!t.on_hold() && !t.queue_paused);
                assert_eq!(t.queue.len(), 2);
                t.queue.clear();
                // Resume ends the hold too.
                t.hold(cx);
                assert!(t.queue_if_busy("report 5", report, cx));
                t.resume_queue(cx);
                assert!(!t.on_hold() && !t.queue_paused);
                t.queue = waiting;
            });

            // A rewind ends it: the turn it would continue is undone, its
            // files put back.
            stopped_turn(cx);
            thread.update(cx, |t, cx| {
                t.native.rewind = Some(super::native::RewindPlan {
                    entry: 0,
                    message_id: "m".into(),
                    text: "go on".into(),
                    restore: Vec::new(),
                    delete: Vec::new(),
                    evicted: Vec::new(),
                    loading: false,
                    running: false,
                    checkpoint: None,
                    in_place: true,
                });
                t.confirm_rewind(cx);
                assert!(t.limit_due().is_none());
            });

            // At the reset it continues by itself, once: here the agent is
            // not connected, so the prompt waits for it.
            thread.update(cx, |t, cx| {
                t.status = ThreadStatus::Idle;
                t.wait_for_limit(limit_wait::Next::Wait { due: unix_now() }, cx);
            });
            let (thread, finished) = (thread.clone(), finished.clone());
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                thread.update(cx, |t, _| {
                    assert!(t.limit_due().is_none());
                    assert_eq!(t.rethink.as_deref(), Some(limit_wait::PROMPT));
                    assert_eq!(t.limit_continues, 1);
                    // Stop drops the continuation held for later too.
                });
                thread.update(cx, |t, cx| t.cancel(cx));
                thread.update(cx, |t, _| assert_eq!(t.rethink, None));
                assert_eq!(dropped.get(), 3, "Stop, the rewind and the held prompt");
                finished.set(true);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(done.get(), "the app quit before the timer ran");
    }

    #[test]
    fn a_transcript_that_cannot_be_read_is_not_saved_over() {
        use crate::stored::{Problem, tests::kept, turn_away, write};
        let dir = scratch("transcript-unread");
        let problem = |path: &Path| {
            let e = Thread::read_transcript(path).err().unwrap();
            e.downcast::<Problem>().unwrap()
        };
        // Of a newer format: it stays, and the session's saves are refused.
        let path = dir.join("newer.json");
        let newer = r#"{"version": 2, "said": []}"#;
        std::fs::write(&path, newer).unwrap();
        let why = problem(&path);
        assert!(matches!(why, Problem::Newer));
        turn_away(&path, &why);
        assert!(write(&path, b"{}").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        // Torn: a copy stays beside the new one.
        let path = dir.join("torn.json");
        std::fs::write(&path, r#"{"version": 1, "ent"#).unwrap();
        let why = problem(&path);
        assert!(matches!(why, Problem::Unreadable(_)));
        turn_away(&path, &why);
        write(&path, b"{}").unwrap();
        assert_eq!(kept(&path).as_deref(), Some(r#"{"version": 1, "ent"#));
        let _ = std::fs::remove_dir_all(dir);
    }
}
