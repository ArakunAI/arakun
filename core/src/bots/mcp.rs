//! Talks to MCP services through Claude Code without a model: which ones the
//! person has, what each tool says of itself, and one exact call. Claude Code
//! holds the sign-ins of its claude.ai connectors and of the servers in
//! `~/.claude.json`, so Arakun needs none of its own.
//!
//! It is the control protocol the Agent SDK speaks with `claude --print
//! --input-format stream-json`. No message is ever sent, so nothing here
//! costs a turn.

use std::io::{BufRead as _, Write as _};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::service::{Account, Service, State, Tool};
use crate::platform::ProcessTree;

/// How long Claude Code and the services get to connect.
const CONNECT: Duration = Duration::from_secs(30);
/// How long the claude.ai connectors get to show up in the list at all.
const APPEAR: Duration = Duration::from_secs(4);
/// How long one call may take.
const CALL: Duration = Duration::from_secs(5 * 60);
const POLL: Duration = Duration::from_millis(200);
/// How much of an answer is kept.
const ANSWER_MAX: usize = 1500;

/// The MCP servers of the person's own `~/.claude.json`, by name, as Claude
/// Code takes them. They may hold keys: never log or save them.
pub fn own_servers() -> Map<String, Value> {
    // A development build can be pointed at made-up services.
    let test = std::env::var_os("ARAKUN_CLAUDE_STATE").filter(|_| cfg!(debug_assertions));
    let file = test.map_or_else(
        || crate::platform::home().join(".claude.json"),
        std::path::PathBuf::from,
    );
    let state: Value = crate::durable::load_json(file).unwrap_or_default();
    match &state["mcpServers"] {
        Value::Object(all) => all.clone(),
        _ => Map::new(),
    }
}

/// Every service the person has, connected or not. Blocking, seconds.
pub fn look() -> Result<Vec<Service>, String> {
    let mut claude = Claude::start(true)?;
    let own = own_servers();
    if !own.is_empty() {
        // Answers once each connected or failed.
        claude.ask(
            json!({"subtype": "mcp_set_servers", "servers": own}),
            CONNECT,
        )?;
    }
    let from = Instant::now();
    loop {
        let all = claude.status()?;
        let waits = all.iter().any(|s| s.state == State::Connecting);
        let bare = !all.iter().any(|s| s.account == Account::Claude);
        let late = from.elapsed();
        if late > CONNECT || !waits && (!bare || late > APPEAR) {
            return Ok(all);
        }
        std::thread::sleep(POLL);
    }
}

/// Calls `tool` of `service` with exactly `args`: what it answered, or why it
/// failed. Blocking.
pub fn call(service: &str, account: Account, tool: &str, args: &Value) -> Result<String, String> {
    let mut claude = Claude::start(account == Account::Claude)?;
    if account != Account::Claude {
        let server = own_servers()
            .remove(service)
            .ok_or_else(|| format!("{service} is no longer in Claude Code"))?;
        let servers = json!({"subtype": "mcp_set_servers", "servers": {service: server}});
        claude.ask(servers, CONNECT)?;
    }
    let from = Instant::now();
    loop {
        let all = claude.status()?;
        match all.into_iter().find(|s| s.name == service).map(|s| s.state) {
            Some(State::Connected) => break,
            Some(State::NeedsSignIn) => {
                return Err(format!(
                    "{service} needs you to sign in again in Claude Code"
                ));
            }
            Some(State::Failed) => return Err(format!("{service} did not connect")),
            Some(State::Connecting) | None if from.elapsed() < CONNECT => {
                std::thread::sleep(POLL);
            }
            Some(State::Connecting) => return Err(format!("{service} took too long to connect")),
            None => return Err(format!("{service} is no longer in Claude Code")),
        }
    }
    let tool = super::service::full_name(service, tool);
    let said = claude.ask(
        json!({"subtype": "mcp_call", "tool": tool, "arguments": args}),
        CALL,
    )?;
    read_answer(&said)
}

/// What a tool answered in words, or why it says it failed.
pub(super) fn read_answer(said: &Value) -> Result<String, String> {
    let text = answer(said);
    match said["isError"].as_bool() {
        Some(true) => Err(text),
        _ => Ok(text),
    }
}

/// The words of a tool's answer.
fn answer(said: &Value) -> String {
    let parts: Vec<&str> = said["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["text"].as_str())
        .collect();
    let all = parts.join("\n");
    let mut text: String = all.trim().chars().take(ANSWER_MAX).collect();
    if all.trim().chars().count() > ANSWER_MAX {
        text.push('…');
    }
    text
}

/// What `mcp_status` says, without what Arakun does not use.
fn read_status(said: &Value) -> Vec<Service> {
    let servers = said["mcpServers"].as_array().into_iter().flatten();
    servers
        .filter_map(|s| {
            let tools = s["tools"].as_array().into_iter().flatten();
            Some(Service {
                name: s["name"].as_str()?.to_string(),
                account: match s["scope"].as_str() {
                    Some("claudeai") => Account::Claude,
                    _ => Account::Computer,
                },
                state: match s["status"].as_str() {
                    Some("connected") => State::Connected,
                    Some("pending") => State::Connecting,
                    Some("needs-auth") => State::NeedsSignIn,
                    _ => State::Failed,
                },
                tools: tools
                    .filter_map(|t| {
                        let says = |k: &str| t["annotations"][k].as_bool() == Some(true);
                        Some(Tool {
                            name: t["name"].as_str()?.to_string(),
                            reads: says("readOnly"),
                            deletes: says("destructive"),
                        })
                    })
                    .collect(),
                ..Service::default()
            })
        })
        .collect()
}

/// A `claude` that only answers control requests, gone when dropped.
struct Claude {
    child: Child,
    tree: ProcessTree,
    input: Option<ChildStdin>,
    lines: Receiver<Value>,
    asked: u32,
}

impl Claude {
    /// `account`: with the connectors of the person's claude.ai account.
    fn start(account: bool) -> Result<Claude, String> {
        let bin = crate::agent::claude_code_binary()
            .ok_or("Claude Code was not found on this computer")?;
        // Nothing of the person's profile but the services: no hooks and no
        // plugins, which would start programs of their own.
        let settings = json!({
            "disableAllHooks": true,
            "disableClaudeAiConnectors": !account,
        });
        let mut cmd = crate::platform::command(bin);
        cmd.args(["--print", "--verbose"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .args(["--setting-sources", "project,local"])
            .args(["--settings", &settings.to_string()])
            .env("PATH", crate::agent::child_path_env())
            .env_remove("CLAUDECODE")
            .env_remove(super::gate::HELD_VAR)
            .env_remove(super::gate::NO_CONNECTORS_VAR)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // A folder with no project of its own around it.
        let root = super::store::root();
        if root.is_dir() {
            cmd.current_dir(root);
        }
        ProcessTree::prepare(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not start Claude Code: {e}"))?;
        let tree = ProcessTree::adopt(&child);
        let out = child.stdout.take().expect("piped");
        let input = child.stdin.take();
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if v["type"] == "control_response" && tx.send(v["response"].clone()).is_err() {
                    break;
                }
            }
        });
        let mut claude = Claude {
            child,
            tree,
            input,
            lines,
            asked: 0,
        };
        claude.ask(json!({"subtype": "initialize"}), CONNECT)?;
        Ok(claude)
    }

    fn status(&mut self) -> Result<Vec<Service>, String> {
        let said = self.ask(json!({"subtype": "mcp_status"}), CONNECT)?;
        Ok(read_status(&said))
    }

    fn ask(&mut self, request: Value, limit: Duration) -> Result<Value, String> {
        self.asked += 1;
        let id = format!("arakun-{}", self.asked);
        let line = json!({"type": "control_request", "request_id": id, "request": request});
        let ended = || "Claude Code stopped before it answered".to_string();
        let input = self.input.as_mut().ok_or_else(ended)?;
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .map_err(|_| ended())?;
        let until = Instant::now() + limit;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let mut said = match self.lines.recv_timeout(left) {
                Ok(v) => v,
                Err(RecvTimeoutError::Timeout) => {
                    return Err("Claude Code took too long to answer".into());
                }
                Err(RecvTimeoutError::Disconnected) => return Err(ended()),
            };
            if said["request_id"] != id.as_str() {
                continue;
            }
            return match said["subtype"].as_str() {
                Some("success") => Ok(said["response"].take()),
                _ => Err(said["error"]
                    .as_str()
                    .unwrap_or("Claude Code refused it")
                    .to_string()),
            };
        }
    }
}

impl Drop for Claude {
    fn drop(&mut self) {
        self.tree.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_that_says_nothing_of_itself_neither_reads_nor_deletes() {
        let said = json!({"mcpServers": [
            {"name": "claude.ai Slack", "status": "connected", "scope": "claudeai",
             "config": {"url": "https://x"}, "tools": [
                {"name": "search", "annotations": {"readOnly": true}},
                {"name": "send", "annotations": {}},
                {"name": "archive"},
                {"name": "delete", "annotations": {"destructive": true}},
            ]},
            {"name": "notes", "status": "needs-auth", "scope": "dynamic"},
            {"name": "gone", "status": "failed", "scope": "dynamic"},
        ]});
        let all = read_status(&said);
        let flags: Vec<_> = all[0].tools.iter().map(|t| (t.reads, t.deletes)).collect();
        assert_eq!(
            flags,
            [(true, false), (false, false), (false, false), (false, true)]
        );
        assert_eq!(all[0].account, Account::Claude);
        assert_eq!(all[1].account, Account::Computer);
        assert_eq!(all[1].state, State::NeedsSignIn);
        assert_eq!(all[2].state, State::Failed);
    }

    #[test]
    fn an_answer_is_its_words() {
        let said = json!({"content": [
            {"type": "text", "text": "Sent"},
            {"type": "image", "data": "…"},
            {"type": "text", "text": "to Ana "},
        ]});
        assert_eq!(answer(&said), "Sent\nto Ana");
        let long = json!({"content": [{"type": "text", "text": "á".repeat(ANSWER_MAX + 1)}]});
        assert!(answer(&long).ends_with('…'));
    }
}
