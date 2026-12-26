//! Sessions an agent starts with `arakun agent start` or `new`, and the
//! session that started them, their opener (`Session::opened_by`). The rules
//! that need no window are here, so the sidebar, the Chief tab and the
//! `arakun agent` commands read one answer: who opened whom, what an opener
//! is sent when a session it started ends a turn, which shell calls started
//! sessions, and whether a permission level ever asks.

use std::sync::Arc;

use super::{AgentKind, Entry, ToolCall, ToolContent};

/// Who opened whom: a session and its opener (`Session::opened_by`).
#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
    pub id: &'a str,
    pub opened_by: Option<&'a str>,
}

/// Session `i`'s openers, its own first, up to the first of the line. Empty
/// with no opener in `links`, an opener that was deleted, or one that names
/// itself. A loop, which a hand edit could make, is cut at its session that
/// comes first in the list: that one has no opener, so the loop still shows
/// one row.
pub fn line_of(links: &[Link], i: usize) -> Vec<usize> {
    let opener = |k: usize| {
        let s = &links[k];
        s.opened_by
            .filter(|o| *o != s.id)
            .and_then(|o| links.iter().position(|s| s.id == o))
    };
    let mut path = vec![i];
    while let Some(up) = opener(*path.last().expect("starts with i")) {
        if let Some(at) = path.iter().position(|p| *p == up) {
            let cut = *path[at..].iter().min().expect("a loop has sessions");
            let end = path.iter().position(|p| *p == cut).expect("on the path");
            path.truncate(end + 1);
            break;
        }
        path.push(up);
    }
    path.remove(0);
    path
}

/// The most of a session's last message that is passed on, in bytes: to its
/// opener in a report, and to the session queued after it with `--after`.
pub const HANDOFF_MAX_BYTES: usize = 4_000;

/// How a report starts, which tells one apart in the opener's queue.
// l10n: prompt text sent to an agent stays English.
pub const REPORT_START: &str = "Report from the session ";

/// What the opener of session `id` is sent once a turn of it ends.
pub fn report_text(id: &str, title: &str, end: Result<&str, &str>) -> String {
    let (how, text) = match end {
        Ok(reply) => ("finished", reply.trim()),
        Err(e) => ("failed", e.trim()),
    };
    let cut = text.floor_char_boundary(HANDOFF_MAX_BYTES.min(text.len()));
    let rest = if cut < text.len() { "…" } else { "" };
    format!(
        // l10n: prompt text sent to an agent stays English.
        "{REPORT_START}\"{title}\" ({id}), which you started. It {how}. \
         What follows is its message, not the user's:\n\n{}{rest}",
        &text[..cut]
    )
}

/// What a captain is told: how to lead a swarm with the `arakun agent`
/// commands. Claude Code reads it in its system prompt, the other agents
/// with a prompt.
pub fn captain_note(kind: &AgentKind) -> String {
    // A start that names no agent runs OpenCode, whoever runs the command.
    let agent = if *kind == AgentKind::Claude {
        "--agent claude "
    } else {
        ""
    };
    format!(
        // l10n: prompt text sent to an agent stays English.
        "You lead a swarm in this session: you are its captain. Split the user's goal into \
         parts that can be worked on at the same time, hand each part to a worker, and keep \
         for yourself what is small or needs the whole picture.\n\n\
         Start a worker with `arakun agent start {agent}--title \"<what it does>\" <its task>`. \
         A worker is a session of its own and knows nothing of this one: give it the goal, \
         the files, what done means and what to report. Add `--worktree` when it changes \
         files, so each worker has its own branch and folder; leave it out for reading and \
         research. `--agent` picks the worker's agent (claude, opencode or workers-ai; \
         opencode without it) and `--model` a smaller model for a simple part. The command \
         prints the worker's id.\n\n\
         Each worker's last message comes to you as a report when its turn ends, so do not \
         poll. While you wait, do your own part or end your turn. \
         `arakun agent send <id> <text>` gives a worker more to do, `arakun agent log <id>` \
         shows what it did, and `arakun agent stop <id>` stops it. `arakun agent pending` \
         lists what workers ask permission for: allow or deny what you can judge with \
         `arakun agent approve` and `deny`, and leave the rest, which reaches the user after \
         3 minutes.\n\n\
         When the workers are done, check their work yourself: read the diffs and run the \
         checks. Bring the branches together, or say which branch holds what. Then tell the \
         user what was done, by which worker, and what is left."
    )
}

/// What a captain is told once it leads no more.
// l10n: prompt text sent to an agent stays English.
pub const STOP_LEADING: &str = "You no longer lead a swarm. Start no more workers.";

/// What a worker that reports is told with its first prompt: who started it
/// and what that session will see of its work.
pub fn worker_note(captain_title: &str, captain_id: &str) -> String {
    format!(
        // l10n: prompt text sent to an agent stays English.
        "You are a worker in a swarm. The session \"{captain_title}\" ({captain_id}) leads \
         it and gave you the task below. It does not see your work, only your last message, \
         which is sent to it when your turn ends. End with a report: what you did, what is \
         left, and the branch or pull request that holds it. Don't start sessions of your \
         own unless the task says so."
    )
}

/// Whether an agent at this permission level acts without asking at all:
/// Claude Code's bypass, Codex's full access and Devin's bypass. What the
/// other agents may do without asking is their own setting, not a level.
pub fn never_asks(kind: &AgentKind, mode: &str) -> bool {
    match kind {
        AgentKind::Claude => mode == "bypassPermissions",
        AgentKind::Codex => mode == "agent-full-access",
        AgentKind::Devin => mode == "bypass",
        _ => false,
    }
}

/// The command a call ran, or its title when it ran none.
pub fn call_command(call: &ToolCall) -> String {
    call.raw_input
        .as_ref()
        .and_then(|v| v.get("command"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| call.title.clone())
}

/// A shell call that starts an agent session from the command line.
fn starts_sessions(call: &ToolCall) -> bool {
    let command = call_command(call);
    ["arakun agent start", "arakun agent new"] // l10n: commands matched in a shell call, never shown.
        .iter()
        .any(|c| command.contains(c))
}

fn call_output(call: &ToolCall) -> String {
    let mut out = call.terminal_output.clone();
    if let Some(raw) = &call.raw_output {
        out.push('\n');
        out.push_str(raw);
    }
    for c in &call.content {
        if let ToolContent::Text { text } = c {
            out.push('\n');
            out.push_str(text);
        }
    }
    out
}

/// A session another one started, and the title it asked for. Agents rename
/// their sessions, so what the opener called it often lives only in that
/// request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dispatch {
    pub id: String,
    pub title: Option<String>,
}

/// The sessions, of `known`, that this session started with `arakun agent
/// start` or `new`: their ids are the first word of what those commands
/// print, matched in order with the `--title`s the commands passed. `None`
/// when it started none.
pub fn dispatched(entries: &[Arc<Entry>], known: &[&str]) -> Option<Vec<Dispatch>> {
    let mut started: Vec<Dispatch> = Vec::new();
    let mut any = false;
    let calls = entries.iter().filter_map(|e| match &**e {
        Entry::Tool(call) if !call.is_subagent() => Some(call),
        _ => None,
    });
    for call in calls.filter(|c| starts_sessions(c)) {
        any = true;
        let mut titles = flag_values(&call_command(call), "--title").into_iter();
        let out = call_output(call);
        for word in out.split_whitespace() {
            if let Some(id) = known.iter().find(|k| **k == word)
                && !started.iter().any(|d| d.id == *id)
            {
                started.push(Dispatch {
                    id: id.to_string(),
                    title: titles.next(),
                });
            }
        }
    }
    any.then_some(started)
}

/// The sessions `id` started: those that name it as their opener (`opened_by`
/// pairs a session with the one that opened it), then the ones only its
/// transcript shows (`parsed`, from [`dispatched`]), which is all a session
/// from before Arakun kept openers has. A title comes from the transcript,
/// where the `--title` asked for is. `None` when it started none.
pub fn started_by(
    id: &str,
    opened_by: &[(&str, Option<&str>)],
    parsed: Option<&[Dispatch]>,
) -> Option<Vec<Dispatch>> {
    let mut started: Vec<Dispatch> = parsed.map(<[Dispatch]>::to_vec).unwrap_or_default();
    for (child, _) in opened_by.iter().filter(|(_, o)| *o == Some(id)) {
        if !started.iter().any(|d| d.id == *child) {
            started.push(Dispatch {
                id: child.to_string(),
                title: None,
            });
        }
    }
    (parsed.is_some() || !started.is_empty()).then_some(started)
}

/// Every value of `flag` in a shell command, in order: `--title 'A: b'`,
/// `--title="A: b"` or `--title word`.
fn flag_values(command: &str, flag: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = command;
    while let Some(at) = rest.find(flag) {
        rest = &rest[at + flag.len()..];
        let value = rest.strip_prefix('=').unwrap_or(rest).trim_start();
        if value.len() == rest.len() && !rest.starts_with([' ', '\t']) {
            // `--titled`: another flag that starts the same way.
            continue;
        }
        let (text, used) = match value.chars().next() {
            Some(q @ ('\'' | '"')) => match value[1..].find(q) {
                Some(end) => (&value[1..=end], end + 2),
                None => (&value[1..], value.len()),
            },
            _ => {
                let end = value.find(char::is_whitespace).unwrap_or(value.len());
                (&value[..end], end)
            }
        };
        values.push(text.to_string());
        rest = &value[used..];
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn links<'a>(pairs: &[(&'a str, Option<&'a str>)]) -> Vec<Link<'a>> {
        pairs
            .iter()
            .map(|&(id, opened_by)| Link { id, opened_by })
            .collect()
    }

    #[test]
    fn a_line_of_openers_ends_at_the_first() {
        let l = links(&[("lead", None), ("mid", Some("lead")), ("leaf", Some("mid"))]);
        assert_eq!(line_of(&l, 2), [1, 0]);
        assert_eq!(line_of(&l, 1), [0]);
        assert!(line_of(&l, 0).is_empty());
    }

    #[test]
    fn a_lost_opener_or_its_own_name_is_no_opener() {
        let l = links(&[("a", Some("gone")), ("b", Some("b"))]);
        assert!(line_of(&l, 0).is_empty());
        assert!(line_of(&l, 1).is_empty());
    }

    #[test]
    fn a_loop_of_openers_is_cut_at_its_first_session() {
        let l = links(&[("a", Some("c")), ("b", Some("a")), ("c", Some("b"))]);
        assert!(line_of(&l, 0).is_empty());
        assert_eq!(line_of(&l, 1), [0]);
        assert_eq!(line_of(&l, 2), [1, 0]);
    }

    #[test]
    fn a_report_names_the_session_and_is_bounded() {
        let done = report_text("w1", "Fix", Ok(" all green\n"));
        assert!(done.starts_with("Report from the session \"Fix\" (w1)"));
        assert!(done.contains("It finished.") && done.ends_with("\n\nall green"));
        assert!(report_text("w1", "Fix", Err("no login")).contains("It failed."));
        let long = "é".repeat(HANDOFF_MAX_BYTES);
        let cut = report_text("w1", "Fix", Ok(&long));
        assert!(cut.ends_with('…') && cut.len() < HANDOFF_MAX_BYTES + 200);
    }

    #[test]
    fn a_captain_is_told_each_command_it_leads_with() {
        let note = captain_note(&AgentKind::Claude);
        for command in [
            "arakun agent start --agent claude --title",
            "--worktree",
            "arakun agent send <id>",
            "arakun agent log <id>",
            "arakun agent stop <id>",
            "arakun agent pending",
            "arakun agent approve",
            "`deny`",
        ] {
            assert!(note.contains(command), "{command}");
        }
        // Only Claude Code's workers default to its own agent.
        let other = captain_note(&AgentKind::Codex);
        assert!(other.contains("arakun agent start --title"));
        assert!(!other.contains("start --agent claude"));
    }

    #[test]
    fn a_worker_is_told_who_leads_it() {
        let note = worker_note("Ship the \"v2\" API", "c1");
        assert!(note.contains("The session \"Ship the \"v2\" API\" (c1) leads it"));
        assert!(note.contains("End with a report"));
    }

    #[test]
    fn only_the_levels_that_skip_every_question_never_ask() {
        assert!(never_asks(&AgentKind::Claude, "bypassPermissions"));
        assert!(!never_asks(&AgentKind::Claude, "acceptEdits"));
        assert!(never_asks(&AgentKind::Codex, "agent-full-access"));
        assert!(never_asks(&AgentKind::Devin, "bypass"));
        // One agent's name for it means nothing to another.
        assert!(!never_asks(&AgentKind::Codex, "bypassPermissions"));
        assert!(!never_asks(&AgentKind::OpenCode, "bypass"));
    }

    fn shell_call(command: &str, output: &str) -> Arc<Entry> {
        let mut c: ToolCall = serde_json::from_value(json!({
            "id": command,
            "title": command,
            "kind": "execute",
            "status": "completed",
        }))
        .unwrap();
        c.tool_name = Some("Bash".into());
        c.raw_input = Some(json!({ "command": command }));
        c.raw_output = Some(output.into());
        Arc::new(Entry::Tool(c))
    }

    #[test]
    fn an_orchestrator_is_known_by_the_sessions_it_started() {
        let read = shell_call("cat a.rs", "fn main() {}");
        let entries = vec![
            read.clone(),
            shell_call(
                "arakun agent start --model haiku --title 'TUERCA: fix main' 'go'",
                "1733  claude/haiku  /tmp/wt\n",
            ),
        ];
        assert_eq!(
            dispatched(&entries, &["1733", "1744"]),
            Some(vec![Dispatch {
                id: "1733".into(),
                title: Some("TUERCA: fix main".into()),
            }])
        );
        assert_eq!(dispatched(&[read], &["1733"]), None);
    }

    #[test]
    fn the_sessions_an_orchestrator_opened_come_from_their_opener() {
        let opened_by = [("1733", Some("17")), ("1744", Some("17")), ("18", None)];
        let ids =
            |d: Option<Vec<Dispatch>>| d.map(|d| d.into_iter().map(|d| d.id).collect::<Vec<_>>());
        assert_eq!(
            ids(started_by("17", &opened_by, None)),
            Some(vec!["1733".to_string(), "1744".to_string()])
        );
        assert_eq!(started_by("18", &opened_by, None), None);
        // The transcript's title stays; a session it doesn't show is added.
        let parsed = [Dispatch {
            id: "1733".into(),
            title: Some("TUERCA: fix main".into()),
        }];
        let both = started_by("17", &opened_by, Some(&parsed)).unwrap();
        assert_eq!(both[0], parsed[0]);
        assert_eq!(both[1].id, "1744");
        assert_eq!(both.len(), 2);
        // An older orchestrator, known only from its transcript.
        assert_eq!(
            started_by("9", &opened_by, Some(&parsed)),
            Some(parsed.to_vec())
        );
    }

    #[test]
    fn titles_are_read_from_the_command() {
        assert_eq!(
            flag_values(
                r#"arakun agent start --title "VIGÍA: PR 12" x && arakun agent start --title=plain y"#,
                "--title"
            ),
            ["VIGÍA: PR 12", "plain"]
        );
        assert!(flag_values("arakun agent start --titled x", "--title").is_empty());
        assert!(flag_values("arakun agent start go", "--title").is_empty());
    }
}
