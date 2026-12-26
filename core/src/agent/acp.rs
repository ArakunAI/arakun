//! Session actions over ACP, for Claude Code: compact, fork and rename, the
//! way native Droid has them (see `native.rs`). Claude's adapter takes
//! `/compact` as a prompt and reports it with `compaction_update`, forks with
//! `session/fork` and renames with the AIR `_session/rename` extension. A
//! rewind puts back the files from the transcript's own diffs, then takes the
//! same session back with `session/rewind`, or forks it at the message before
//! the prompt when the adapter offers no rewind there.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AppContext as _, Context};
use serde_json::{Value, json};

use super::native::Deferred;
use super::{
    AgentKind, Backend, Entry, RewindPlan, SessionMeta, Thread, ThreadEvent, ThreadStatus,
    ToolContent, ToolStatus, str_of, unix_now,
};
use crate::agent::plan;
use crate::t;

impl Thread {
    /// ACP, connected and with a session.
    pub(super) fn acp_live(&self) -> bool {
        self.backend == Backend::Acp
            && self.conn.is_some()
            && self.session_id.is_some()
            && !matches!(self.status, ThreadStatus::Connecting)
    }

    /// Whether the agent can copy its sessions (`session/fork`); native Droid always can.
    pub fn supports_fork(&self) -> bool {
        self.backend == Backend::Native || self.caps.fork
    }

    /// Runs what was asked for before the session existed.
    pub(super) fn acp_session_ready(&mut self, cx: &mut Context<Self>) {
        self.acp_ask_quota(cx);
        if let Some(title) = self.native.want_title.take() {
            self.acp_send_title(title, cx);
        }
        for action in std::mem::take(&mut self.native.deferred) {
            match action {
                Deferred::Fork => self.fork(cx),
                Deferred::Compact => self.compact(None, cx),
            }
        }
    }

    /// Claude's plan windows, as the adapter reports them, into the seats'
    /// cache that the plan meter reads (`plan::note_quota`).
    pub(super) fn acp_quota(&mut self, snapshot: Value, cx: &mut Context<Self>) {
        if self.kind != AgentKind::Claude || !self.caps.quota {
            return;
        }
        let seat = self.seat().map(str::to_string);
        let key = self.meta.seat_key.clone();
        cx.background_spawn(crate::guard::task(async move {
            plan::note_quota(seat.as_deref(), key.as_deref(), &snapshot)
        }))
        .detach();
    }

    /// Asks for the seat's windows once the session is up, when the cache's
    /// are stale. The adapter reads them through a live session only, so
    /// this is the first moment it can answer.
    fn acp_ask_quota(&mut self, cx: &mut Context<Self>) {
        if self.kind != AgentKind::Claude || !self.caps.quota {
            return;
        }
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let seat = self.seat().map(str::to_string);
        cx.spawn(async move |this, cx| {
            let ask = seat.clone();
            let due = cx
                .background_spawn(crate::guard::task(async move {
                    plan::quota_due(ask.as_deref())
                }))
                .await;
            if !due {
                return;
            }
            if let Ok(snapshot) = conn.request("quota/status", json!({})).await {
                let _ = this.update(cx, |t, cx| t.acp_quota(snapshot, cx));
            }
        })
        .detach();
    }

    /// `/compact` as a prompt of its own, without a bubble in the transcript;
    /// `compaction_update` marks where it happened.
    pub(super) fn acp_compact(&mut self, instructions: Option<String>, cx: &mut Context<Self>) {
        let (Some(conn), Some(session_id)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        if self.is_busy() {
            return;
        }
        let text = match instructions {
            Some(i) if !i.trim().is_empty() => format!("/compact {}", i.trim()),
            _ => "/compact".to_string(),
        };
        self.set_status(ThreadStatus::Working, cx);
        self.status_detail = Some(t!("agent-acp-compacting"));
        self.native.compacting = true;
        self.native.compact_before = self.usage.context_percent();
        self.turn_usage = self.usage.clone();
        let start = self.entries.len();
        let request = conn.request(
            "session/prompt",
            json!({"sessionId": session_id, "prompt": [{"type": "text", "text": text}]}),
        );
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |t, cx| {
                t.status_detail = None;
                t.native.compacting = false;
                match result {
                    Ok(v) => {
                        t.add_turn_tokens(&v);
                        let marked = t
                            .entries
                            .get(start..)
                            .unwrap_or(&[])
                            .iter()
                            .any(|e| matches!(&**e, Entry::Compacted { .. }));
                        if !marked && v["stopReason"].as_str() != Some("cancelled") {
                            let before = t.native.compact_before.take();
                            t.push_entry(
                                Entry::Compacted {
                                    removed: 0,
                                    before,
                                    after: None,
                                },
                                cx,
                            );
                        }
                    }
                    Err(e) => t.notice(
                        t!("agent-acp-compact-failed", why = e.to_string()).to_string(),
                        true,
                        cx,
                    ),
                }
                t.native.compact_before = None;
                t.log_turn_usage(None, cx);
                t.set_status(ThreadStatus::Idle, cx);
                t.meta_changed(cx);
                t.drain_queue(cx);
            });
        })
        .detach();
    }

    /// A `compaction_update`: the agent summarizing the conversation, asked for
    /// or on its own when the context fills up.
    pub(super) fn acp_compaction_update(&mut self, u: &Value, cx: &mut Context<Self>) {
        if self.replaying && self.suppress_replay {
            return;
        }
        let facts = &u["_meta"]["jetbrains"]["air"]["contextCompaction"];
        match u["status"].as_str().unwrap_or("") {
            "in_progress" => {
                if self.native.compact_before.is_none() && !self.replaying {
                    self.native.compact_before = self.usage.context_percent();
                }
                if !self.replaying {
                    self.status_detail = Some(t!("agent-acp-compacting"));
                    self.meta_changed(cx);
                }
            }
            "completed" => {
                let size = self.usage.context_size.filter(|&s| s > 0);
                let pct = |n: u64, s: u64| ((n * 100 + s / 2) / s).min(100);
                let before = self
                    .native
                    .compact_before
                    .take()
                    .or_else(|| Some(pct(facts["preTokens"].as_u64()?, size?)))
                    .filter(|_| !self.replaying);
                let post = facts["postTokens"].as_u64();
                let after = match (post, size) {
                    (Some(p), Some(s)) if !self.replaying => {
                        self.usage.context_used = Some(p);
                        Some(pct(p, s))
                    }
                    _ => None,
                };
                if !self.native.compacting {
                    self.status_detail = None;
                }
                self.push_entry(
                    Entry::Compacted {
                        removed: 0,
                        before,
                        after,
                    },
                    cx,
                );
                if !self.replaying {
                    // The summary was just sent: the cache is warm again.
                    self.usage.replied_at = Some(unix_now());
                    // The adapter compacts an idle session by itself; say so,
                    // as nobody asked for it in this chat.
                    if facts["trigger"].as_str() == Some("idle") {
                        self.notice(t!("agent-acp-compacted-idle").to_string(), false, cx);
                    }
                }
                self.meta_changed(cx);
            }
            "failed" => {
                self.native.compact_before = None;
                if !self.replaying {
                    let why = str_of(u, "error")
                        .unwrap_or_else(|| t!("agent-acp-compact-no-reason").to_string());
                    self.notice(
                        t!("agent-acp-compact-failed", why = why).to_string(),
                        true,
                        cx,
                    );
                }
            }
            "cancelled" => {
                self.native.compact_before = None;
                if !self.native.compacting {
                    self.status_detail = None;
                    self.meta_changed(cx);
                }
            }
            _ => {}
        }
    }

    /// The context left after the last compaction, once the agent reports it.
    pub(super) fn fill_compacted_after(&mut self, cx: &mut Context<Self>) {
        let pct = self.usage.context_percent();
        let recent = self.entries.len().saturating_sub(3);
        if let Some(ix) = (recent..self.entries.len())
            .rev()
            .find(|&i| matches!(*self.entries[i], Entry::Compacted { after: None, .. }))
            && let Entry::Compacted { after, .. } = Arc::make_mut(&mut self.entries[ix])
        {
            *after = pct;
            self.entries_changed(ix, cx);
        }
    }

    /// `session/fork`: a copy of the session under a new id; emits [`ThreadEvent::Forked`].
    pub(super) fn acp_fork(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(session_id)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        if !self.caps.fork {
            return self.notice(
                t!("agent-acp-cannot-fork", agent = self.kind.label()).to_string(),
                true,
                cx,
            );
        }
        let title = format!("{} (fork)", self.title());
        let cwd = self.cwd.clone();
        let request = conn.request(
            "session/fork",
            json!({"sessionId": session_id, "cwd": cwd, "mcpServers": []}),
        );
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |t, cx| match result {
                Ok(v) => {
                    let Some(id) = str_of(&v, "sessionId") else {
                        return t.notice(t!("agent-acp-fork-no-session").to_string(), true, cx);
                    };
                    let now = unix_now();
                    cx.emit(ThreadEvent::Forked(SessionMeta {
                        agent: t.kind,
                        session_id: Some(id),
                        title,
                        cwd: t.cwd.clone(),
                        created: now,
                        updated: now,
                        pr: None,
                        seat: None,
                        seat_key: None,
                        focus: t.meta.focus,
                        settings: t.kept_settings(),
                    }));
                }
                Err(e) => t.notice(
                    t!("agent-acp-fork-failed", why = e.to_string()).to_string(),
                    true,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Names the session in Claude Code's own list too (`_session/rename`).
    pub(super) fn acp_send_title(&mut self, title: String, cx: &mut Context<Self>) {
        let (Some(conn), Some(session_id)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        if !self.caps.rename {
            return;
        }
        let request = conn.request(
            "_session/rename",
            json!({"sessionId": session_id, "title": title}),
        );
        cx.spawn(async move |this, cx| {
            if let Err(e) = request.await {
                let _ = this.update(cx, |t, cx| {
                    let agent = t.kind.label();
                    t.notice(
                        t!(
                            "agent-acp-rename-failed",
                            agent = agent,
                            why = e.to_string()
                        )
                        .to_string(),
                        true,
                        cx,
                    )
                });
            }
        })
        .detach();
    }
    /// What a prompt sent now is rewound to: the agent's last message, or ""
    /// before anything was said. None when that is not known (an agent that
    /// cannot fork, a reopened history without message ids).
    pub(super) fn acp_rewind_point(&self) -> Option<String> {
        if self.backend != Backend::Acp {
            return None;
        }
        if let Some(id) = &self.fork_point {
            return Some(id.clone());
        }
        // No message to fork at: the rewind is a new session, with the files
        // back from the environment's checkpoints.
        if !self.caps.fork && crate::settings::checkpoints() {
            return Some(String::new());
        }
        let said = self.entries.iter().any(|e| {
            matches!(
                &**e,
                Entry::User { .. } | Entry::Agent { .. } | Entry::Tool(_)
            )
        });
        (!said).then(String::new)
    }

    /// Lists what going back to before the prompt at `ix` undoes: the files
    /// the agent's edits and shell commands changed since, as they were then.
    pub(super) fn acp_begin_rewind(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Entry::User {
            text,
            message_id: Some(point),
            ..
        }) = self.entries.get(ix).map(Arc::as_ref)
        else {
            return;
        };
        let (restore, delete) = rewind_files(&self.entries[ix..], &self.cwd);
        self.native.rewind = Some(RewindPlan {
            entry: ix,
            message_id: point.clone(),
            text: text.clone(),
            restore,
            delete,
            evicted: Vec::new(),
            in_place: self.acp_rewind_cursor(ix).is_some(),
            loading: false,
            running: false,
            checkpoint: None,
        });
        cx.emit(ThreadEvent::RewindChanged { entry: ix });
        cx.notify();
        self.acp_rewind_from_history(ix, cx);
    }

    /// Replaces the files of the rewind plan for the prompt at `ix` with what
    /// the environment's history says this session's turns changed since:
    /// every file, not only the text ones the transcript kept. The plan
    /// stays as it is when the history does not know those turns.
    fn acp_rewind_from_history(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(session) = self.arakun_id.clone() else {
            return;
        };
        if !crate::settings::checkpoints() {
            return;
        }
        let turn = self
            .entries
            .iter()
            .take(ix + 1)
            .filter(|e| matches!(&***e, Entry::User { .. }))
            .count();
        let turn = u32::try_from(turn).unwrap_or(u32::MAX);
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task(async move {
                    crate::vcs::restore::plan_since_turn(&cwd, &session, turn)
                }))
                .await;
            let Some((top, files)) = found else {
                return;
            };
            let _ = this.update(cx, |t, cx| {
                let Some(plan) = t
                    .native
                    .rewind
                    .as_mut()
                    .filter(|p| p.entry == ix && !p.running)
                else {
                    return;
                };
                let named = |paths: &[String]| -> Vec<Value> {
                    paths
                        .iter()
                        .map(|p| json!({"filePath": top.join(p).to_string_lossy()}))
                        .collect()
                };
                plan.restore = named(&files.write);
                plan.delete = named(&files.delete);
                plan.checkpoint = Some((top, files));
                cx.emit(ThreadEvent::RewindChanged { entry: ix });
                cx.notify();
            });
        })
        .detach();
    }

    /// The cursor `session/rewind` takes the session back to, for the
    /// prompt at `ix`. None while subagents or background tasks run: the
    /// rewind restarts Claude's query, which ends them.
    fn acp_rewind_cursor(&self, ix: usize) -> Option<&str> {
        let busy = self.in_background() || self.tasks.running() > 0;
        self.native.cursors.get(ix).filter(|_| !busy)
    }

    /// Takes the session back to before the prompt: in place with
    /// `session/rewind` when the agent gave the prompt a cursor (emits
    /// [`ThreadEvent::RewoundInPlace`]), else by forking it at the message
    /// before, or with a new session for the first prompt (emits
    /// [`ThreadEvent::Rewound`]). The files go back only once the agent did.
    pub(super) fn acp_confirm_rewind(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(session_id)) = (self.conn.clone(), self.session_id.clone()) else {
            return;
        };
        let Some(plan) = self
            .native
            .rewind
            .as_ref()
            .filter(|p| !p.loading && !p.running)
        else {
            return;
        };
        let (entry, point) = (plan.entry, plan.message_id.clone());
        let (restore, delete) = (plan.restore.clone(), plan.delete.clone());
        let from_history = plan.checkpoint.clone();
        let cursor = self.acp_rewind_cursor(entry);
        let requests = rewind_requests(&session_id, &self.cwd, cursor, &point);
        if let Some(plan) = self.native.rewind.as_mut() {
            plan.running = true;
        }
        let title = format!("{} (rewind)", self.meta.title);
        cx.emit(ThreadEvent::RewindChanged { entry });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut answer = Ok(None);
            for (method, params) in requests {
                answer = conn
                    .request(method, params)
                    .await
                    .map(|v| Some((method, v)));
                if answer.is_ok() {
                    break;
                }
            }
            // If it breaks half way, no file is known to be back.
            let all = restore.len() + delete.len();
            let failed = match answer {
                Ok(_) => {
                    cx.background_spawn(crate::guard::task_or(
                        async move {
                            match from_history {
                                // From the checkpoint, and recorded, so
                                // `arakun vcs undo` takes the rewind back.
                                Some((top, files)) => {
                                    match crate::vcs::restore::put_back_recorded(&top, &files) {
                                        Ok(()) => 0,
                                        Err(_) => all,
                                    }
                                }
                                None => put_back(&restore, &delete),
                            }
                        },
                        move |_| all,
                    ))
                    .await
                }
                Err(_) => 0,
            };
            let _ = this.update(cx, |t, cx| {
                let plan = t.native.rewind.take();
                cx.emit(ThreadEvent::RewindChanged { entry });
                cx.notify();
                if failed > 0 {
                    t.notice(
                        t!("agent-acp-rewind-files-failed", count = failed).to_string(),
                        true,
                        cx,
                    );
                }
                let prompt = plan.map(|p| p.text).unwrap_or_default();
                match answer {
                    Err(e) => {
                        let text = t!("agent-acp-rewind-failed", why = e.to_string());
                        t.notice(text.to_string(), true, cx);
                    }
                    Ok(Some(("session/rewind", _))) => t.acp_rewound(entry, prompt, cx),
                    Ok(forked) => {
                        let now = unix_now();
                        cx.emit(ThreadEvent::Rewound {
                            meta: SessionMeta {
                                agent: t.kind,
                                session_id: forked.and_then(|(_, v)| str_of(&v, "sessionId")),
                                title,
                                cwd: t.cwd.clone(),
                                created: now,
                                updated: now,
                                pr: None,
                                seat: None,
                                seat_key: None,
                                focus: t.meta.focus,
                                settings: t.kept_settings(),
                            },
                            prompt,
                        });
                    }
                }
                // What the user sent while it ran.
                t.drain_queue(cx);
            });
        })
        .detach();
    }

    /// The agent dropped the prompt at `entry` and what came after it, so the
    /// chat does too. The adapter's `session_rewound` says the same, but the
    /// answer is what tells a rewind that worked.
    fn acp_rewound(&mut self, entry: usize, prompt: String, cx: &mut Context<Self>) {
        let Some((kept, point)) = rewound_history(&self.entries, entry) else {
            return;
        };
        let mut cursors = std::mem::take(&mut self.native.cursors);
        cursors.cut(entry);
        self.set_entries(kept);
        self.native.cursors = cursors;
        self.fork_point = Some(point);
        self.last_message_id = None;
        self.turn_user = self.turn_user.filter(|&ix| ix < entry);
        self.meta.updated = unix_now();
        cx.emit(ThreadEvent::Reset);
        cx.emit(ThreadEvent::RewoundInPlace { prompt });
        cx.notify();
    }
}

/// The files `entries` (a prompt and what came after it) changed, as they
/// were before: `{filePath, content}` to write back, and `{filePath}` for
/// files that did not exist yet. The first change of a file tells how it was.
pub(super) fn rewind_files(entries: &[Arc<Entry>], cwd: &Path) -> (Vec<Value>, Vec<Value>) {
    let mut seen = HashSet::new();
    let (mut restore, mut delete) = (Vec::new(), Vec::new());
    let mut note = |path: PathBuf, old: Option<&String>| {
        let path = if path.is_relative() {
            cwd.join(path)
        } else {
            path
        };
        if !seen.insert(path.clone()) {
            return;
        }
        let file = path.to_string_lossy().into_owned();
        match old {
            Some(content) => restore.push(json!({"filePath": file, "content": content})),
            None => delete.push(json!({"filePath": file})),
        }
    };
    for e in entries {
        match &**e {
            Entry::User { shell_changes, .. } => {
                for c in shell_changes {
                    note(c.path.clone(), c.old.as_ref());
                }
            }
            Entry::Tool(t) if t.status == ToolStatus::Completed => {
                for c in &t.content {
                    if let ToolContent::Diff { path, old_text, .. } = c {
                        note(path.clone(), old_text.as_ref());
                    }
                }
            }
            _ => {}
        }
    }
    (restore, delete)
}

/// What confirming a rewind asks the agent, in order until one works:
/// `session/rewind` to the prompt's `cursor` when it has one, then
/// `session/fork` at `point`, the message before the prompt. The adapter
/// refuses a rewind to before its newest compaction, for one. Nothing for
/// the first prompt without a cursor: the rewind is then a new session.
pub(super) fn rewind_requests(
    session_id: &str,
    cwd: &Path,
    cursor: Option<&str>,
    point: &str,
) -> Vec<(&'static str, Value)> {
    let rewind = cursor.map(|c| {
        let params = json!({"sessionId": session_id, "cursorId": c});
        ("session/rewind", params)
    });
    let fork = (!point.is_empty()).then(|| {
        let params = json!({
            "sessionId": session_id,
            "cwd": cwd,
            "mcpServers": [],
            "_meta": {"jetbrains": {"air": {"fork": {"version": 1, "messageId": point}}}},
        });
        ("session/fork", params)
    });
    rewind.into_iter().chain(fork).collect()
}

/// The history once the agent dropped the prompt at `ix` and what came after
/// it, and the agent's message before that prompt, which the next prompt
/// rewinds to.
pub(super) fn rewound_history(
    entries: &[Arc<Entry>],
    ix: usize,
) -> Option<(Vec<Arc<Entry>>, String)> {
    let Some(Entry::User {
        message_id: Some(point),
        ..
    }) = entries.get(ix).map(Arc::as_ref)
    else {
        return None;
    };
    Some((entries[..ix].to_vec(), point.clone()))
}

/// The cursor before each prompt that `session/rewind` takes, by the
/// prompt's entry. Claude's adapter announces it in a `cursor_update` right
/// after the prompt: once Claude takes a live one in, or after a replayed
/// one. It marks with `capabilities.rewind` only the cursors a rewind can
/// act on, and withdraws one by sending it again without them.
#[derive(Default, Debug)]
pub(super) struct Cursors {
    by_prompt: BTreeMap<usize, String>,
    /// The prompt the next cursor belongs to: the one sent or replayed last.
    next: Option<usize>,
}

impl Cursors {
    /// The prompt at `ix` was sent or replayed; `None` for one the chat does
    /// not show, such as an image alone, whose cursor must not land on the
    /// prompt before it.
    pub(super) fn prompt_shown(&mut self, ix: Option<usize>) {
        self.next = ix;
    }

    /// Takes a `session/update`. A replay that the chat skipped, as it shows
    /// a saved transcript, says nothing about the prompts on screen.
    pub(super) fn update(&mut self, u: &Value, replay_skipped: bool) {
        if replay_skipped {
            return;
        }
        match u["sessionUpdate"].as_str() {
            Some("cursor_update") => self.announce(u),
            // The adapter cannot go back to before a compaction and does not
            // withdraw the cursors it announced there.
            Some("compaction_update") if u["status"] == "completed" => {
                self.by_prompt.clear();
            }
            _ => {}
        }
    }

    fn announce(&mut self, u: &Value) {
        let Some(id) = u["cursorId"].as_str() else {
            return;
        };
        if !u["capabilities"]["rewind"].is_object() {
            self.by_prompt.retain(|_, c| c != id);
            return;
        }
        if let Some(ix) = self.next.take() {
            self.by_prompt.entry(ix).or_insert_with(|| id.to_string());
        }
    }

    pub(super) fn get(&self, ix: usize) -> Option<&str> {
        self.by_prompt.get(&ix).map(String::as_str)
    }

    /// The entries from `ix` on are gone.
    pub(super) fn cut(&mut self, ix: usize) {
        self.by_prompt.split_off(&ix);
        self.next = self.next.filter(|&n| n < ix);
    }
}

/// Writes back and deletes what [`rewind_files`] listed; how many failed.
fn put_back(restore: &[Value], delete: &[Value]) -> usize {
    let mut failed = 0;
    for f in restore {
        let (Some(path), Some(content)) = (f["filePath"].as_str(), f["content"].as_str()) else {
            continue;
        };
        let path = Path::new(path);
        let ok = path
            .parent()
            .is_none_or(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::write(path, content).is_ok();
        failed += usize::from(!ok);
    }
    for f in delete {
        let Some(path) = f["filePath"].as_str() else {
            continue;
        };
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            failed += 1;
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewind_takes_each_file_as_it_first_was() {
        let user = |changes: Vec<super::super::ShellChange>| Entry::User {
            text: "p".into(),
            at: 0,
            elapsed_ms: None,
            message_id: Some(String::new()),
            tokens: None,
            shell_changes: changes,
        };
        let edit =
            |path: &str, old: Option<&str>, status: ToolStatus| {
                Entry::Tool(serde_json::from_value(json!({
                "id": path, "title": "Edit", "kind": "edit", "status": status,
                "content": [{"type": "diff", "path": path, "old_text": old, "new_text": "new"}],
            })).unwrap())
            };
        let entries = vec![
            user(Vec::new()),
            edit("a.rs", Some("one"), ToolStatus::Completed),
            edit("a.rs", Some("two"), ToolStatus::Completed),
            edit("b.rs", None, ToolStatus::Completed),
            edit("c.rs", Some("x"), ToolStatus::Failed),
        ]
        .into_iter()
        .map(Arc::new)
        .collect::<Vec<_>>();
        let cwd = Path::new("/p");
        let (restore, delete) = rewind_files(&entries, cwd);
        // Joined as the code joins them: with `\` on Windows.
        let at = |name: &str| cwd.join(name).to_string_lossy().into_owned();
        assert_eq!(
            restore,
            vec![json!({"filePath": at("a.rs"), "content": "one"})]
        );
        assert_eq!(delete, vec![json!({"filePath": at("b.rs")})]);
    }

    fn user(point: &str) -> Arc<Entry> {
        Arc::new(Entry::User {
            text: "p".into(),
            at: 0,
            elapsed_ms: None,
            message_id: Some(point.into()),
            tokens: None,
            shell_changes: Vec::new(),
        })
    }

    fn agent() -> Arc<Entry> {
        Arc::new(Entry::Agent { text: "a".into() })
    }

    fn cursor(id: &str, capabilities: Value) -> Value {
        json!({"sessionUpdate": "cursor_update", "cursorId": id, "capabilities": capabilities})
    }

    fn methods(requests: &[(&'static str, Value)]) -> Vec<&'static str> {
        requests.iter().map(|(m, _)| *m).collect()
    }

    /// Cursors after prompt `ix` was shown and its cursor came.
    fn announced(pairs: &[(usize, &str)]) -> Cursors {
        let mut cursors = Cursors::default();
        for &(ix, id) in pairs {
            cursors.prompt_shown(Some(ix));
            cursors.update(&cursor(id, json!({"fork": {}, "rewind": {}})), false);
        }
        cursors
    }

    #[test]
    fn a_prompt_with_a_rewind_cursor_rewinds_the_same_session_then_forks() {
        let requests = rewind_requests("s1", Path::new("/p"), Some("before:u2"), "m1");
        assert_eq!(methods(&requests), ["session/rewind", "session/fork"]);
        assert_eq!(
            requests[0].1,
            json!({"sessionId": "s1", "cursorId": "before:u2"})
        );
        assert_eq!(
            requests[1].1["_meta"]["jetbrains"]["air"]["fork"]["messageId"],
            "m1"
        );
    }

    #[test]
    fn a_prompt_without_a_cursor_forks_at_the_message_before_it() {
        let requests = rewind_requests("s1", Path::new("/p"), None, "m1");
        assert_eq!(methods(&requests), ["session/fork"]);
        assert_eq!(requests[0].1["sessionId"], "s1");
    }

    #[test]
    fn the_first_prompt_without_a_cursor_starts_a_new_session() {
        assert!(rewind_requests("s1", Path::new("/p"), None, "").is_empty());
    }

    #[test]
    fn going_back_keeps_what_came_before_the_prompt() {
        let entries = [user(""), agent(), user("m1"), agent()];
        let (kept, point) = rewound_history(&entries, 2).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(point, "m1");
        assert!(rewound_history(&entries, 1).is_none());
    }

    #[test]
    fn a_cursor_that_can_rewind_belongs_to_the_prompt_shown_last() {
        let cursors = announced(&[(2, "before:u2")]);
        assert_eq!(cursors.get(2), Some("before:u2"));
        assert_eq!(cursors.get(0), None);
    }

    #[test]
    fn a_cursor_that_cannot_rewind_is_not_kept() {
        let mut cursors = Cursors::default();
        cursors.prompt_shown(Some(2));
        cursors.update(&cursor("after:a2", json!({"fork": {}})), false);
        assert_eq!(cursors.get(2), None);
    }

    #[test]
    fn a_cursor_after_a_prompt_the_chat_does_not_show_is_dropped() {
        let mut cursors = announced(&[(2, "before:u2")]);
        // An image alone: no entry, so no cursor for the prompt before it.
        cursors.prompt_shown(None);
        cursors.update(&cursor("before:u3", json!({"rewind": {}})), false);
        assert_eq!(cursors.get(2), Some("before:u2"));
        // A second cursor without a prompt between them lands nowhere.
        cursors.update(&cursor("before:u4", json!({"rewind": {}})), false);
        assert_eq!(cursors.get(2), Some("before:u2"));
    }

    #[test]
    fn a_cursor_the_agent_withdraws_is_forgotten() {
        let mut cursors = announced(&[(2, "before:u2")]);
        cursors.update(&cursor("before:u2", Value::Null), false);
        assert_eq!(cursors.get(2), None);
    }

    #[test]
    fn a_skipped_replay_leaves_the_cursors_alone() {
        let mut cursors = Cursors::default();
        cursors.prompt_shown(Some(4));
        cursors.update(&cursor("before:u1", json!({"rewind": {}})), true);
        assert_eq!(cursors.get(4), None);
    }

    #[test]
    fn a_compaction_ends_the_cursors_before_it() {
        let mut cursors = announced(&[(2, "before:u2")]);
        let compacting = json!({"sessionUpdate": "compaction_update", "status": "in_progress"});
        cursors.update(&compacting, false);
        assert_eq!(cursors.get(2), Some("before:u2"));
        let done = json!({"sessionUpdate": "compaction_update", "status": "completed"});
        cursors.update(&done, false);
        assert_eq!(cursors.get(2), None);
    }

    #[test]
    fn going_back_drops_the_cursors_from_that_prompt_on() {
        let mut cursors = announced(&[(2, "before:u2"), (4, "before:u3")]);
        cursors.cut(2);
        assert_eq!((cursors.get(2), cursors.get(4)), (None, None));
    }
}
