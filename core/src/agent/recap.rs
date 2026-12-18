//! A recap of what a session did while the user was away: two or three
//! sentences a small model writes from the turns under the unread divider.
//! The view asks for one when the user comes back; the app runs the model
//! with no tools (`env_name::ask`) and hands the text back. The turns stay
//! where they are: the recap only sits above them.

use std::sync::Arc;

use crate::agent::{AgentKind, Entry, PlanStatus, ToolStatus};
use crate::settings::{Namer, NamerChoice};

/// Fewer new turns than this: the one under the divider says what a recap
/// would, and its reply is right below.
pub const MIN_TURNS: usize = 2;
/// Below this much prose (what the user and the agent wrote, without tool
/// titles), the new turns read about as fast as a recap of them would.
pub const MIN_CHARS: usize = 1200;
/// The most of the new turns the model reads, from their end: where the
/// session stands now matters more than how it started.
pub const MAX_CHARS: usize = 12_000;
/// The longest recap shown; a longer one is cut at a word.
pub const MAX_LEN: usize = 400;

/// What the model is asked to recap from `entries`, which hold `turns` turns
/// that show something, with secrets taken out: `None` when they are few or
/// short enough to read.
pub fn transcript(entries: &[Arc<Entry>], turns: usize) -> Option<String> {
    if turns < MIN_TURNS {
        return None;
    }
    let (text, prose) = plain(entries);
    if prose < MIN_CHARS {
        return None;
    }
    // Scrubbed whole, then cut: a cut through a secret can leave a piece the
    // shapes no longer find. The model may be another provider's than the
    // session's.
    Some(tail(&crate::secrets::scrub(&text), MAX_CHARS))
}

/// The new turns as plain text: what the user and the agent wrote, the tools
/// it ran and how they ended, the plan, and errors. Thoughts and tool output
/// stay out: they are long, and the replies say what came of them. Also gives
/// how many characters are prose, not tool titles.
fn plain(entries: &[Arc<Entry>]) -> (String, usize) {
    let mut out = String::new();
    let mut prose = 0;
    for e in entries {
        let line = match e.as_ref() {
            Entry::User { text, .. } => format!("User: {}", text.trim()),
            Entry::AutoTurn { cause, .. } => match cause {
                // l10n: the text only the model reads, like its prompt
                Some(cause) => format!("(The agent went on by itself: {}.)", cause.trim()),
                // l10n: the text only the model reads, like its prompt
                None => "(The agent went on by itself.)".into(),
            },
            Entry::Agent { text } if !text.trim().is_empty() => {
                format!("Agent: {}", text.trim())
            }
            Entry::Tool(call) => {
                let status = match call.status {
                    ToolStatus::Pending | ToolStatus::InProgress => "running",
                    ToolStatus::Completed => "done",
                    ToolStatus::Failed => "failed",
                };
                format!("Tool ({status}): {}", call.title.trim())
            }
            Entry::Plan { entries } => {
                let steps: Vec<String> = entries
                    .iter()
                    .map(|p| {
                        let mark = match p.status {
                            PlanStatus::Completed => "x",
                            PlanStatus::InProgress => "~",
                            PlanStatus::Pending | PlanStatus::Unknown => " ",
                        };
                        format!("[{mark}] {}", p.content.trim())
                    })
                    .collect();
                format!("Plan: {}", steps.join("; "))
            }
            Entry::Notice {
                text, error: true, ..
            } => format!("Error: {}", text.trim()),
            _ => continue,
        };
        if !matches!(e.as_ref(), Entry::Tool(_)) {
            prose += line.chars().count();
        }
        out.push_str(&line);
        out.push('\n');
    }
    (out, prose)
}

/// The last `max` characters of `text`, from the start of a line.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let cut = text
        .char_indices()
        .nth(count - max)
        .map_or(text.len(), |(i, _)| i);
    let rest = &text[cut..];
    let rest = rest.split_once('\n').map_or(rest, |(_, after)| after);
    format!("…\n{rest}")
}

/// The prompt for the model, around a [`transcript`].
pub fn prompt(transcript: &str) -> String {
    format!(
        // l10n: the prompt for the model that writes a recap
        "Below is what a coding agent did while its user was away. Write the user a recap \
         in two or three short sentences, at most 60 words: what got done, where it stands \
         now, and anything that waits on them. Plain text: no Markdown, lists, headings or \
         preamble. Write in the language the user writes in.\n\n<transcript>\n{transcript}</transcript>"
    )
}

/// Who writes the recap of a `session` agent's turns, and with what model:
/// the agent picked to name branches, or the session's own when it can
/// answer once, so the turns reach no service the user didn't pick. Naming
/// turned off still lets the session's own agent write it.
pub fn writer(namer: &Namer, session: AgentKind) -> Option<(AgentKind, String)> {
    match namer.choice {
        NamerChoice::Off => Namer::default().pick(session),
        _ => namer.pick(session),
    }
}

/// The recap in a model's reply: one paragraph of plain text, without
/// quotes, Markdown marks or a "Recap:" label, cut at a word past [`MAX_LEN`].
pub fn clean(reply: &str) -> Option<String> {
    let text = reply.replace(['`', '*'], "");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = text.as_str();
    for label in ["Recap:", "recap:"] {
        text = text.strip_prefix(label).unwrap_or(text);
    }
    let text = text.trim_matches(|c: char| matches!(c, '"' | '“' | '”' | ' '));
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= MAX_LEN {
        return Some(text.to_string());
    }
    let cut: String = text.chars().take(MAX_LEN).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    Some(format!("{}…", cut.trim_end_matches([',', ';', ':', '.'])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{PlanEntry, ToolCall};

    fn user(text: &str) -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(serde_json::json!({"type": "user", "text": text, "at": 0}))
                .unwrap(),
        )
    }

    fn agent(text: &str) -> Arc<Entry> {
        Arc::new(Entry::Agent { text: text.into() })
    }

    fn tool(title: &str, status: ToolStatus) -> Arc<Entry> {
        let mut call: ToolCall = serde_json::from_value(serde_json::json!({
            "id": "t1", "title": title, "kind": "execute", "status": "completed",
        }))
        .unwrap();
        call.status = status;
        Arc::new(Entry::Tool(call))
    }

    #[test]
    fn the_model_reads_replies_tools_plans_and_errors() {
        let entries = vec![
            Arc::new(Entry::AutoTurn {
                at: 0,
                elapsed_ms: None,
                tokens: None,
                cause: Some("A scheduled wakeup fired".into()),
            }),
            Arc::new(Entry::Thought {
                text: "maybe the cache".into(),
            }),
            tool("cargo test auth", ToolStatus::Failed),
            agent("Fixed the flaky auth test."),
            Arc::new(Entry::Plan {
                entries: vec![
                    PlanEntry {
                        content: "fix test".into(),
                        priority: String::new(),
                        status: PlanStatus::Completed,
                    },
                    PlanEntry {
                        content: "open PR".into(),
                        priority: String::new(),
                        status: PlanStatus::Pending,
                    },
                ],
            }),
            Arc::new(
                serde_json::from_value(serde_json::json!({
                    "type": "notice", "text": "Rate limited", "error": true,
                }))
                .unwrap(),
            ),
            user("y el PR?"),
        ];
        assert_eq!(
            plain(&entries).0,
            "(The agent went on by itself: A scheduled wakeup fired.)\n\
             Tool (failed): cargo test auth\n\
             Agent: Fixed the flaky auth test.\n\
             Plan: [x] fix test; [ ] open PR\n\
             Error: Rate limited\n\
             User: y el PR?\n"
        );
    }

    #[test]
    fn few_or_short_turns_get_no_recap() {
        let long = || agent(&"word ".repeat(MIN_CHARS / 5 + 1));
        assert_eq!(transcript(&[agent("Done: tests pass.")], 2), None);
        assert!(transcript(&[long()], 2).is_some());
        // One turn: its reply is right under the divider.
        assert_eq!(transcript(&[long()], 1), None);
        // Many tools and a short reply: the reply says it all.
        let mut busy: Vec<_> = (0..200)
            .map(|i| tool(&format!("step {i}"), ToolStatus::Completed))
            .collect();
        busy.push(agent("All green."));
        assert_eq!(transcript(&busy, 2), None);
    }

    #[test]
    fn the_model_reads_the_end_of_long_turns() {
        let mut entries: Vec<_> = (0..2000)
            .map(|i| agent(&format!("step {i} done")))
            .collect();
        entries.push(agent("All green, PR #41 is open."));
        let text = transcript(&entries, 2).unwrap();
        assert!(text.chars().count() <= MAX_CHARS + 2);
        assert!(text.starts_with("…\nAgent: step "), "starts at a line");
        assert!(text.ends_with("Agent: All green, PR #41 is open.\n"));
    }

    #[test]
    fn secrets_never_reach_the_model() {
        let key = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123";
        let filler = "x".repeat(MIN_CHARS);
        let text = transcript(
            &[agent(&format!("set ANTHROPIC_API_KEY={key} {filler}"))],
            2,
        );
        assert!(!text.unwrap().contains(key));
        // A private key longer than what the model reads: the cut falls inside
        // it, past its BEGIN line, and its body must still not go out.
        let body: Vec<String> = (0..300).map(|i| format!("{i:0>64}")).collect();
        let pem = format!(
            "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----",
            body.join("\n")
        );
        let text = transcript(&[agent(&pem), agent("Rotated the deploy key.")], 2).unwrap();
        assert!(!text.contains(&body[299]), "no line of the key");
        assert!(text.ends_with("Agent: Rotated the deploy key.\n"));
    }

    #[test]
    fn the_writer_follows_branch_naming() {
        let namer = |choice, model: &str| Namer {
            choice,
            model: model.into(),
        };
        // The session's own agent, on its small model.
        assert_eq!(
            writer(&namer(NamerChoice::Session, ""), AgentKind::Claude),
            Some((AgentKind::Claude, "haiku".into()))
        );
        // Codex can't answer once without tools: nobody writes it.
        assert_eq!(
            writer(&namer(NamerChoice::Session, ""), AgentKind::Codex),
            None
        );
        // An agent picked in Settings writes every session's.
        assert_eq!(
            writer(&namer(NamerChoice::Claude, "sonnet"), AgentKind::Codex),
            Some((AgentKind::Claude, "sonnet".into()))
        );
        // Naming off: only the session's own agent, never another service.
        assert_eq!(
            writer(&namer(NamerChoice::Off, ""), AgentKind::Claude),
            Some((AgentKind::Claude, "haiku".into()))
        );
        assert_eq!(writer(&namer(NamerChoice::Off, ""), AgentKind::Codex), None);
    }

    #[test]
    fn a_reply_becomes_one_short_paragraph() {
        assert_eq!(clean("  \n"), None);
        assert_eq!(
            clean("Recap: \"Fixed the test.\n\nOpened PR #41.\"\n"),
            Some("Fixed the test. Opened PR #41.".into())
        );
        assert_eq!(
            clean("**Recap:** fixed `refresh_keeps_user`."),
            Some("fixed refresh_keeps_user.".into())
        );
        let long = clean(&"word ".repeat(200)).unwrap();
        assert!(long.chars().count() <= MAX_LEN + 1);
        assert!(long.ends_with("word…"));
    }
}
