//! Coding agents (Claude Code, Droid) driven over JSON-RPC 2.0 on the agent's
//! stdio: ACP, the Agent Client Protocol, for Claude, and Factory's native
//! `stream-jsonrpc` for Droid (`ARAKUN_DROID_ACP=1` puts Droid on ACP as well).
//! [`Thread`] owns one agent process and one session; [`ThreadView`] renders its
//! transcript.

pub mod agent_files;
pub(crate) mod anthropic;
pub mod attach;
pub mod auth;
pub mod caller;
pub mod catalog;
pub mod chart;
pub mod claude_auth;
pub mod claude_ext;
pub mod cli_login;
pub mod cliproxy;
mod command_runs;
pub mod context_fix;
pub mod devin_plan;
pub mod diff;
pub mod extensions;
mod focus;
mod kind;
mod knobs;
pub(crate) mod launch;
pub mod ledger;
pub(crate) mod limit_wait;
pub mod log;
mod loops;
pub mod markdown;
pub mod marketplace;
pub mod mirror;
pub mod model_search;
pub mod notes;
pub mod opencode_plan;
pub mod plan;
pub mod plan_block;
pub mod plugins;
pub mod publishers;
pub mod recap;
pub mod registry;
mod rpc;
pub mod sandbox;
pub mod saved;
pub mod saved_secret;
mod search;
pub mod seats;
pub mod secret;
pub mod secret_reads;
mod selection;
mod session_list;
mod shell_diff;
pub mod skills_sh;
pub mod subagent_list;
pub mod subagent_trail;
pub mod swarm;
mod tasks;
mod thread;
mod view;
pub(crate) mod web;
pub mod workers_ai;

pub use command_runs::{CommandEnd, CommandRun, command_runs};
pub use focus::Focus;
pub use kind::{AgentKind, RegistryId};
pub use launch::{
    adapter_install, agy_bin, antigravity_env_key, antigravity_signed_in, child_path_env,
    claude_cli, claude_code_binary, codex_cli, codex_env_key, codex_sign_in, devin_bin,
    devin_env_key, devin_signed_in, droid_bin, grok_bin, grok_env_key, grok_signed_in,
    install_adapter, login_command, login_shell_line, logout_command, opencode_all_models,
    opencode_bin, opencode_go_login_command, opencode_models, opencode_providers, runnable,
    shell_line, which,
};
pub use markdown::{copy_with_feedback, was_copied};
pub use selection::{TextMap, mark_color};
pub use shell_diff::ShellChange;
pub use thread::{
    AUTOMATION_WAIT, AgentPlace, AskUserRequest, Backend, CheckAnswer, Choice, ConfigOption, Entry,
    FailedAt, Folder, LiveWork, ModelInfo, NativeSettings, NoticeMark, NoticePlace,
    PermissionOption, PermissionRequest, PlanEntry, PlanLimit, PlanStatus, Question, RemoteAction,
    Restored, RewindPlan, SessionMeta, Setting, SettingOption, SpecPlan, Subagent, SubagentRecord,
    SubagentState, Thread, ThreadEvent, ThreadStatus, ToolCall, ToolContent, ToolStatus,
    Transcript, Usage, acp_label, acp_option, acp_setting_options, apply_setting, edited_files,
    effort_name, fmt_cost, fmt_count, last_turn_ms, open_step, setting_label, setting_options,
    staged_notice,
};
pub use view::{
    KeychainStep, SwarmSeen, ThreadView, ThreadViewEvent, TicketNow, WorkerSeen, permission_asks,
    standing_mark,
};
pub use view::{fmt_elapsed, thumb_size};

/// The variable that tells an agent's tools which Arakun session they run
/// in. `arakun agent new` sends it, and the session it starts remembers it
/// as its opener.
pub const SESSION_VAR: &str = "ARAKUN_SESSION";
