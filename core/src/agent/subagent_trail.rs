//! What a Claude subagent did last, read from the transcript Claude Code
//! writes for it (`<project>/<session>/subagents/agent-<id>.jsonl`).
//!
//! Claude's adapter can drop every live update of a subagent: one that
//! SendMessage resumed, in the AIR form (claude-agent-acp#1649). Its child
//! thread then shows only that it is working. The file still grows, so it
//! tells a subagent that works from one that is stuck, and holds the tool
//! calls the live updates left out ([`read_steps`]).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};

use super::catalog::claude_project_dir;
use crate::account::parse_rfc3339;
use crate::t;

/// How much of the file's end is read. A record can be larger (a long tool
/// result); the file's time still says when it last wrote.
const TAIL: u64 = 256 * 1024;

/// The subagent's latest step and when it last wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    /// The tool it called last, or "Thinking" or "Writing". `None` when the
    /// tail holds no whole step.
    pub step: Option<String>,
    /// Unix seconds.
    pub at: u64,
}

impl Activity {
    /// "Bash · 20s ago", "Thinking · just now".
    pub fn label(&self, now: u64) -> String {
        let ago = match now.saturating_sub(self.at) {
            0..5 => t!("agent-subagent-trail-just-now").to_string(),
            d @ 5..60 => t!("agent-subagent-trail-seconds-ago", seconds = d).to_string(),
            _ => crate::account::ago(self.at, now),
        };
        match &self.step {
            Some(step) => format!("{step} · {ago}"),
            None => t!("agent-subagent-trail-active", ago = ago.as_str()).to_string(),
        }
    }
}

/// The transcript of subagent `id` of Claude session `session` run in `cwd`.
/// A resumed generation (`<agent>:generation:<n>`) writes to its agent's file.
pub fn transcript_path(cwd: &Path, session: &str, id: &str) -> PathBuf {
    let agent = id.split(':').next().unwrap_or(id);
    claude_project_dir(cwd)
        .join(session)
        .join("subagents")
        .join(format!("agent-{agent}.jsonl"))
}

/// Reads the end of the transcript at `path`. `None` when there is no file.
pub fn read(path: &Path) -> Option<Activity> {
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let written = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let start = meta.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.take(TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    // The first line is cut unless the read began at the start.
    let text = if start > 0 {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        &text
    };
    let mut activity = last_activity(text).unwrap_or(Activity {
        step: None,
        at: written,
    });
    activity.at = activity.at.max(written);
    Some(activity)
}

/// The most of a transcript that one read of its new lines takes. A subagent
/// that wrote more since the last read has the rest skipped, from its tail on.
const STEPS_MAX: u64 = 4 * 1024 * 1024;

/// How much of a tool's result a call keeps.
const OUTPUT_KEEP: usize = 16 * 1024;

/// A tool call from a transcript, as the ACP `tool_call` update the adapter
/// would have sent for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub update: Value,
    /// It opens the call. A result alone only updates a call already shown:
    /// one made before the resume is not this run's.
    pub opens: bool,
}

/// The tool calls written to the transcript at `path` from byte `from` on, or
/// from its tail when `from` is `None`, that came at or after Unix second
/// `since`. Also returns where the next read starts: after the last whole line.
/// `None` when there is no file.
pub fn read_steps(path: &Path, from: Option<u64>, since: u64) -> Option<(Vec<Step>, u64)> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = match from {
        // The file was written anew.
        Some(at) if at > len => 0,
        Some(at) if len - at <= STEPS_MAX => at,
        _ => len.saturating_sub(TAIL),
    };
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.take(len - start).read_to_end(&mut buf).ok()?;
    // A line still being written waits for the next read.
    let whole = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let text = String::from_utf8_lossy(&buf[..whole]);
    // A read that did not start at a line's start begins inside one.
    let text = if start > 0 && from != Some(start) {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        &text
    };
    Some((steps(text, since), start + whole as u64))
}

/// The tool calls in `jsonl`, the lines of a transcript, from the messages at
/// or after Unix second `since`, as ACP `tool_call` updates.
pub fn steps(jsonl: &str, since: u64) -> Vec<Step> {
    let mut out = Vec::new();
    for line in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let at = v["timestamp"].as_str().and_then(parse_rfc3339);
        if at.is_none_or(|at| at < since) {
            continue;
        }
        let Some(blocks) = v["message"]["content"].as_array() else {
            continue;
        };
        for block in blocks {
            match (v["type"].as_str(), block["type"].as_str()) {
                (Some("assistant"), Some("tool_use")) => {
                    let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str())
                    else {
                        continue;
                    };
                    out.push(Step {
                        update: call(id, name, &block["input"]),
                        opens: true,
                    });
                }
                (Some("user"), Some("tool_result")) => {
                    let Some(id) = block["tool_use_id"].as_str() else {
                        continue;
                    };
                    let failed = block["is_error"].as_bool() == Some(true);
                    out.push(Step {
                        update: json!({
                            "toolCallId": id,
                            "status": if failed { "failed" } else { "completed" },
                            "rawOutput": result_text(&block["content"]),
                        }),
                        opens: false,
                    });
                }
                _ => {}
            }
        }
    }
    out
}

/// A tool call as the adapter titles it: "Read src/a.rs", a command as its
/// own title.
fn call(id: &str, name: &str, input: &Value) -> Value {
    let arg = |k: &str| input[k].as_str().filter(|s| !s.trim().is_empty());
    let path = arg("file_path").or_else(|| arg("notebook_path"));
    let (kind, title) = match name {
        "Bash" | "PowerShell" => ("execute", arg("command").map(str::to_string)),
        "Read" => ("read", path.map(|p| format!("Read {p}"))),
        "Write" => ("edit", path.map(|p| format!("Write {p}"))),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("edit", path.map(|p| format!("Edit {p}"))),
        "Grep" | "Glob" => ("search", arg("pattern").map(str::to_string)),
        "WebFetch" => ("fetch", arg("url").map(|u| format!("Fetch {u}"))),
        "WebSearch" => ("fetch", arg("query").map(str::to_string)),
        _ => ("other", None),
    };
    let locations: Vec<Value> = path.map(|p| json!({ "path": p })).into_iter().collect();
    json!({
        "toolCallId": id,
        "title": title.unwrap_or_else(|| name.to_string()),
        "kind": kind,
        "status": "in_progress",
        "rawInput": input,
        "locations": locations,
        "_meta": { "claudeCode": { "toolName": name } },
    })
}

/// The text of a tool's result, cut to [`OUTPUT_KEEP`].
fn result_text(content: &Value) -> String {
    let mut text = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if text.len() > OUTPUT_KEEP {
        let mut cut = OUTPUT_KEEP;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push('…');
    }
    text
}

/// The latest step in `jsonl`, the lines of a transcript, with the time of
/// its newest message.
pub fn last_activity(jsonl: &str) -> Option<Activity> {
    let mut at = None;
    for line in jsonl.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = v["type"].as_str();
        if !matches!(kind, Some("assistant" | "user")) {
            continue;
        }
        let Some(ts) = v["timestamp"].as_str().and_then(parse_rfc3339) else {
            continue;
        };
        let at = *at.get_or_insert(ts);
        if kind != Some("assistant") {
            continue;
        }
        let Some(block) = v["message"]["content"]
            .as_array()
            .and_then(|blocks| blocks.last())
        else {
            continue;
        };
        let step = match block["type"].as_str() {
            Some("tool_use") => match block["name"].as_str() {
                Some(name) if !name.trim().is_empty() => name.to_string(),
                _ => continue,
            },
            Some("thinking" | "redacted_thinking") => "Thinking".into(),
            Some("text") => "Writing".into(),
            _ => continue,
        };
        return Some(Activity {
            step: Some(step),
            at,
        });
    }
    at.map(|at| Activity { step: None, at })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant(ts: &str, block: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"role":"assistant","content":[{block}]}}}}"#
        )
    }

    fn tool_result(ts: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"{ts}","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t","content":"ok"}}]}}}}"#
        )
    }

    #[test]
    fn the_last_tool_call_names_the_step() {
        let lines = [
            assistant(
                "2026-11-23T00:30:40.000Z",
                r#"{"type":"thinking","thinking":"hm"}"#,
            ),
            assistant(
                "2026-11-23T00:30:48.000Z",
                r#"{"type":"tool_use","id":"t","name":"Bash","input":{}}"#,
            ),
            tool_result("2026-11-23T00:30:49.000Z"),
            r#"{"type":"api-request","timestamp":"2026-11-23T00:30:50.000Z"}"#.to_string(),
        ]
        .join("\n");
        let a = last_activity(&lines).unwrap();
        assert_eq!(a.step.as_deref(), Some("Bash"));
        // The tool's result is newer than the call: the subagent wrote then.
        assert_eq!(a.at, parse_rfc3339("2026-11-23T00:30:49.000Z").unwrap());
    }

    #[test]
    fn thinking_and_text_are_steps_too() {
        let think = assistant(
            "2026-11-23T00:30:40.000Z",
            r#"{"type":"thinking","thinking":"hm"}"#,
        );
        assert_eq!(
            last_activity(&think).unwrap().step.as_deref(),
            Some("Thinking")
        );
        let text = assistant(
            "2026-11-23T00:30:40.000Z",
            r#"{"type":"text","text":"done"}"#,
        );
        assert_eq!(
            last_activity(&text).unwrap().step.as_deref(),
            Some("Writing")
        );
    }

    #[test]
    fn a_cut_or_strange_tail_still_has_a_time() {
        let lines = format!(
            "{{\"type\":\"assistant\",\"timest\n{}",
            tool_result("2026-11-23T00:30:49.000Z")
        );
        assert_eq!(
            last_activity(&lines),
            Some(Activity {
                step: None,
                at: parse_rfc3339("2026-11-23T00:30:49.000Z").unwrap()
            })
        );
        assert_eq!(last_activity("not json\n"), None);
    }

    #[test]
    fn a_resumed_generation_reads_its_agents_file() {
        let a = transcript_path(Path::new("/p"), "s1", "a0d2:generation:2");
        assert!(a.ends_with("s1/subagents/agent-a0d2.jsonl"));
        assert_eq!(a, transcript_path(Path::new("/p"), "s1", "a0d2"));
    }

    #[test]
    fn the_label_says_what_and_when() {
        let a = Activity {
            step: Some("Bash".into()),
            at: 100,
        };
        assert_eq!(a.label(102), "Bash · just now");
        assert_eq!(a.label(120), "Bash · 20s ago");
        assert_eq!(a.label(400), "Bash · 5m ago");
        let quiet = Activity {
            step: None,
            at: 100,
        };
        assert_eq!(quiet.label(130), "Active 30s ago");
    }

    #[test]
    fn tool_calls_since_the_resume_become_acp_updates() {
        let lines = [
            assistant(
                "2026-11-23T00:30:00.000Z",
                r#"{"type":"tool_use","id":"old","name":"Bash","input":{"command":"ls"}}"#,
            ),
            assistant(
                "2026-11-23T00:31:00.000Z",
                r#"{"type":"tool_use","id":"t","name":"Read","input":{"file_path":"src/a.rs"}}"#,
            ),
            tool_result("2026-11-23T00:31:01.000Z"),
        ]
        .join("\n");
        let since = parse_rfc3339("2026-11-23T00:31:00.000Z").unwrap();
        let found = steps(&lines, since);
        assert_eq!(found.len(), 2);
        assert!(found[0].opens);
        assert_eq!(found[0].update["toolCallId"], "t");
        assert_eq!(found[0].update["title"], "Read src/a.rs");
        assert_eq!(found[0].update["kind"], "read");
        assert_eq!(found[0].update["status"], "in_progress");
        assert_eq!(found[0].update["locations"][0]["path"], "src/a.rs");
        assert_eq!(found[0].update["_meta"]["claudeCode"]["toolName"], "Read");
        assert!(!found[1].opens);
        assert_eq!(found[1].update["toolCallId"], "t");
        assert_eq!(found[1].update["status"], "completed");
        assert_eq!(found[1].update["rawOutput"], "ok");
    }

    #[test]
    fn a_command_is_its_own_title_and_an_error_fails() {
        let call = assistant(
            "2026-11-23T00:31:00.000Z",
            r#"{"type":"tool_use","id":"b","name":"Bash","input":{"command":"cargo test"}},{"type":"tool_use","id":"m","name":"mcp__x__y","input":{}}"#,
        );
        let result = r#"{"type":"user","timestamp":"2026-11-23T00:31:02.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b","is_error":true,"content":[{"type":"text","text":"boom"}]}]}}"#;
        let found = steps(&format!("{call}\n{result}"), 0);
        assert_eq!(found[0].update["title"], "cargo test");
        assert_eq!(found[0].update["kind"], "execute");
        assert_eq!(found[1].update["title"], "mcp__x__y");
        assert_eq!(found[1].update["kind"], "other");
        assert_eq!(found[2].update["status"], "failed");
        assert_eq!(found[2].update["rawOutput"], "boom");
    }

    #[test]
    fn reads_new_whole_lines_from_where_it_stopped() {
        let dir = std::env::temp_dir().join(format!("arakun-steps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent-x.jsonl");
        let first = assistant(
            "2026-11-23T00:31:00.000Z",
            r#"{"type":"tool_use","id":"a","name":"Bash","input":{}}"#,
        );
        let second = assistant(
            "2026-11-23T00:31:05.000Z",
            r#"{"type":"tool_use","id":"b","name":"Bash","input":{}}"#,
        );
        // The second line is still being written.
        std::fs::write(&path, format!("{first}\n{}", &second[..20])).unwrap();
        let (found, end) = read_steps(&path, None, 0).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(end, first.len() as u64 + 1);
        std::fs::write(&path, format!("{first}\n{second}\n")).unwrap();
        let (found, next) = read_steps(&path, Some(end), 0).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].update["toolCallId"], "b");
        let (found, _) = read_steps(&path, Some(next), 0).unwrap();
        assert!(found.is_empty());
        assert!(read_steps(&dir.join("missing.jsonl"), None, 0).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_the_end_of_a_large_file() {
        let dir = std::env::temp_dir().join(format!("arakun-trail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent-x.jsonl");
        let filler = tool_result("2026-11-23T00:00:00.000Z");
        let mut body = String::new();
        while body.len() < (TAIL as usize) * 2 {
            body.push_str(&filler);
            body.push('\n');
        }
        body.push_str(&assistant(
            "2026-11-23T00:30:48.000Z",
            r#"{"type":"tool_use","id":"t","name":"Read","input":{}}"#,
        ));
        body.push('\n');
        std::fs::write(&path, body).unwrap();
        let a = read(&path).unwrap();
        assert_eq!(a.step.as_deref(), Some("Read"));
        assert!(read(&dir.join("missing.jsonl")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
