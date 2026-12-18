//! A session's headline: the line under its row in the sidebar that says what
//! its last turn did or what it asks, so a list of sessions can be read
//! without opening them.
//!
//! While a session works or waits, its row shows its latest step or its
//! question, read from the thread with no model call. When a turn ends, a
//! reply short enough to be a line is the headline as it is. A longer one is
//! summed up by a small model, run as [`env_name::ask_until`] runs one: no
//! tools, in an empty folder, secrets scrubbed. Only the session's own agent
//! writes it, so the conversation reaches no provider the user didn't pick,
//! and only an agent with a small model known to answer in seconds
//! ([`writer`]). The other agents keep the reply's first line.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};

use crate::agent::AgentKind;
use crate::env_name;
use crate::settings::Saving;

/// The longest headline: about what a sidebar row shows at its widest.
pub const MAX_CHARS: usize = 90;
/// How much of the prompt and of the reply the model reads.
const ASKED_CHARS: usize = 1500;
const REPLY_CHARS: usize = 3000;
const TIMEOUT: Duration = Duration::from_secs(60);
/// How many models write at once. Several workers that end their turns
/// together would each start a CLI, and every `claude -p` is a Node process.
const AT_ONCE: usize = 2;

static SLOTS: Slots = Slots::new(AT_ONCE);

pub fn on() -> bool {
    crate::settings::read(|s| s.general.headlines)
}

pub fn set(on: bool) -> Saving {
    crate::settings::change(|s| s.general.headlines = on)
}

/// The small model that writes headlines for a session of `agent`, when it
/// has one. Other CLIs' model ids depend on the user's plan, and their
/// default may be a large model: a line under a row isn't worth that.
pub fn writer(agent: AgentKind) -> Option<&'static str> {
    match agent {
        AgentKind::Claude => Some("haiku"),
        AgentKind::WorkersAi => Some(crate::agent::workers_ai::ASK_MODEL),
        _ => None,
    }
}

/// The headline a turn that ended with `reply` gets right away, and whether
/// a model should write a better one. A reply that fits in a line is its own
/// headline; a longer one shows its first line until the model's arrives.
/// Only a turn the agent ended itself (`ended`) gets a model: a cancelled or
/// failed one keeps what it had written so far.
pub fn after_turn(reply: &str, ended: bool) -> (Option<String>, bool) {
    let first = crate::island::one_line(reply);
    if first.is_empty() {
        return (None, false);
    }
    let lines = reply.lines().filter(|l| !l.trim().is_empty()).count();
    let short = lines == 1 && first.chars().count() <= MAX_CHARS;
    (Some(cut(&first)), ended && !short)
}

/// A turn's `stop_reason` when the agent ended it itself.
pub fn ended(stop_reason: &str) -> bool {
    stop_reason == "end_turn"
}

/// Asks `model` of `agent` for the headline of a turn that was asked `asked`
/// and answered `reply`. Blocks; run it in the background.
pub fn write(
    agent: AgentKind,
    model: &str,
    asked: &str,
    reply: &str,
    stop: &AtomicBool,
) -> Result<String> {
    let Some(_slot) = SLOTS.take(stop) else {
        return Err(anyhow!("the agent was stopped"));
    };
    let answer = env_name::ask_until(agent, model, prompt(asked, reply), TIMEOUT, stop)?;
    parse(&answer).ok_or_else(|| anyhow!("the model answered with no line: {}", answer.trim()))
}

/// At most `max` writes at a time; the others wait for a free one.
struct Slots {
    max: usize,
    used: Mutex<usize>,
    freed: Condvar,
}

/// A write's place among [`Slots`], given back when dropped.
struct Slot<'a>(&'a Slots);

impl Slots {
    const fn new(max: usize) -> Self {
        Slots {
            max,
            used: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// Waits for a free slot; None once `stop` is set while it waits.
    fn take(&self, stop: &AtomicBool) -> Option<Slot<'_>> {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            if *used < self.max {
                *used += 1;
                return Some(Slot(self));
            }
            // Woken when a slot frees; the timeout notices `stop`.
            used = self
                .freed
                .wait_timeout(used, Duration::from_millis(250))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut used = self.0.used.lock().unwrap_or_else(|e| e.into_inner());
        *used -= 1;
        self.0.freed.notify_one();
    }
}

fn prompt(asked: &str, reply: &str) -> String {
    let asked = crate::secrets::scrub(&ends(asked, ASKED_CHARS)).into_owned();
    let reply = crate::secrets::scrub(&ends(reply, REPLY_CHARS)).into_owned();
    format!(
        // l10n: the prompt for the model that writes a session's headline
        "Below is the last turn of a coding agent's session: what the user asked and what the \
         agent replied. Write one line, at most 80 characters, for someone scanning a list of \
         sessions: what the agent did, or the question it asks them. Start with a verb or with \
         the question. Write it in the language of the conversation. No quotes, no markdown, \
         no preamble: reply with the line only.\n\n<asked>\n{asked}\n</asked>\n\n<reply>\n{reply}\n</reply>"
    )
}

/// The start and the end of `text`, at most `max` characters together: a
/// reply opens with what was done and often ends with a question.
fn ends(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let half = max / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!("{head}\n[…]\n{tail}")
}

/// The headline in a model's answer: its first line with words, cleaned up.
fn parse(answer: &str) -> Option<String> {
    let line = crate::island::one_line(answer);
    let line = line.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | ' '));
    let line = line
        .strip_prefix("Headline:")
        .map(str::trim_start)
        .unwrap_or(line);
    (!line.is_empty()).then(|| cut(line))
}

/// `line` cut at a word to [`MAX_CHARS`].
fn cut(line: &str) -> String {
    if line.chars().count() <= MAX_CHARS {
        return line.to_string();
    }
    let head: String = line.chars().take(MAX_CHARS - 1).collect();
    let head = match head.rfind(' ') {
        Some(i) if i > MAX_CHARS / 2 => &head[..i],
        _ => head.as_str(),
    };
    format!("{}…", head.trim_end_matches([' ', ',', '.', ';', ':']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_agents_with_a_small_model_write() {
        assert_eq!(writer(AgentKind::Claude), Some("haiku"));
        assert!(writer(AgentKind::WorkersAi).is_some());
        for agent in [
            AgentKind::Codex,
            AgentKind::OpenCode,
            AgentKind::Droid,
            AgentKind::Devin,
        ] {
            assert_eq!(writer(agent), None, "{agent:?}");
        }
    }

    #[test]
    fn a_one_line_reply_is_its_own_headline() {
        assert_eq!(
            after_turn("Tests pass now.\n", true),
            (Some("Tests pass now.".into()), false)
        );
    }

    #[test]
    fn a_long_reply_shows_its_first_line_until_the_model_writes() {
        let reply = "## Done\n\nI fixed the login form and added a test.\n\nShould I open a PR?";
        assert_eq!(after_turn(reply, true), (Some("Done".into()), true));
        let long = "word ".repeat(40);
        let (line, model) = after_turn(&long, true);
        assert!(model);
        assert!(line.unwrap().chars().count() <= MAX_CHARS);
    }

    #[test]
    fn an_empty_reply_has_no_headline() {
        assert_eq!(after_turn("  \n", true), (None, false));
    }

    #[test]
    fn a_turn_that_did_not_end_by_itself_calls_no_model() {
        let reply = "## Started\n\nRenamed half the handlers before";
        assert_eq!(after_turn(reply, false), (Some("Started".into()), false));
        assert!(ended("end_turn"));
        for reason in ["cancelled", "error", "max_tokens", ""] {
            assert!(!ended(reason), "{reason}");
        }
    }

    #[test]
    fn no_more_than_the_slots_write_at_once() {
        use std::sync::Arc;
        let slots: &'static Slots = Box::leak(Box::new(Slots::new(2)));
        let go = Arc::new(AtomicBool::new(false));
        let (a, b) = (slots.take(&go).unwrap(), slots.take(&go).unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let waiting = std::thread::spawn(move || {
            let slot = slots.take(&AtomicBool::new(false));
            tx.send(slot.is_some()).unwrap();
        });
        // The third waits while both are taken, and goes once one is freed.
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        drop(a);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true));
        waiting.join().unwrap();
        // A stopped write gives up instead of waiting.
        let _c = slots.take(&go).unwrap();
        go.store(true, Ordering::Relaxed);
        assert!(slots.take(&go).is_none());
        drop(b);
    }

    #[test]
    fn the_model_reads_both_ends_of_a_long_reply_without_its_secrets() {
        let reply = format!(
            "Started {} asks: drop migration 0042? token ghp_{}",
            "x".repeat(5000),
            "a".repeat(36)
        );
        let p = prompt("fix it", &reply);
        assert!(p.contains("Started"));
        assert!(p.contains("drop migration 0042?"));
        assert!(p.contains("[…]"));
        assert!(!p.contains(&format!("ghp_{}", "a".repeat(36))));
        assert!(p.chars().count() < 4000);
    }

    #[test]
    fn the_answer_is_cleaned_to_one_line() {
        assert_eq!(
            parse("\n\"Fixed the flaky cart test\"\nmore").as_deref(),
            Some("Fixed the flaky cart test")
        );
        assert_eq!(
            parse("Headline: **Asks** to drop `0042`").as_deref(),
            Some("Asks to drop 0042")
        );
        assert_eq!(parse("  \n "), None);
    }

    #[test]
    fn a_long_line_is_cut_at_a_word() {
        let line =
            "Renamed every handler in the router and moved the session tests into their own module";
        let cut = cut(&format!("{line} for clarity and speed"));
        assert!(cut.ends_with('…'));
        assert!(cut.chars().count() <= MAX_CHARS);
        assert!(!cut.contains("  "));
        assert!(line.starts_with(cut.trim_end_matches('…')));
    }
}
