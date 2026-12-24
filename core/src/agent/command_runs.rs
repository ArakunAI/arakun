//! The commands an agent ran in a session and how each ended, from its tool
//! calls. The Changes panel lists them, so a person can see whether the tests
//! passed without reading the transcript.

use std::sync::Arc;

use super::{Entry, ToolCall, ToolStatus};

/// How a finished command ended, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandEnd {
    Failed,
    /// The agent did not say, or the command went on in the background.
    Unknown,
    Passed,
}

/// A finished command: its place in the session's entries, and how it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandRun {
    pub entry: usize,
    pub end: CommandEnd,
}

/// The finished commands of a session: the failed ones, then the others,
/// each with the newest first.
pub fn command_runs(entries: &[Arc<Entry>]) -> Vec<CommandRun> {
    let mut runs: Vec<CommandRun> = entries
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(entry, e)| match &**e {
            Entry::Tool(t) => command_end(t).map(|end| CommandRun { entry, end }),
            _ => None,
        })
        .collect();
    // Stable: the newest stay first on both sides.
    runs.sort_by_key(|r| r.end != CommandEnd::Failed);
    runs
}

/// How the command `t` ran ended, or `None` when it is no command or still
/// runs.
fn command_end(t: &ToolCall) -> Option<CommandEnd> {
    if t.kind != "execute" {
        return None;
    }
    t.command()?;
    match (t.status, t.exit_code) {
        (ToolStatus::Pending | ToolStatus::InProgress, _) => None,
        (_, Some(code)) if code != 0 => Some(CommandEnd::Failed),
        (ToolStatus::Failed, _) => Some(CommandEnd::Failed),
        // Claude Code answers at once for a command it leaves running.
        _ if t.input("run_in_background") == Some(&serde_json::Value::Bool(true)) => {
            Some(CommandEnd::Unknown)
        }
        (ToolStatus::Completed, Some(_)) => Some(CommandEnd::Passed),
        (ToolStatus::Completed, None) => Some(CommandEnd::Unknown),
    }
}

impl ToolCall {
    fn input(&self, name: &str) -> Option<&serde_json::Value> {
        self.raw_input.as_ref()?.get(name)
    }

    /// The shell command it runs, when its input says.
    pub fn command(&self) -> Option<String> {
        let command = match self.input("command").or_else(|| self.input("cmd"))? {
            serde_json::Value::String(s) => s.trim().to_string(),
            serde_json::Value::Array(parts) => parts
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            _ => return None,
        };
        (!command.is_empty()).then_some(command)
    }

    /// The folder its input names to run the command in.
    pub fn command_folder(&self) -> Option<&str> {
        ["cwd", "workdir"]
            .iter()
            .find_map(|name| self.input(name)?.as_str())
            .filter(|f| !f.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(status: &str, exit_code: Option<i64>, input: serde_json::Value) -> Arc<Entry> {
        let v = json!({
            "id": "t", "title": "Run", "kind": "execute", "status": status,
            "raw_input": input, "exit_code": exit_code,
        });
        Arc::new(Entry::Tool(serde_json::from_value(v).unwrap()))
    }

    fn cmd() -> serde_json::Value {
        json!({ "command": "cargo test" })
    }

    #[test]
    fn a_command_without_an_exit_code_never_counts_as_passed() {
        let end = |status, code, input| {
            command_runs(&[call(status, code, input)])
                .first()
                .map(|r| r.end)
        };
        assert_eq!(end("completed", Some(0), cmd()), Some(CommandEnd::Passed));
        assert_eq!(end("completed", None, cmd()), Some(CommandEnd::Unknown));
        // Some agents complete a call whose command failed.
        assert_eq!(end("completed", Some(101), cmd()), Some(CommandEnd::Failed));
        assert_eq!(end("failed", None, cmd()), Some(CommandEnd::Failed));
        assert_eq!(end("failed", Some(0), cmd()), Some(CommandEnd::Failed));
        let left = json!({ "command": "npm run dev", "run_in_background": true });
        assert_eq!(end("completed", Some(0), left), Some(CommandEnd::Unknown));
        // Still running, or not a command.
        assert_eq!(end("in_progress", None, cmd()), None);
        assert_eq!(end("completed", Some(0), json!({ "url": "x" })), None);
    }

    #[test]
    fn failed_commands_come_first_and_the_newest_before_older_ones() {
        let entries = [
            call("completed", Some(1), cmd()),
            call("completed", Some(0), cmd()),
            Arc::new(Entry::Agent { text: "hi".into() }),
            call("completed", Some(2), cmd()),
            call("completed", None, cmd()),
        ];
        let order: Vec<usize> = command_runs(&entries).iter().map(|r| r.entry).collect();
        assert_eq!(order, [3, 0, 4, 1]);
    }

    #[test]
    fn a_command_is_read_from_a_line_or_its_words_and_may_name_a_folder() {
        let tool = |input| match &*call("completed", Some(0), input) {
            Entry::Tool(t) => t.clone(),
            _ => unreachable!(),
        };
        let t = tool(json!({ "cmd": ["bash", "-lc", "ls"], "workdir": "/w/mobile" }));
        assert_eq!(t.command().as_deref(), Some("bash -lc ls"));
        assert_eq!(t.command_folder(), Some("/w/mobile"));
        let t = tool(json!({ "command": " " }));
        assert_eq!((t.command(), t.command_folder()), (None, None));
    }
}
