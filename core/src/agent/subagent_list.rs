//! A session's subagents as a list to read: the ones that need you first,
//! then the working, the failed, the stopped and the done, each with a line
//! that says what it asks, does now, or why it failed. One that another
//! subagent started sits under it.
//!
//! The Session tab, the bar above a subagent's transcript, the line above
//! the input and the phone all read this one list. A swarm's workers are
//! listed by the same rules (`swarm::facts`), with the starts that wait.

use super::SubagentState;
use crate::t;

/// After this long with no step from a running subagent, it says "Quiet":
/// it may be stuck.
pub const QUIET_SECS: u64 = 180;

/// Where a subagent stands, in the order the list shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    NeedsYou,
    Working,
    Failed,
    /// A worker's start that waits: for a place in its swarm, a limit, or
    /// another worker. No subagent is ever queued.
    Queued,
    Stopped,
    Done,
}

impl Standing {
    /// The word for it, as sessions use it.
    pub fn word(self) -> String {
        match self {
            Standing::NeedsYou => t!("subagent-needs-you"),
            Standing::Working => t!("subagent-working"),
            Standing::Failed => t!("subagent-failed"),
            Standing::Queued => t!("subagent-queued"),
            Standing::Stopped => t!("subagent-stopped"),
            Standing::Done => t!("subagent-done"),
        }
        .to_string()
    }

    /// Whether it still runs.
    pub fn is_live(self) -> bool {
        matches!(self, Standing::NeedsYou | Standing::Working)
    }
}

/// What is known of one subagent.
#[derive(Clone, Debug, Default)]
pub struct Fact {
    pub id: String,
    pub name: String,
    pub task: String,
    pub state: Option<SubagentState>,
    /// Unix seconds.
    pub started: u64,
    pub ended: Option<u64>,
    /// The id of the subagent that started it, if one did.
    pub host: Option<String>,
    /// What it waits on you for: a permission's or a question's words.
    pub asks: Option<String>,
    /// The step it is on.
    pub doing: Option<String>,
    /// When its last step came, in Unix seconds, when that is known.
    pub last_at: Option<u64>,
    /// Its report, or the error it ended with.
    pub said: Option<String>,
    /// What it waits for before it starts, as its line says it.
    pub queued: Option<String>,
}

/// What a list holds, for the words that name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Subagents,
    /// The sessions a captain started.
    Workers,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub id: String,
    pub name: String,
    pub standing: Standing,
    /// Where the one at the top of its family stands: a finished one whose
    /// own subagents still run is not put away with the done.
    pub group: Standing,
    /// The second line: what it asks, does, or ended with. May be empty.
    pub says: String,
    /// How long it has run, or ran.
    pub secs: u64,
    /// Unix seconds when it ended.
    pub ended: Option<u64>,
    /// How many subagents sit above it: 0 for one the session started.
    pub depth: usize,
}

/// How many there are, and how many of them run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub total: usize,
    pub needs_you: usize,
    pub working: usize,
}

pub fn tally(lines: &[Line]) -> Tally {
    let count = |s: Standing| lines.iter().filter(|l| l.standing == s).count();
    Tally {
        total: lines.len(),
        needs_you: count(Standing::NeedsYou),
        working: count(Standing::Working),
    }
}

/// "8 · 1 needs you · 1 working": only the parts that are not zero.
pub fn tally_words(t: Tally) -> String {
    let mut parts = vec![t.total.to_string()];
    if t.needs_you > 0 {
        parts.push(t!("subagent-count-needs-you", count = t.needs_you).to_string());
    }
    if t.working > 0 {
        parts.push(t!("subagent-count-working", count = t.working).to_string());
    }
    parts.join(" · ")
}

fn standing(f: &Fact) -> Standing {
    if f.queued.is_some() {
        return Standing::Queued;
    }
    match f.state {
        Some(SubagentState::Running) | None if f.asks.is_some() => Standing::NeedsYou,
        Some(SubagentState::Running) | None => Standing::Working,
        Some(SubagentState::Failed) => Standing::Failed,
        Some(SubagentState::Cancelled) => Standing::Stopped,
        Some(SubagentState::Completed) => Standing::Done,
    }
}

/// The first line of `text` that says something.
pub fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

fn says(f: &Fact, standing: Standing, waiting_on: usize, kind: Kind, now: u64) -> String {
    let task = || first_line(&f.task).to_string();
    let or_task = |s: &Option<String>| {
        s.as_deref()
            .map(first_line)
            .filter(|l| !l.is_empty())
            .map_or_else(task, str::to_string)
    };
    match standing {
        Standing::NeedsYou => match f.asks.as_deref().map(first_line) {
            Some(asks) if !asks.is_empty() => {
                t!("subagent-says-needs-you", asks = asks).to_string()
            }
            _ => t!("subagent-needs-you").to_string(),
        },
        Standing::Working if waiting_on > 0 => match kind {
            Kind::Subagents => t!("subagent-says-waiting", count = waiting_on).to_string(),
            Kind::Workers => t!("swarm-row-waiting", count = waiting_on).to_string(),
        },
        Standing::Working => match f.last_at.map(|at| now.saturating_sub(at)) {
            Some(quiet) if quiet >= QUIET_SECS => {
                t!("subagent-says-quiet", minutes = quiet / 60).to_string()
            }
            _ => or_task(&f.doing),
        },
        Standing::Failed | Standing::Done => or_task(&f.said),
        Standing::Queued => f.queued.clone().unwrap_or_default(),
        // A worker's line says who stopped it.
        Standing::Stopped if kind == Kind::Workers => or_task(&f.said),
        Standing::Stopped => task(),
    }
}

/// The list: families in the order of [`Standing`], the newest first within
/// one, each subagent followed by the ones it started.
pub fn lines(facts: &[Fact], now: u64) -> Vec<Line> {
    lines_of(facts, Kind::Subagents, now)
}

/// [`lines`] for a list of `kind`. The queued keep the order they came in:
/// the first of them starts first.
pub fn lines_of(facts: &[Fact], kind: Kind, now: u64) -> Vec<Line> {
    let known = |id: &str| facts.iter().any(|f| f.id == id);
    // A host that is gone, or that names itself, leaves it at the top.
    let host_of = |f: &Fact| {
        f.host
            .as_deref()
            .filter(|h| *h != f.id && known(h))
            .map(str::to_string)
    };
    let children = |id: Option<&str>| -> Vec<usize> {
        (0..facts.len())
            .filter(|&i| host_of(&facts[i]).as_deref() == id)
            .collect()
    };
    // Where its family stands: the most pressing of it and all under it.
    fn family(
        i: usize,
        facts: &[Fact],
        children: &dyn Fn(Option<&str>) -> Vec<usize>,
        seen: usize,
    ) -> Standing {
        let own = standing(&facts[i]);
        // Hosts that name each other never end; nothing nests that deep.
        if seen > facts.len() {
            return own;
        }
        children(Some(&facts[i].id))
            .into_iter()
            .map(|c| family(c, facts, children, seen + 1))
            .fold(own, Ord::min)
    }
    fn walk(
        ids: Vec<usize>,
        depth: usize,
        group: Option<Standing>,
        facts: &[Fact],
        children: &dyn Fn(Option<&str>) -> Vec<usize>,
        (kind, now): (Kind, u64),
        out: &mut Vec<Line>,
    ) {
        if depth > facts.len() {
            return;
        }
        let mut ids: Vec<(Standing, usize)> = ids
            .into_iter()
            .map(|i| (family(i, facts, children, 0), i))
            .collect();
        // Newest first within a standing: the index runs oldest first.
        ids.sort_by(|a, b| {
            a.0.cmp(&b.0).then(match a.0 {
                Standing::Queued => a.1.cmp(&b.1),
                _ => b.1.cmp(&a.1),
            })
        });
        for (rank, i) in ids {
            let f = &facts[i];
            let own = standing(f);
            let under = children(Some(&f.id));
            let waiting_on = under
                .iter()
                .filter(|&&c| standing(&facts[c]).is_live())
                .count();
            out.push(Line {
                id: f.id.clone(),
                name: f.name.clone(),
                standing: own,
                group: group.unwrap_or(rank),
                says: says(f, own, waiting_on, kind, now),
                secs: f.ended.unwrap_or(now).saturating_sub(f.started),
                ended: f.ended,
                depth,
            });
            walk(
                under,
                depth + 1,
                Some(group.unwrap_or(rank)),
                facts,
                children,
                (kind, now),
                out,
            );
        }
    }
    let mut out = Vec::with_capacity(facts.len());
    walk(
        children(None),
        0,
        None,
        facts,
        &children,
        (kind, now),
        &mut out,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(id: &str, state: SubagentState) -> Fact {
        Fact {
            id: id.into(),
            name: id.into(),
            task: format!("task of {id}"),
            state: Some(state),
            started: 100,
            ended: (!state.is_running()).then_some(160),
            ..Fact::default()
        }
    }

    fn ids(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|l| l.id.as_str()).collect()
    }

    #[test]
    fn the_one_that_needs_you_comes_first_then_working_failed_and_done() {
        let mut asks = fact("asks", SubagentState::Running);
        asks.asks = Some("run npm test".into());
        let facts = [
            fact("done-old", SubagentState::Completed),
            asks,
            fact("failed", SubagentState::Failed),
            fact("done-new", SubagentState::Completed),
            fact("stopped", SubagentState::Cancelled),
            fact("works", SubagentState::Running),
        ];
        let lines = lines(&facts, 200);
        assert_eq!(
            ids(&lines),
            ["asks", "works", "failed", "stopped", "done-new", "done-old"]
        );
        assert_eq!(lines[0].standing, Standing::NeedsYou);
        assert_eq!(
            tally(&lines),
            Tally {
                total: 6,
                needs_you: 1,
                working: 1
            }
        );
    }

    #[test]
    fn the_queued_come_after_the_failed_in_the_order_they_wait() {
        let queued = |id: &str| Fact {
            queued: Some(format!("{id} waits")),
            ..fact(id, SubagentState::Running)
        };
        let facts = [
            fact("stopped", SubagentState::Cancelled),
            queued("first"),
            fact("failed", SubagentState::Failed),
            queued("second"),
            fact("works", SubagentState::Running),
        ];
        let lines = lines_of(&facts, Kind::Workers, 200);
        assert_eq!(
            ids(&lines),
            ["works", "failed", "first", "second", "stopped"]
        );
        assert_eq!(lines[2].standing, Standing::Queued);
        assert_eq!(lines[2].says, "first waits");
        assert!(!Standing::Queued.is_live());
        // It counts in the list, and not as working.
        assert_eq!(
            tally(&lines),
            Tally {
                total: 5,
                needs_you: 0,
                working: 1
            }
        );
    }

    #[test]
    fn a_worker_waits_on_workers_and_a_subagent_on_subagents() {
        let mut under = fact("under", SubagentState::Running);
        under.host = Some("host".into());
        let facts = [fact("host", SubagentState::Running), under];
        let workers = lines_of(&facts, Kind::Workers, 200);
        let subagents = lines(&facts, 200);
        assert_eq!(workers[0].says, "Waiting on 1 worker");
        assert_eq!(subagents[0].says, "Waiting on 1 subagent");
    }

    #[test]
    fn a_subagent_sits_under_the_one_that_started_it() {
        let mut a = fact("a", SubagentState::Running);
        a.host = Some("host".into());
        let mut b = fact("b", SubagentState::Completed);
        b.host = Some("host".into());
        let facts = [
            fact("other", SubagentState::Running),
            fact("host", SubagentState::Running),
            a,
            b,
        ];
        let lines = lines(&facts, 200);
        assert_eq!(ids(&lines), ["host", "a", "b", "other"]);
        assert_eq!(
            lines.iter().map(|l| l.depth).collect::<Vec<_>>(),
            [0, 1, 1, 0]
        );
    }

    #[test]
    fn a_finished_host_with_one_still_working_stays_out_of_the_done() {
        let mut child = fact("child", SubagentState::Running);
        child.host = Some("host".into());
        let facts = [fact("host", SubagentState::Completed), child];
        let lines = lines(&facts, 200);
        assert_eq!(lines[0].standing, Standing::Done);
        assert_eq!(lines[0].group, Standing::Working);
        assert_eq!(lines[1].group, Standing::Working);
    }

    #[test]
    fn a_host_that_is_gone_or_its_own_leaves_it_at_the_top() {
        let mut lost = fact("lost", SubagentState::Running);
        lost.host = Some("nobody".into());
        let mut own = fact("own", SubagentState::Running);
        own.host = Some("own".into());
        let lines = lines(&[lost, own], 200);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.depth == 0));
    }

    #[test]
    fn hosts_that_name_each_other_do_not_hang() {
        let mut a = fact("a", SubagentState::Running);
        a.host = Some("b".into());
        let mut b = fact("b", SubagentState::Running);
        b.host = Some("a".into());
        // Neither is at the top, so neither shows; it ends.
        assert!(lines(&[a, b], 200).is_empty());
    }

    #[test]
    fn a_running_one_runs_to_now_and_an_ended_one_to_its_end() {
        let facts = [
            fact("works", SubagentState::Running),
            fact("done", SubagentState::Completed),
        ];
        let lines = lines(&facts, 230);
        assert_eq!(lines[0].secs, 130);
        assert_eq!(lines[1].secs, 60);
    }

    #[test]
    fn working_with_no_step_for_three_minutes_is_quiet() {
        let mut f = fact("a", SubagentState::Running);
        f.last_at = Some(1000);
        assert_eq!(standing(&f), Standing::Working);
        let fresh = lines(std::slice::from_ref(&f), 1000 + QUIET_SECS - 1);
        assert_eq!(fresh[0].says, "task of a");
        let quiet = lines(&[f], 1000 + QUIET_SECS);
        assert_ne!(quiet[0].says, "task of a");
    }

    #[test]
    fn the_first_line_that_says_something_is_shown() {
        assert_eq!(
            first_line("\n  \n  k6: command not found\nmore"),
            "k6: command not found"
        );
        assert_eq!(first_line(" \n"), "");
        let mut f = fact("a", SubagentState::Failed);
        f.said = Some("\nk6: command not found\nexit 127".into());
        assert_eq!(lines(&[f], 200)[0].says, "k6: command not found");
        // With no report, what it was asked.
        let f = fact("b", SubagentState::Completed);
        assert_eq!(lines(&[f], 200)[0].says, "task of b");
    }
}
