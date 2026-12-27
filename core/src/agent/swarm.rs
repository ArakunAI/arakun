//! Sessions an agent starts with `arakun agent start` or `new`, and the
//! session that started them, their opener (`Session::opened_by`). The rules
//! that need no window are here, so the sidebar, the Chief tab and the
//! `arakun agent` commands read one answer: who opened whom, what an opener
//! is sent when a session it started ends a turn, which shell calls started
//! sessions, whether a permission level ever asks, and how many workers a
//! swarm may run.

use std::sync::Arc;

use super::subagent_list::{self, Fact, Line, Standing, first_line};
use super::{AgentKind, Entry, SubagentState, ToolCall, ToolContent};
use crate::model::Status;
use crate::t;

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

/// Whether session `id` is a worker of the swarm session `captain` leads:
/// `captain` started it, or a session `captain` started did. By whole ids,
/// and never `captain` itself.
pub fn is_worker_of(links: &[Link], captain: &str, id: &str) -> bool {
    let at = |id: &str| links.iter().position(|l| l.id == id);
    match (at(captain), at(id)) {
        (Some(captain), Some(i)) => line_of(links, i).contains(&captain),
        _ => false,
    }
}

/// The most of a session's last message that is passed on, in bytes: to its
/// opener in a report, and to the session queued after it with `--after`.
pub const HANDOFF_MAX_BYTES: usize = 4_000;

/// How a report starts, which tells one apart in the opener's queue.
// l10n: prompt text sent to an agent stays English.
pub const REPORT_START: &str = "Report from the session ";

/// What follows the title and the id in a report, up to how its turn ended.
// l10n: prompt text sent to an agent stays English.
const REPORT_BY: &str = "), which you started. It ";

/// What ends a report's first line: its message comes after it.
// l10n: prompt text sent to an agent stays English.
const REPORT_MESSAGE: &str = " What follows is its message, not the user's:";

/// What the opener of session `id` is sent once a turn of it ends.
pub fn report_text(id: &str, title: &str, end: Result<&str, &str>) -> String {
    let (how, text) = match end {
        Ok(reply) => ("finished", reply.trim()),
        Err(e) => ("failed", e.trim()),
    };
    let cut = text.floor_char_boundary(HANDOFF_MAX_BYTES.min(text.len()));
    let rest = if cut < text.len() { "…" } else { "" };
    format!(
        "{REPORT_START}\"{title}\" ({id}{REPORT_BY}{how}.{REPORT_MESSAGE}\n\n{}{rest}",
        &text[..cut]
    )
}

/// A report as its opener's transcript shows it, in place of the prompt it
/// came as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report<'a> {
    /// The session that sent it.
    pub id: &'a str,
    /// Its title when it reported.
    pub title: &'a str,
    /// Its turn ended in an error, which is the message.
    pub failed: bool,
    pub message: &'a str,
}

/// The first line of a report at the start of `text`: the session, its
/// title, whether it failed, and where its message begins.
fn report_head(text: &str) -> Option<(&str, &str, bool, usize)> {
    let end = text.find(REPORT_MESSAGE)?;
    let head = text[..end].strip_prefix(REPORT_START)?;
    // Another report's last words, found further down: this is not one.
    if head.contains('\n') {
        return None;
    }
    let (who, how) = head.rsplit_once(REPORT_BY)?;
    let failed = match how {
        "finished." => false,
        "failed." => true,
        _ => return None,
    };
    let (title, id) = who.strip_prefix('"')?.rsplit_once("\" (")?;
    Some((id, title, failed, end + REPORT_MESSAGE.len()))
}

/// The reports a prompt holds, when it is [`report_text`] and nothing else:
/// one, or the several that came together, joined as the queue joins them.
/// Empty for any other prompt, also one a person began the same way.
pub fn reports(prompt: &str) -> Vec<Report<'_>> {
    let next = format!("\n\n{REPORT_START}");
    let begins = prompt.match_indices(&next).map(|(at, _)| at + 2);
    // A message may quote a report: what does not read as one stays in the
    // message of the report before it.
    let heads: Vec<_> = (std::iter::once(0).chain(begins))
        .filter_map(|at| Some((at, report_head(&prompt[at..])?)))
        .collect();
    if heads.first().is_none_or(|(at, _)| *at != 0) {
        return Vec::new();
    }
    let ends = heads.iter().skip(1).map(|(at, _)| *at);
    (heads.iter().zip(ends.chain([prompt.len()])))
        .map(|(&(at, (id, title, failed, message)), end)| Report {
            id,
            title,
            failed,
            message: prompt[at + message..end].trim(),
        })
        .collect()
}

/// How many reports wait in a session's `queue`. The ones that came while it
/// could not take them are joined in one prompt.
pub fn reports_in(queue: &[String]) -> usize {
    queue.iter().map(|q| reports(q).len()).sum()
}

/// What a captain is told: how to lead a swarm with the `arakun agent`
/// commands. Claude Code reads it in its system prompt, the other agents
/// with a prompt. A `sandboxed` captain is told only what its socket lets it
/// do: its workers stay in its project, their environments start without the
/// setup script, and the user answers what they ask.
pub fn captain_note(kind: &AgentKind, at_once: usize, sandboxed: bool) -> String {
    // A start that names no agent runs OpenCode, whoever runs the command.
    let agent = if *kind == AgentKind::Claude {
        "--agent claude "
    } else {
        ""
    };
    let (place, agents, asks) = if sandboxed {
        (
            // l10n: prompt text sent to an agent stays English.
            " This project's agents run in a sandbox, and so do your workers: they start \
             only in this project, and a new environment comes without the project's setup \
             script, so tell its worker to install what it needs.",
            // l10n: the agents' names in a prompt, as `--agent` takes them.
            "claude or opencode",
            // l10n: prompt text sent to an agent stays English.
            "The user answers what your workers ask permission for.",
        )
    } else {
        (
            "",
            // l10n: the agents' names in a prompt, as `--agent` takes them.
            "claude, opencode or workers-ai",
            // l10n: prompt text sent to an agent stays English.
            "`arakun agent pending` lists what workers ask permission for: allow or deny \
             what you can judge with `arakun agent approve` and `deny`, and leave the rest, \
             which reaches the user after 3 minutes.",
        )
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
         research.{place} `--agent` picks the worker's agent ({agents}; \
         opencode without it) and `--model` a smaller model for a simple part. The command \
         prints the worker's id.\n\n\
         Arakun runs at most {at_once} of your workers at once and queues the rest. A queued \
         start prints a ticket that `arakun agent status`, `wait` and `stop` take like an \
         id.\n\n\
         Each worker's last message comes to you as a report when its turn ends, so do not \
         poll. While you wait, do your own part or end your turn. \
         `arakun agent send <id> <text>` gives a worker more to do, `arakun agent log <id>` \
         shows what it did, and `arakun agent stop <id>` stops it. {asks}\n\n\
         Before you split further, `arakun vcs conflicts` says which files of the workers \
         would conflict with each other and with yours.\n\n\
         When the workers are done, check their work yourself: read the diffs and run the \
         checks. `arakun vcs land <branch>…` merges the workers' branches into yours, those \
         without conflicts first, and stops at the first conflict for you to resolve; \
         `arakun vcs undo` takes a landing back. Or say which branch holds what. Then tell \
         the user what was done, by which worker, and what is left."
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

/// How careful a session is: its agent's permission level and whether
/// Arakun allows its tool calls unasked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub kind: AgentKind,
    /// The level's id (`Setting::Mode`); empty for the agent's own default.
    pub mode: String,
    /// Arakun answers its permission requests itself (`Session::auto_allow`),
    /// as it does for OpenCode and Workers AI sessions started without `--ask`.
    pub auto_allow: bool,
}

impl Level {
    /// Whether the session acts without asking anyone.
    pub fn never_asks(&self) -> bool {
        self.auto_allow || never_asks(&self.kind, &self.mode)
    }
}

/// The level a worker starts at, from the one its command `asked` for: never
/// one that asks less than its `captain`. A worker of the captain's agent
/// whose command names no level takes the captain's. `Err` says why the
/// command is refused.
pub fn worker_level(captain: &Level, asked: Level) -> Result<Level, String> {
    let mut level = asked;
    if !captain.never_asks() {
        if never_asks(&level.kind, &level.mode) {
            return Err(format!(
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "--mode {}: the captain asks before it acts, so its workers do too",
                level.mode
            ));
        }
        level.auto_allow = false;
    }
    if level.mode.is_empty() && level.kind == captain.kind {
        level.mode = captain.mode.clone();
    }
    Ok(level)
}

/// A session as a swarm counts it.
#[derive(Clone, Copy, Debug)]
pub struct Member<'a> {
    pub id: &'a str,
    pub opened_by: Option<&'a str>,
    pub status: Status,
    /// Archived: off the list, and out of the count of a swarm's workers.
    pub settled: bool,
}

fn links<'a>(members: &[Member<'a>]) -> Vec<Link<'a>> {
    members
        .iter()
        .map(|m| Link {
            id: m.id,
            opened_by: m.opened_by,
        })
        .collect()
}

/// The session whose swarm session `i` counts in: the first of its line of
/// openers, and `i` itself when nobody opened it.
pub fn root_of(members: &[Member], i: usize) -> usize {
    line_of(&links(members), i).last().copied().unwrap_or(i)
}

/// The workers of the swarm session `root` leads: the sessions it started and
/// the ones those started, in the list's order.
pub fn workers_of(members: &[Member], root: usize) -> Vec<usize> {
    let links = links(members);
    (0..members.len())
        .filter(|&i| line_of(&links, i).contains(&root))
        .collect()
}

/// How many workers a swarm may run (Settings › General › Agents).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Working at the same time; a start over it is queued.
    pub at_once: usize,
    /// Listed; a start over it is refused.
    pub in_all: usize,
}

/// The limits as Settings has them now.
pub fn limits() -> Limits {
    crate::settings::read(|s| Limits {
        at_once: s.general.swarm_at_once.into(),
        in_all: s.general.swarm_in_all.into(),
    })
}

/// The starts of one swarm that are no session yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coming {
    /// Their environment is being made: each holds a place meanwhile.
    pub making: usize,
    /// Queued for a place.
    pub in_line: usize,
    /// Queued for something else: `--after`, or Claude's 5-hour limit.
    pub held: usize,
}

/// The places of the swarm `root` leads that are taken: by each worker that
/// works or waits on an answer, and by each of the `making` starts whose
/// environment is being made.
pub fn places_taken(members: &[Member], root: usize, making: usize) -> usize {
    let busy = |i: &usize| matches!(members[*i].status, Status::Working | Status::NeedsInput);
    workers_of(members, root).into_iter().filter(busy).count() + making
}

/// The workers the swarm `root` leads has and is about to have: the ones
/// still listed, and every start that is `coming`.
pub fn workers_in_all(members: &[Member], root: usize, coming: Coming) -> usize {
    let listed = |i: &usize| !members[*i].settled;
    workers_of(members, root).into_iter().filter(listed).count()
        + coming.making
        + coming.in_line
        + coming.held
}

/// What becomes of a start a session of a swarm asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    Start,
    Queue(Why),
    Refuse(Why),
}

/// Why a start waits or is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Every place is taken.
    Place,
    /// Claude's 5-hour limit is used to this percent.
    Quota(u64),
    /// The swarm has this many workers, the most it may list.
    InAll(usize),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Place => f.write_str("waiting-place"),
            Why::Quota(pct) => write!(f, "waiting-quota({pct}%)"),
            Why::InAll(most) => write!(
                f,
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "the swarm has its {most} workers: archive the finished ones, or ask the \
                 user to raise \"Workers in a swarm\" in Settings"
            ),
        }
    }
}

/// Applies `limits` to a start in the swarm `root` leads. `quota` is Claude's
/// 5-hour limit in percent when it holds the start: a Claude Code worker, at
/// 90% or more. A start with others in line before it waits behind them.
pub fn admit(
    members: &[Member],
    root: usize,
    limits: Limits,
    coming: Coming,
    quota: Option<u64>,
) -> Admit {
    if workers_in_all(members, root, coming) >= limits.in_all {
        return Admit::Refuse(Why::InAll(limits.in_all));
    }
    if let Some(pct) = quota {
        return Admit::Queue(Why::Quota(pct));
    }
    if coming.in_line > 0 || places_taken(members, root, coming.making) >= limits.at_once {
        return Admit::Queue(Why::Place);
    }
    Admit::Start
}

/// A start that waits in the queue, as Stop all reads it.
#[derive(Clone, Copy, Debug)]
pub struct Waiting<'a> {
    pub ticket: &'a str,
    /// The first session of the swarm it counts in, when a session asked
    /// for it.
    pub root: Option<&'a str>,
    /// The session whose turn it waits for (`--after`).
    pub after: Option<&'a str>,
}

/// What Stop all does to a swarm, in this order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopPlan {
    /// The queued starts that leave the queue, by their ticket. They go
    /// first: a worker that stops gives its place back and ends the wait
    /// of a start queued after it, and either would start the next one.
    pub drop: Vec<String>,
    /// The sessions whose turn is stopped: each worker that works or waits
    /// on an answer, then the captain if it does.
    pub stop: Vec<String>,
}

/// Stop all for the swarm session `root` leads, with `waiting` every start
/// in the queue.
pub fn stop_plan(members: &[Member], root: usize, waiting: &[Waiting]) -> StopPlan {
    let captain = members[root].id;
    let workers = workers_of(members, root);
    let in_swarm = |id: &str| id == captain || workers.iter().any(|&i| members[i].id == id);
    let dropped = |w: &&Waiting| w.root == Some(captain) || w.after.is_some_and(in_swarm);
    let busy = |i: &usize| matches!(members[*i].status, Status::Working | Status::NeedsInput);
    StopPlan {
        drop: (waiting.iter().filter(dropped))
            .map(|w| w.ticket.to_string())
            .collect(),
        stop: (workers.iter().chain([&root]).filter(|i| busy(i)))
            .map(|&i| members[i].id.to_string())
            .collect(),
    }
}

/// Who stopped a worker's last turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoppedBy {
    /// The person: Stop all, or Stop in the worker's own session.
    You,
    /// The session with this title, whose agent ran `arakun agent stop`.
    Session(String),
}

/// A worker as the Swarm section of its captain's Session tab lists it.
#[derive(Clone, Debug)]
pub struct Worker {
    pub id: String,
    pub title: String,
    /// Its opener: the captain, or the worker that started it.
    pub opened_by: String,
    pub status: Status,
    /// Unix seconds its turn started, or ended once it rests.
    pub since: u64,
    /// The permission or the question that waits for an answer, in its
    /// agent's words.
    pub asks: Option<String>,
    /// That question is still its openers' to answer: it has not gone up to
    /// the person.
    pub held: bool,
    /// The step it is on.
    pub doing: Option<String>,
    /// Unix seconds of its last step, when that is known.
    pub last_at: Option<u64>,
    /// What its last turn ended with: its last words, or the error.
    pub said: Option<String>,
    /// Who stopped its last turn, until it works again.
    pub stopped: Option<StoppedBy>,
}

/// What a start that is no session yet waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waits {
    /// A place in its swarm, as this one in line, from 1.
    Place(usize),
    /// Claude's 5-hour limit to drop.
    Limit,
    /// The turn of the session with this title to end (`--after`).
    After(String),
    /// Its environment, which is being made since this Unix second: it has
    /// its place.
    Environment(u64),
}

/// A start a session of the swarm asked for that is no session yet.
#[derive(Clone, Debug)]
pub struct Start {
    /// Its ticket, or another name no session has.
    pub id: String,
    pub title: String,
    pub opened_by: String,
    pub waits: Waits,
}

/// The workers of the swarm `captain` leads and its `starts` that are no
/// session yet, as `subagent_list` reads them: the workers oldest first, then
/// the starts in the order they were asked for. A worker another worker
/// started sits under that one.
pub fn facts(captain: &str, workers: &[Worker], starts: &[Start], now: u64) -> Vec<Fact> {
    let host = |opener: &str| {
        (opener != captain && workers.iter().any(|w| w.id == opener)).then(|| opener.to_string())
    };
    let mut out: Vec<Fact> = workers
        .iter()
        .map(|w| {
            let asking = w.status == Status::NeedsInput;
            let asks = w.asks.as_deref().map(first_line).unwrap_or_default();
            let rests = matches!(w.status, Status::Idle | Status::Error);
            let stopped = (w.stopped.as_ref().filter(|_| w.status == Status::Idle)).map(|by| {
                match by {
                    StoppedBy::You => t!("swarm-row-stopped"),
                    StoppedBy::Session(name) => t!("swarm-row-stopped-by", name = name.as_str()),
                }
                .to_string()
            });
            Fact {
                id: w.id.clone(),
                name: w.title.clone(),
                state: Some(match w.status {
                    Status::Working | Status::NeedsInput => SubagentState::Running,
                    Status::Idle if stopped.is_some() => SubagentState::Cancelled,
                    Status::Idle => SubagentState::Completed,
                    Status::Error => SubagentState::Failed,
                }),
                started: w.since,
                ended: rests.then_some(w.since),
                host: host(&w.opened_by),
                // Only a question that reached the person needs them.
                asks: (asking && !w.held).then(|| asks.to_string()),
                doing: match asking && w.held && !asks.is_empty() {
                    true => Some(t!("swarm-row-waits-captain", what = asks).to_string()),
                    false => w.doing.clone(),
                },
                // A worker that waits on its captain is not quiet.
                last_at: w.last_at.filter(|_| !asking),
                said: stopped.or_else(|| w.said.clone()),
                ..Fact::default()
            }
        })
        .collect();
    out.extend(starts.iter().map(|s| {
        let (queued, making) = match &s.waits {
            Waits::Environment(since) => (None, Some(*since)),
            Waits::Place(..=1) => (Some(t!("swarm-row-queued-next")), None),
            Waits::Place(n) => (Some(t!("swarm-row-queued-place", place = *n)), None),
            Waits::Limit => (Some(t!("swarm-row-queued-limit")), None),
            Waits::After(name) => (
                Some(t!("swarm-row-queued-after", name = name.as_str())),
                None,
            ),
        };
        Fact {
            id: s.id.clone(),
            name: s.title.clone(),
            started: making.unwrap_or(now),
            host: host(&s.opened_by),
            doing: making.map(|_| t!("swarm-row-starting").to_string()),
            queued: queued.map(|q| q.to_string()),
            ..Fact::default()
        }
    }));
    out
}

/// The count beside the Swarm heading: "6 · 1 needs you · 3 working", and
/// "6 · stopped · 1 failed" once its captain was stopped and nothing of the
/// swarm runs or waits to start.
pub fn heading(lines: &[Line], captain_stopped: bool) -> String {
    let tally = subagent_list::tally(lines);
    let count = |s: Standing| lines.iter().filter(|l| l.standing == s).count();
    let at_rest = tally.needs_you + tally.working + count(Standing::Queued) == 0;
    if !captain_stopped || !at_rest {
        return subagent_list::tally_words(tally);
    }
    let mut parts = vec![tally.total.to_string(), t!("swarm-stopped").to_string()];
    match count(Standing::Failed) {
        0 => {}
        failed => parts.push(t!("swarm-count-failed", count = failed).to_string()),
    }
    parts.join(" · ")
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

/// What one `arakun agent start` came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launched {
    /// The session it started, by its id.
    Session(String),
    /// It was queued, under this ticket.
    Queued(String),
}

/// One start a turn made, for the card under the turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The `--title` it asked for, when the call's titles and its starts can
    /// be told apart one by one.
    pub title: Option<String>,
    pub what: Launched,
}

/// The starts in `entries`, a turn's, in the order they were made: each line
/// its `arakun agent start` and `new` calls printed that begins with the id
/// of a session of `known`, or with a queued start's ticket. A start that
/// failed is none.
pub fn launches(entries: &[Arc<Entry>], known: &[&str]) -> Vec<Launch> {
    let mut out: Vec<Launch> = Vec::new();
    let calls = entries.iter().filter_map(|e| match &**e {
        Entry::Tool(call) if !call.is_subagent() && starts_sessions(call) => Some(call),
        _ => None,
    });
    for call in calls {
        let mut made = Vec::new();
        for line in call_output(call).lines() {
            let mut words = line.split_whitespace();
            let what = match (words.next(), words.next()) {
                // l10n: the first word `arakun agent start` prints for a queued start.
                (Some("queued"), Some(ticket)) => Launched::Queued(ticket.to_string()),
                (Some(id), _) if known.contains(&id) => Launched::Session(id.to_string()),
                _ => continue,
            };
            // An agent hands the same output over more than once.
            let seen = |l: &Launch| l.what == what;
            if !made.contains(&what) && !out.iter().any(seen) {
                made.push(what);
            }
        }
        // One start that failed in between, and no title is known to be
        // the title of any of them.
        let mut titles = flag_values(&call_command(call), "--title");
        if titles.len() != made.len() {
            titles.clear();
        }
        let mut titles = titles.into_iter();
        out.extend(made.into_iter().map(|what| Launch {
            title: titles.next(),
            what,
        }));
    }
    out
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
    use crate::agent::subagent_list;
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
        let note = captain_note(&AgentKind::Claude, 4, false);
        for command in [
            "arakun agent start --agent claude --title",
            "--worktree",
            "at most 4 of your workers at once",
            "prints a ticket that `arakun agent status`, `wait` and `stop` take",
            "arakun agent send <id>",
            "arakun agent log <id>",
            "arakun agent stop <id>",
            "arakun agent pending",
            "arakun agent approve",
            "`deny`",
            "arakun vcs conflicts",
            "arakun vcs land <branch>",
        ] {
            assert!(note.contains(command), "{command}");
        }
        // Only Claude Code's workers default to its own agent.
        let other = captain_note(&AgentKind::Codex, 8, false);
        assert!(other.contains("arakun agent start --title"));
        assert!(!other.contains("start --agent claude"));
    }

    #[test]
    fn a_sandboxed_captain_is_told_only_what_its_socket_takes() {
        let note = captain_note(&AgentKind::Claude, 4, true);
        for kept in [
            "arakun agent start --agent claude --title",
            "arakun agent send <id>",
            "arakun agent log <id>",
            "arakun agent stop <id>",
            "`arakun agent status`, `wait` and `stop`",
            "they start only in this project",
            "without the project's setup script",
            "The user answers what your workers ask permission for.",
        ] {
            assert!(note.contains(kept), "{kept}");
        }
        // The sandbox socket refuses these, and Workers AI can't run inside.
        for refused in ["agent pending", "agent approve", "`deny`", "workers-ai"] {
            assert!(!note.contains(refused), "{refused}");
        }
        // Outside the sandbox nothing of it is said.
        let open = captain_note(&AgentKind::Claude, 4, false);
        assert!(!open.contains("sandbox") && open.contains("workers-ai"));
    }

    #[test]
    fn a_worker_is_one_the_captain_or_its_workers_started() {
        let link = |id, opened_by| Link { id, opened_by };
        let links = [
            link("captain", None),
            link("w1", Some("captain")),
            link("w2", Some("w1")),
            link("other", None),
            link("theirs", Some("other")),
        ];
        assert!(is_worker_of(&links, "captain", "w1"));
        assert!(is_worker_of(&links, "captain", "w2"));
        assert!(is_worker_of(&links, "w1", "w2"));
        // Not itself, not the session that started it, not another swarm's.
        assert!(!is_worker_of(&links, "captain", "captain"));
        assert!(!is_worker_of(&links, "w1", "captain"));
        assert!(!is_worker_of(&links, "captain", "theirs"));
        assert!(!is_worker_of(&links, "captain", "other"));
        // A whole id, never its start.
        assert!(!is_worker_of(&links, "captain", "w"));
        assert!(!is_worker_of(&links, "capt", "w1"));
        assert!(!is_worker_of(&links, "captain", ""));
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

    fn level(kind: AgentKind, mode: &str, auto_allow: bool) -> Level {
        Level {
            kind,
            mode: mode.into(),
            auto_allow,
        }
    }

    #[test]
    fn a_worker_is_never_less_careful_than_its_captain() {
        use AgentKind::{Claude, OpenCode};
        let asks = level(Claude, "acceptEdits", false);
        // Its own agent, no level named: the captain's.
        assert_eq!(
            worker_level(&asks, level(Claude, "", false)),
            Ok(level(Claude, "acceptEdits", false))
        );
        // A level the command names stays, unless it never asks.
        assert_eq!(
            worker_level(&asks, level(Claude, "plan", false)),
            Ok(level(Claude, "plan", false))
        );
        let refused = worker_level(&asks, level(Claude, "bypassPermissions", false));
        assert!(
            refused
                .unwrap_err()
                .starts_with("--mode bypassPermissions:")
        );
        // OpenCode allows its own tool calls unless told to ask: under a
        // captain that asks, it asks.
        assert_eq!(
            worker_level(&asks, level(OpenCode, "", true)),
            Ok(level(OpenCode, "", false))
        );
        // A captain that never asks can start workers that never ask.
        for free in [
            level(Claude, "bypassPermissions", false),
            level(OpenCode, "", true),
        ] {
            assert_eq!(
                worker_level(&free, level(Claude, "bypassPermissions", false)),
                Ok(level(Claude, "bypassPermissions", false))
            );
            assert_eq!(
                worker_level(&free, level(OpenCode, "", true)).map(|l| l.auto_allow),
                Ok(true)
            );
        }
        // Another agent than the captain's starts at its own default.
        let other = worker_level(&level(OpenCode, "build", false), level(Claude, "", false));
        assert_eq!(other, Ok(level(Claude, "", false)));
    }

    fn member<'a>(id: &'a str, opened_by: Option<&'a str>, status: Status) -> Member<'a> {
        Member {
            id,
            opened_by,
            status,
            settled: false,
        }
    }

    /// A captain `c` with one worker in each of `states`, named `w0`, `w1`, …
    fn swarm_of(states: &[Status]) -> Vec<Member<'static>> {
        const NAMES: [&str; 6] = ["w0", "w1", "w2", "w3", "w4", "w5"];
        let mut members = vec![member("c", None, Status::Working)];
        for (name, status) in NAMES.iter().zip(states) {
            members.push(member(name, Some("c"), *status));
        }
        members
    }

    const FOUR: Limits = Limits {
        at_once: 4,
        in_all: 24,
    };

    #[test]
    fn a_swarm_is_counted_from_its_first_opener_down() {
        let members = [
            member("c", None, Status::Idle),
            member("w", Some("c"), Status::Working),
            member("ww", Some("w"), Status::NeedsInput),
            member("other", None, Status::Working),
            member("x", Some("other"), Status::Working),
        ];
        assert_eq!(workers_of(&members, 0), [1, 2]);
        assert_eq!(workers_of(&members, 1), [2]);
        assert_eq!(root_of(&members, 2), 0);
        assert_eq!(root_of(&members, 0), 0);
        // A worker of a worker takes a place of the same swarm.
        assert_eq!(places_taken(&members, 0, 0), 2);
        assert_eq!(places_taken(&members, 3, 1), 2);
    }

    #[test]
    fn a_start_under_the_limit_starts_and_one_at_it_is_queued() {
        use Status::{Error, Idle, NeedsInput, Working};
        let none = Coming::default();
        let three = swarm_of(&[Working, Working, NeedsInput]);
        assert_eq!(admit(&three, 0, FOUR, none, None), Admit::Start);
        let four = swarm_of(&[Working, Working, NeedsInput, Working]);
        assert_eq!(admit(&four, 0, FOUR, none, None), Admit::Queue(Why::Place));
        // A worker whose turn ended or failed has given its place back.
        let ended = swarm_of(&[Working, Working, Idle, Error, Working]);
        assert_eq!(admit(&ended, 0, FOUR, none, None), Admit::Start);
        // A start whose environment is being made holds a place.
        let making = Coming { making: 1, ..none };
        assert_eq!(
            admit(&three, 0, FOUR, making, None),
            Admit::Queue(Why::Place)
        );
        // Starts leave the queue in the order they came: no start passes one in line.
        let in_line = Coming { in_line: 1, ..none };
        assert_eq!(
            admit(&swarm_of(&[Idle]), 0, FOUR, in_line, None),
            Admit::Queue(Why::Place)
        );
    }

    #[test]
    fn a_swarm_at_its_most_workers_refuses_a_start() {
        let few = Limits {
            at_once: 4,
            in_all: 3,
        };
        let none = Coming::default();
        let mut members = swarm_of(&[Status::Idle, Status::Idle, Status::Working]);
        assert_eq!(
            admit(&members, 0, few, none, None),
            Admit::Refuse(Why::InAll(3))
        );
        // Archiving a finished one makes room.
        members[1].settled = true;
        assert_eq!(admit(&members, 0, few, none, None), Admit::Start);
        // A start that is queued counts as a worker to come.
        let held = Coming { held: 1, ..none };
        assert_eq!(
            admit(&members, 0, few, held, None),
            Admit::Refuse(Why::InAll(3))
        );
        assert!(Why::InAll(3).to_string().contains("its 3 workers"));
    }

    #[test]
    fn a_claude_worker_waits_while_the_5_hour_limit_is_nearly_used() {
        let idle = swarm_of(&[Status::Idle]);
        let held = admit(&idle, 0, FOUR, Coming::default(), Some(90));
        assert_eq!(held, Admit::Queue(Why::Quota(90)));
        assert_eq!(Why::Quota(90).to_string(), "waiting-quota(90%)");
        assert_eq!(Why::Place.to_string(), "waiting-place");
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

    fn worker(id: &str, opened_by: &str, status: Status) -> Worker {
        Worker {
            id: id.into(),
            title: format!("Title of {id}"),
            opened_by: opened_by.into(),
            status,
            since: 100,
            asks: None,
            held: false,
            doing: None,
            last_at: None,
            said: None,
            stopped: None,
        }
    }

    fn start(id: &str, waits: Waits) -> Start {
        Start {
            id: id.into(),
            title: format!("Title of {id}"),
            opened_by: "cap".into(),
            waits,
        }
    }

    fn listed(workers: &[Worker], starts: &[Start]) -> Vec<subagent_list::Line> {
        subagent_list::lines_of(
            &facts("cap", workers, starts, 200),
            subagent_list::Kind::Workers,
            200,
        )
    }

    #[test]
    fn a_swarm_lists_the_asking_first_then_working_failed_queued_and_done() {
        let mut asks = worker("asks", "cap", Status::NeedsInput);
        asks.asks = Some("run npm test".into());
        let mut under = worker("under", "works", Status::Working);
        under.doing = Some("Editing routes/auth.ts".into());
        let workers = [
            worker("done", "cap", Status::Idle),
            worker("works", "cap", Status::Working),
            asks,
            worker("failed", "cap", Status::Error),
            under,
        ];
        let lines = listed(&workers, &[start("q1", Waits::Place(1))]);
        let ids: Vec<&str> = lines.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["asks", "works", "under", "failed", "q1", "done"]);
        // A worker's own worker sits under it; the captain's sit at the top.
        let depths: Vec<usize> = lines.iter().map(|l| l.depth).collect();
        assert_eq!(depths, [0, 0, 1, 0, 0, 0]);
        assert_eq!(lines[0].says, "Needs you: run npm test");
        assert_eq!(lines[2].says, "Editing routes/auth.ts");
        assert_eq!(
            subagent_list::tally(&lines),
            subagent_list::Tally {
                total: 6,
                needs_you: 1,
                working: 2
            }
        );
        // A turn that ended ran no longer; a working one runs to now.
        assert_eq!((lines[5].ended, lines[1].secs), (Some(100), 100));
    }

    #[test]
    fn a_question_the_captain_may_still_answer_does_not_need_you() {
        let mut held = worker("held", "cap", Status::NeedsInput);
        held.asks = Some("run npm test\nin the app folder".into());
        held.held = true;
        // No step for long: it waits, it is not stuck.
        held.last_at = Some(1);
        let lines = listed(std::slice::from_ref(&held), &[]);
        assert_eq!(lines[0].standing, subagent_list::Standing::Working);
        assert_eq!(lines[0].says, "Waiting on the captain: run npm test");
        held.held = false;
        let lines = listed(&[held], &[]);
        assert_eq!(lines[0].standing, subagent_list::Standing::NeedsYou);
        assert_eq!(lines[0].says, "Needs you: run npm test");
        // One that asks in no words still needs the person.
        let lines = listed(&[worker("mute", "cap", Status::NeedsInput)], &[]);
        assert_eq!(lines[0].standing, subagent_list::Standing::NeedsYou);
        assert_eq!(lines[0].says, "Needs you");
    }

    #[test]
    fn a_queued_start_says_what_it_waits_for() {
        let starts = [
            start("q1", Waits::Place(1)),
            start("q2", Waits::Limit),
            start("q3", Waits::Place(2)),
            start("q4", Waits::After("Billing routes".into())),
            start("q5", Waits::Place(3)),
        ];
        let lines = listed(&[], &starts);
        let says: Vec<&str> = lines.iter().map(|l| l.says.as_str()).collect();
        assert_eq!(
            says,
            [
                "Queued: starts when one finishes",
                "Queued: waits for the 5-hour limit to drop",
                "Queued: number 2 in line",
                "Queued: starts after Billing routes",
                "Queued: number 3 in line",
            ]
        );
        assert!(
            lines
                .iter()
                .all(|l| l.standing == subagent_list::Standing::Queued)
        );
    }

    #[test]
    fn a_start_whose_environment_is_made_works_and_sits_under_its_opener() {
        let mut making = start("m1", Waits::Environment(150));
        making.opened_by = "works".into();
        let lines = listed(&[worker("works", "cap", Status::Working)], &[making]);
        assert_eq!(lines[1].id, "m1");
        assert_eq!(lines[1].depth, 1);
        assert_eq!(lines[1].standing, subagent_list::Standing::Working);
        assert_eq!(lines[1].says, "Making its environment…");
        assert_eq!(lines[1].secs, 50);
        // Its opener waits on it, as on any worker.
        assert_eq!(lines[0].says, "Waiting on 1 worker");
    }

    fn waiting<'a>(ticket: &'a str, root: Option<&'a str>, after: Option<&'a str>) -> Waiting<'a> {
        Waiting {
            ticket,
            root,
            after,
        }
    }

    #[test]
    fn stop_all_takes_the_queued_starts_then_the_working_and_the_captain_last() {
        let members = [
            member("c", None, Status::Working),
            member("w", Some("c"), Status::Working),
            member("ww", Some("w"), Status::NeedsInput),
            member("done", Some("c"), Status::Idle),
            member("failed", Some("c"), Status::Error),
            member("other", None, Status::Working),
            member("x", Some("other"), Status::Working),
        ];
        let queue = [
            waiting("q1", Some("c"), None),
            // Another swarm's start stays in line.
            waiting("q2", Some("other"), None),
            waiting("q3", Some("c"), Some("w")),
            // A person asked for these: the stop of the session each waits
            // for would start it all the same.
            waiting("q4", None, Some("ww")),
            waiting("q5", None, Some("x")),
            waiting("q6", None, Some("c")),
        ];
        let plan = stop_plan(&members, 0, &queue);
        assert_eq!(plan.drop, ["q1", "q3", "q4", "q6"]);
        // A worker of a worker is stopped too, a finished or failed one is not.
        assert_eq!(plan.stop, ["w", "ww", "c"]);
    }

    #[test]
    fn stop_all_leaves_a_captain_that_rests_out_of_the_stops() {
        let mut members = swarm_of(&[Status::Idle, Status::NeedsInput]);
        members[0].status = Status::Idle;
        let plan = stop_plan(&members, 0, &[]);
        assert!(plan.drop.is_empty());
        assert_eq!(plan.stop, ["w1"]);
    }

    #[test]
    fn a_report_is_read_back_from_its_prompt() {
        let done = report_text("w1", "Billing routes", Ok("Moved.\n\n9 tests pass."));
        assert_eq!(
            reports(&done),
            [Report {
                id: "w1",
                title: "Billing routes",
                failed: false,
                message: "Moved.\n\n9 tests pass.",
            }]
        );
        let failed = report_text(
            "w2",
            "Say \"hi\" (twice)",
            Err("The usage limit was reached"),
        );
        let joined = format!("{done}\n\n{failed}");
        let both = reports(&joined);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].message, "Moved.\n\n9 tests pass.");
        assert_eq!((both[1].id, both[1].title), ("w2", "Say \"hi\" (twice)"));
        assert!(both[1].failed);
        assert_eq!(both[1].message, "The usage limit was reached");
        // A turn that ended with no words still reported.
        let silent = report_text("w3", "Docs", Ok(""));
        assert_eq!(reports(silent.trim())[0].message, "");
    }

    #[test]
    fn only_a_whole_report_reads_as_one() {
        // A person may start a prompt the same way.
        assert!(reports("Report from the session yesterday: what went wrong?").is_empty());
        assert!(reports("Go on with the header").is_empty());
        let report = report_text("w1", "Billing routes", Ok("Done."));
        assert!(reports(&format!("See this:\n\n{report}")).is_empty());
        // A worker that quotes a line like a report's sends one report.
        let quoting = report_text("w1", "A", Ok("It said:\n\nReport from the session I read."));
        let read = reports(&quoting);
        assert_eq!(read.len(), 1);
        assert_eq!(
            read[0].message,
            "It said:\n\nReport from the session I read."
        );
    }

    #[test]
    fn a_turns_starts_are_read_from_what_the_calls_printed() {
        let said = |out: &str| format!("{out}\n");
        let entries = [
            shell_call(
                "arakun agent start --title 'Auth routes' go && arakun agent start --title Billing go",
                &said("w1  claude  /repo\nw2  claude  /repo"),
            ),
            // The same output comes twice, and a line of the agent's own.
            shell_call(
                "arakun agent start --title Docs write",
                "queued  q3  waiting-place\nqueued  q3  waiting-place\nnote: w1 is busy",
            ),
            // One of two failed: whose title is left is not known.
            shell_call(
                "arakun agent start --title A x; arakun agent start --title B y",
                "error: no such model\nw4  claude  /repo",
            ),
            shell_call("ls", "w9"),
        ];
        let launch = |title: Option<&str>, what| Launch {
            title: title.map(str::to_string),
            what,
        };
        assert_eq!(
            launches(&entries, &["w1", "w2", "w4", "w9"]),
            [
                launch(Some("Auth routes"), Launched::Session("w1".into())),
                launch(Some("Billing"), Launched::Session("w2".into())),
                launch(Some("Docs"), Launched::Queued("q3".into())),
                launch(None, Launched::Session("w4".into())),
            ]
        );
        assert!(launches(&entries[3..], &["w9"]).is_empty());
    }

    #[test]
    fn reports_that_wait_are_counted_one_by_one() {
        let report = |id: &str| report_text(id, "Billing routes", Ok("Done.\n\nAll tests pass."));
        let joined = format!("{}\n\n{}", report("a"), report("b"));
        assert_eq!(reports_in(&[]), 0);
        assert_eq!(reports_in(&["Go on with the header".to_string()]), 0);
        assert_eq!(reports_in(std::slice::from_ref(&joined)), 2);
        assert_eq!(reports_in(&["Go on".to_string(), joined, report("c")]), 3);
    }

    #[test]
    fn a_stopped_worker_says_who_stopped_it() {
        let mut by_you = worker("you", "cap", Status::Idle);
        by_you.stopped = Some(StoppedBy::You);
        by_you.said = Some("Half of the routes moved.".into());
        let mut by_captain = worker("captain", "cap", Status::Idle);
        by_captain.stopped = Some(StoppedBy::Session("Split the billing work".into()));
        // It works again: the stop is behind it.
        let mut again = worker("again", "cap", Status::Working);
        again.stopped = Some(StoppedBy::You);
        let lines = listed(&[by_you, by_captain, again], &[]);
        let row = |id: &str| lines.iter().find(|l| l.id == id).unwrap();
        assert_eq!(row("you").standing, subagent_list::Standing::Stopped);
        assert_eq!(row("you").says, "Stopped by you");
        assert_eq!(row("captain").says, "Stopped by Split the billing work");
        assert_eq!(row("again").standing, subagent_list::Standing::Working);
    }

    #[test]
    fn the_heading_says_stopped_once_nothing_of_a_stopped_swarm_runs() {
        let mut stopped = worker("s", "cap", Status::Idle);
        stopped.stopped = Some(StoppedBy::You);
        let rests = [
            stopped,
            worker("f", "cap", Status::Error),
            worker("d", "cap", Status::Idle),
        ];
        assert_eq!(
            heading(&listed(&rests, &[]), true),
            "3 · stopped · 1 failed"
        );
        assert_eq!(heading(&listed(&rests, &[]), false), "3");
        assert_eq!(heading(&listed(&rests[2..], &[]), true), "1 · stopped");
        // Its captain was stopped alone: the workers go on.
        let works = [worker("w", "cap", Status::Working)];
        assert_eq!(heading(&listed(&works, &[]), true), "1 · 1 working");
        let queued = [start("q1", Waits::Place(1))];
        assert_eq!(heading(&listed(&[], &queued), true), "1");
    }
}
