//! `arakun agent …`: OpenCode and Workers AI sessions an agent starts and follows from its
//! shell (see `crate::control`). They are ordinary sessions, listed in their
//! environment's sidebar, so the user can open one and watch it work.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use futures::channel::oneshot;
use gpui::{App, AppContext as _, Context, SharedString, Window};

use super::sessions::{next_picks, status_of};
use super::{PendingEnv, Shell};
use crate::agent::log::{head, render_log};
use crate::agent::swarm::{self, HANDOFF_MAX_BYTES, REPORT_START, report_text};
use crate::agent::{AgentKind, Entry, Setting, Thread, ThreadStatus, TicketNow, plan, workers_ai};
use crate::automation::limits::NEARLY_USED_PCT;
use crate::control::{self, Reply, Request};
use crate::island::AlertKind;
use crate::model::{self, Status};
use crate::phone::wire;
use crate::state;

/// Resume quota-held Claude chains once the 5-hour window drops below this percent.
const CHAIN_RESUME_PCT: u64 = 85;

/// A start that waits: for the session `--after` names, for Claude's 5-hour
/// limit, or for a place in its swarm.
#[derive(Clone, Debug)]
pub(super) struct PendingChain {
    /// What `arakun agent status`, `wait` and `stop` take in place of its
    /// session's id until that exists.
    pub ticket: SharedString,
    pub why: Wait,
    /// The session whose swarm it counts in, the first of its opener's line;
    /// `None` when no session of this window asked for it.
    pub root: Option<SharedString>,
    pub req: Request,
}

/// What a queued start waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Wait {
    /// The turn of this session to end (`--after`).
    After(SharedString),
    /// Claude's 5-hour limit to drop under [`CHAIN_RESUME_PCT`].
    Quota,
    /// A place in its swarm.
    Place,
}

impl std::fmt::Display for Wait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wait::After(id) => write!(f, "after={id}"),
            Wait::Quota => f.write_str("waiting-quota"),
            Wait::Place => f.write_str("waiting-place"),
        }
    }
}

/// The starts that wait, and what became of the ones that left the queue.
#[derive(Default)]
pub(super) struct Queue {
    pub chains: Vec<PendingChain>,
    /// The starts that left the queue, by their ticket.
    left: HashMap<SharedString, Left>,
    /// The session that asked for each start, by its ticket, whatever became
    /// of the start since. A start no session asked for has none.
    openers: HashMap<SharedString, SharedString>,
    /// The starts whose environment is being made: each holds a place of its
    /// swarm meanwhile.
    making: Vec<Making>,
    issued: u32,
    /// How many starts got a name in `making`.
    made: u32,
    /// The Unix second it began: tickets count from `q1` again with it.
    since: u64,
}

/// A start whose environment is being made.
#[derive(Clone, Debug)]
struct Making {
    /// What the Swarm section lists it under until its session exists.
    key: SharedString,
    /// The first session of its swarm, where it holds a place.
    root: SharedString,
    opener: SharedString,
    title: SharedString,
    /// Unix seconds it began.
    since: u64,
    /// Stop all stopped its swarm meanwhile: it starts no session.
    stopped: bool,
}

/// What became of a start that left the queue.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Left {
    /// Its environment is being made, under this title.
    Starting(SharedString),
    Session(SharedString),
    Failed(String),
}

/// What a ticket names now.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ticketed {
    /// No session yet, and what it waits for.
    Waiting(String),
    Session(SharedString),
    Failed(String),
}

impl Queue {
    /// An empty queue, begun at the Unix second `now`.
    pub(super) fn begun(now: u64) -> Self {
        Self {
            since: now,
            ..Self::default()
        }
    }

    /// Every ticket it gave out and what each names now, for the start
    /// cards in a transcript, with the second the tickets count from.
    pub(super) fn tickets(&self) -> (Vec<(String, TicketNow)>, u64) {
        let waiting = (self.chains.iter())
            .map(|c| (&c.ticket, TicketNow::Waiting(title_of(&c.req).to_string())));
        let left = self.left.iter().map(|(ticket, left)| {
            let now = match left {
                Left::Starting(title) => TicketNow::Waiting(title.to_string()),
                Left::Session(id) => TicketNow::Session(id.to_string()),
                Left::Failed(_) => TicketNow::Dropped,
            };
            (ticket, now)
        });
        let mut all: Vec<(String, TicketNow)> = (waiting.chain(left))
            .map(|(ticket, now)| (ticket.to_string(), now))
            .collect();
        // In the order they were given out, the same on every draw.
        all.sort_by_key(|(ticket, _)| (ticket.len(), ticket.clone()));
        (all, self.since)
    }

    /// Queues a start and returns the ticket that names it.
    fn push(&mut self, why: Wait, root: Option<SharedString>, req: Request) -> SharedString {
        self.issued += 1;
        let ticket: SharedString = format!("q{}", self.issued).into();
        if !opener_of(&req).is_empty() {
            self.openers
                .insert(ticket.clone(), opener_of(&req).to_string().into());
        }
        self.chains.push(PendingChain {
            ticket: ticket.clone(),
            why,
            root,
            req,
        });
        ticket
    }

    /// The session that asked for the start `ticket` names.
    pub(super) fn opener(&self, ticket: &str) -> Option<&str> {
        self.openers.get(ticket).map(SharedString::as_ref)
    }

    fn named(&self, ticket: &str) -> Option<Ticketed> {
        if let Some(c) = self.chains.iter().find(|c| c.ticket.as_ref() == ticket) {
            return Some(Ticketed::Waiting(c.why.to_string()));
        }
        Some(match self.left.get(ticket)? {
            // l10n: a reply to `arakun agent`, printed in the terminal.
            Left::Starting(_) => Ticketed::Waiting("starting".into()),
            Left::Session(id) => Ticketed::Session(id.clone()),
            Left::Failed(why) => Ticketed::Failed(why.clone()),
        })
    }

    /// The starts of the swarm `root` leads that are no session yet.
    fn coming(&self, root: &str) -> swarm::Coming {
        let queued = |c: &&PendingChain| c.root.as_deref() == Some(root);
        let in_line = |c: &&PendingChain| c.why == Wait::Place;
        let all = self.chains.iter().filter(queued).count();
        let in_line = self.chains.iter().filter(queued).filter(in_line).count();
        swarm::Coming {
            making: self
                .making
                .iter()
                .filter(|m| m.root.as_ref() == root)
                .count(),
            in_line,
            held: all - in_line,
        }
    }

    /// The first start in line for a place whose swarm has one free. The
    /// starts of one swarm leave in the order they came: a swarm that is full
    /// for its first keeps the ones behind it too.
    fn next_placed(&self, members: &[swarm::Member], limits: swarm::Limits) -> Option<usize> {
        let mut full: Vec<&str> = Vec::new();
        for (i, c) in self.chains.iter().enumerate() {
            let Some(root) = c.root.as_deref().filter(|_| c.why == Wait::Place) else {
                continue;
            };
            if full.contains(&root) {
                continue;
            }
            // A swarm whose first session is gone has nothing left to count.
            let taken = members
                .iter()
                .position(|m| m.id == root)
                .map(|at| swarm::places_taken(members, at, self.coming(root).making));
            if taken.is_none_or(|n| n < limits.at_once) {
                return Some(i);
            }
            full.push(root);
        }
        None
    }

    /// Notes that the environment of the start `req`, of the swarm `root`
    /// leads, is being made. Returns the name to take it back by.
    fn make(&mut self, root: SharedString, req: &Request) -> SharedString {
        self.made += 1;
        let key: SharedString = format!("making-{}", self.made).into();
        self.making.push(Making {
            key: key.clone(),
            root,
            opener: opener_of(req).to_string().into(),
            title: title_of(req),
            since: model::unix_now(),
            stopped: false,
        });
        key
    }

    /// The environment of the start `key` names is there, or could not be
    /// made: it holds its place no more. Whether Stop all stopped its swarm
    /// meanwhile.
    fn made(&mut self, key: &str) -> bool {
        let at = self.making.iter().position(|m| m.key.as_ref() == key);
        at.is_some_and(|at| self.making.remove(at).stopped)
    }

    /// Takes the start `ticket` names out of the queue: it never starts, and
    /// whoever waits for it hears so. Whether it was there.
    fn stop(&mut self, ticket: &str) -> bool {
        let Some(at) = (self.chains.iter()).position(|c| c.ticket.as_ref() == ticket) else {
            return false;
        };
        let chain = self.chains.remove(at);
        // l10n: a reply to `arakun agent`, printed in the terminal.
        let stopped = Left::Failed("stopped before it started".into());
        self.left.insert(chain.ticket, stopped);
        true
    }

    /// What Stop all does to the swarm session `captain` leads
    /// (`swarm::stop_plan`); `None` when no session has that id.
    pub(super) fn stop_plan(
        &self,
        members: &[swarm::Member],
        captain: &str,
    ) -> Option<swarm::StopPlan> {
        let root = members.iter().position(|m| m.id == captain)?;
        let waiting: Vec<swarm::Waiting> = (self.chains.iter())
            .map(|c| swarm::Waiting {
                ticket: &c.ticket,
                root: c.root.as_deref(),
                after: match &c.why {
                    Wait::After(id) => Some(id.as_ref()),
                    _ => None,
                },
            })
            .collect();
        Some(swarm::stop_plan(members, root, &waiting))
    }

    /// The queue's part of `plan`, which comes before any turn is stopped:
    /// the queued starts leave the queue, and the starts of `captain`'s
    /// swarm whose environment is being made start no session.
    pub(super) fn stop_starts(&mut self, plan: &swarm::StopPlan, captain: &str) {
        for ticket in &plan.drop {
            self.stop(ticket);
        }
        for making in self
            .making
            .iter_mut()
            .filter(|m| m.root.as_ref() == captain)
        {
            making.stopped = true;
        }
    }

    /// The starts that are no session yet and that a session `in_swarm`
    /// asked for, as the Swarm section lists them: the ones whose
    /// environment is being made, then the queued in the order they came.
    /// `title` names the session a start waits to come after.
    pub(super) fn starts(
        &self,
        in_swarm: impl Fn(&str) -> bool,
        title: impl Fn(&str) -> Option<String>,
    ) -> Vec<swarm::Start> {
        let making = self.making.iter().filter(|m| in_swarm(&m.opener));
        let mut out: Vec<swarm::Start> = making
            .map(|m| swarm::Start {
                id: m.key.to_string(),
                title: m.title.to_string(),
                opened_by: m.opener.to_string(),
                waits: swarm::Waits::Environment(m.since),
            })
            .collect();
        // A start's place is in its whole swarm's line, whoever asked for it.
        let place = |c: &PendingChain| {
            let line = self.chains.iter().filter(|o| o.why == Wait::Place);
            let before = line
                .filter(|o| o.root == c.root)
                .take_while(|o| o.ticket != c.ticket);
            before.count() + 1
        };
        let queued = self.chains.iter().filter(|c| in_swarm(opener_of(&c.req)));
        out.extend(queued.map(|c| swarm::Start {
            id: c.ticket.to_string(),
            title: title_of(&c.req).to_string(),
            opened_by: opener_of(&c.req).to_string(),
            waits: match &c.why {
                Wait::Place => swarm::Waits::Place(place(c)),
                Wait::Quota => swarm::Waits::Limit,
                Wait::After(id) => swarm::Waits::After(title(id).unwrap_or_else(|| id.to_string())),
            },
        }));
        out
    }

    /// Takes the queued starts a removed session leaves without a purpose:
    /// the ones it asked for, and the ones of the swarm it led.
    pub(super) fn forget(&mut self, id: &str) {
        self.chains
            .retain(|c| c.root.as_deref() != Some(id) && opener_of(&c.req) != id);
    }
}

/// The session whose agent asked for the start `req`; empty when a person
/// ran the command.
fn opener_of(req: &Request) -> &str {
    req.args.get(control::OPENER_ARG).map_or("", String::as_str)
}

/// The title the session of the start `req` gets: the one it names, else the
/// first line of its prompt.
fn title_of(req: &Request) -> SharedString {
    let arg = |i: usize| req.args.get(i).map_or("", String::as_str);
    let first = || arg(5).lines().map(str::trim).find(|l| !l.is_empty());
    match arg(3) {
        "" => head(first().unwrap_or(""), TITLE_CHARS),
        title => title.to_string(),
    }
    .into()
}

/// How far a start has come when [`Shell::agent_new`] reads it.
#[derive(Debug)]
enum Stage {
    /// Asked for just now: the limits of its swarm still apply.
    Asked,
    /// Out of the queue: it has its place.
    Placed,
    /// Its environment was made while it held its place.
    Made(PathBuf),
}

impl Stage {
    fn made(self) -> Option<PathBuf> {
        match self {
            Stage::Made(path) => Some(path),
            Stage::Asked | Stage::Placed => None,
        }
    }
}

impl Shell {
    pub(super) fn agent_command(
        &mut self,
        req: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let arg = |i: usize| req.args.get(i).map_or("", String::as_str);
        let sub = arg(0);
        if sub == "new" {
            let mut deferred = false;
            let reply = self.agent_new(req, Stage::Asked, &mut deferred, window, cx);
            // `agent new --worktree` is routed to `agent_new_worktree` before this.
            return if deferred {
                // l10n: CLI output stays English.
                Reply::err("could not create the environment here")
            } else {
                reply
            };
        }
        if sub == "ls" {
            let mut all = false;
            let mut working = false;
            let mut limit = None;
            for flag in req.args.iter().skip(1) {
                match flag.as_str() {
                    "all" => all = true,
                    "working" => working = true,
                    s if let Some(n) = s.strip_prefix("limit=").and_then(|n| n.parse().ok()) => {
                        limit = Some(n);
                    }
                    _ => {}
                }
            }
            return Reply::ok(self.agent_listing(all, working, limit, cx));
        }
        if sub == "pending" {
            return Reply::ok(self.window_pending(arg(1) == "json", cx));
        }
        // The ticket of a queued start stands for its session until that exists.
        let named = match self.start_queue.named(arg(1)) {
            Some(Ticketed::Waiting(why)) => {
                // The Swarm section lists the queue.
                cx.notify();
                return self.queued_command(sub, arg(1), &why);
            }
            Some(Ticketed::Failed(why)) if sub == "status" => {
                return Reply::ok(format!("{}\n{why}", wire::status(Status::Error)));
            }
            Some(Ticketed::Failed(why)) => {
                // l10n: a reply to `arakun agent`, printed in the terminal.
                return Reply::err(format!("{} never started: {why}", arg(1)));
            }
            Some(Ticketed::Session(id)) => id,
            None => arg(1).to_string().into(),
        };
        let (env_path, id) = match self.find_session(&named) {
            Ok(found) => found,
            Err(e) => return Reply::err(e),
        };
        #[cfg(feature = "bots")]
        if let Err(e) = self.bot_may_steer(&req.held, sub, &env_path, &id) {
            return Reply::err(e);
        }
        match sub {
            "status" => {
                let (status, _, error) = self.agent_state(&env_path, &id, cx);
                if let Some((perm_title, perm_id)) =
                    self.pending_permission_info(&env_path, &id, cx)
                {
                    // l10n: CLI output stays English.
                    // l10n: CLI output stays English.
                    return Reply::ok(format!("waiting\npermission: {perm_title} ({perm_id})"));
                }
                let last = match error {
                    Some(e) => e,
                    None if status == Status::Working => {
                        self.working_detail(&env_path, &id, cx).unwrap_or_default()
                    }
                    None => self
                        .with_entries(&id, cx, |entries| {
                            entries.iter().rev().find_map(|e| match &**e {
                                Entry::Agent { text } if !text.trim().is_empty() => {
                                    Some(text.trim().to_string())
                                }
                                _ => None,
                            })
                        })
                        .flatten()
                        .unwrap_or_default(),
                };
                Reply::ok(format!("{}\n{last}", wire::status(status)))
            }
            "approve" | "deny" => {
                let req_id = arg(2);
                let note = arg(3);
                self.resolve_window_permission(&env_path, &id, req_id, sub == "approve", note, cx)
            }
            "log" => {
                let lines = arg(2).parse().unwrap_or(control::AGENT_LOG);
                let (status, model, error) = self.agent_state(&env_path, &id, cx);
                let title = self
                    .find_env(&env_path)
                    .and_then(|e| Some(e.sessions[e.session_index(&id)?].title.clone()));
                let mut out = format!(
                    "{id}  {}  {model}  {}  {}",
                    wire::status(status),
                    title.unwrap_or_default(),
                    env_path.display()
                );
                if let Some(e) = error {
                    out.push_str(&format!("\nerror: {e}"));
                }
                let log = self
                    .with_entries(&id, cx, |entries| render_log(entries, lines))
                    .unwrap_or_default();
                out.push_str("\n\n");
                out.push_str(if log.is_empty() {
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    "(nothing yet)"
                } else {
                    &log
                });
                Reply::ok(out)
            }
            "send" => {
                if self.send_to_session(&env_path, &id, arg(2).to_string(), window, cx) {
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    Reply::ok(format!("sent to {id}"))
                } else {
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    Reply::err(format!("could not start the agent of {id}"))
                }
            }
            "stop" => {
                // The session whose agent ran the command. A person at a
                // terminal has none.
                let by = self.find_session(arg(2)).ok().and_then(|(path, by)| {
                    let by = self.session_mut(&path, &by)?;
                    Some(swarm::StoppedBy::Session(by.title.to_string()))
                });
                match self.stop_session(&env_path, &id, by.unwrap_or(swarm::StoppedBy::You), cx) {
                    true => Reply::ok(format!("stopping {id}")),
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    false => Reply::ok(format!("{id} is not working")),
                }
            }
            other => Reply::err(format!(
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "unknown command `arakun agent {other}` (see arakun help)"
            )),
        }
    }

    /// `arakun agent <sub> <ticket>` for a start that is no session yet and
    /// waits for `why`: `status` says so, and `stop` takes it out of the queue.
    fn queued_command(&mut self, sub: &str, ticket: &str, why: &str) -> Reply {
        match sub {
            "status" => Reply::ok(format!("{}\n{why}", control::QUEUED)),
            "stop" if self.start_queue.stop(ticket) => {
                // l10n: a reply to `arakun agent`, printed in the terminal.
                Reply::ok(format!("took {ticket} out of the queue"))
            }
            // l10n: a reply to `arakun agent`, printed in the terminal.
            _ => Reply::err(format!("{ticket} is {why} and has no session yet")),
        }
    }

    /// `arakun agent new`, from `[new, model, dir, title, ask, prompt, effort, mode, worktree, after,
    /// opener, report, lean, captain]` (older clients omit trailing optional elements; see
    /// `control::with_opener`).
    ///
    /// With `--worktree` and no environment made yet, everything is checked
    /// and `deferred` is set instead of starting: the caller makes the worktree
    /// off the window thread and calls again with its path.
    ///
    /// A start a session asked for is first held to its swarm's limits
    /// ([`Self::hold_start`]): the reply is then its ticket, not a session.
    fn agent_new(
        &mut self,
        req: &Request,
        stage: Stage,
        deferred: &mut bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let (model, dir, title, ask, prompt, rest) = match &req.args[..] {
            [_, model, dir, title, ask, prompt, rest @ ..] if rest.len() <= 8 => {
                (model, dir, title, ask, prompt, rest)
            }
            // l10n: a reply to `arakun agent`, printed in the terminal.
            _ => return Reply::err("arakun agent new: bad request (see arakun help)"),
        };
        let more = |i: usize| rest.get(i).map_or("", String::as_str);
        let (effort, mode, worktree, after) = (more(0), more(1), more(2) == "worktree", more(3));
        let (lean, captain) = (more(6) == "lean", more(7) == "captain");
        if lean && !model.starts_with("claude/") {
            // l10n: a reply to `arakun agent`, printed in the terminal.
            return Reply::err("--lean is for Claude Code (--model claude/<model>)");
        }
        if captain {
            let folder = if dir.is_empty() {
                req.cwd.as_path()
            } else {
                Path::new(dir)
            };
            if let Some(why) = super::swarm::cant_lead(model::Remote::is_path(folder)) {
                return Reply::err(format!("--captain: {why}"));
            }
        }
        if !after.is_empty() {
            return self.queue_chain(req, after, model, stage, deferred, window, cx);
        }
        #[cfg(feature = "bots")]
        let bot = self.bot_behind(&req.held, more(4));
        #[cfg(feature = "bots")]
        if let Some(bot) = &bot
            && let Err(e) = super::bots::may_start_worker(bot, model)
        {
            return Reply::err(e);
        }
        // A bot's worker is on the bot's agent and model, unless it asked for others.
        #[cfg(feature = "bots")]
        let own = bot.as_ref().and_then(|b| super::bots::worker_on(b, model));
        #[cfg(not(feature = "bots"))]
        let own: Option<(AgentKind, Vec<(Setting, String)>)> = None;
        let named = |s: Setting| {
            let picks = own.iter().flat_map(|(_, picks)| picks);
            let mut of = picks.filter(move |(p, _)| *p == s);
            of.next().map(|(_, v)| v.clone()).unwrap_or_default()
        };
        // The agents only a bot's own choice starts here, not `--agent`.
        let other = own.as_ref().map(|(agent, _)| *agent).filter(|a| {
            !matches!(
                a,
                AgentKind::Claude | AgentKind::OpenCode | AgentKind::WorkersAi
            )
        });
        let model = &match &own {
            Some((AgentKind::Claude, _)) => format!("claude/{}", named(Setting::Model)),
            Some(_) => named(Setting::Model),
            None => model.clone(),
        };
        let effort = &match effort {
            "" => named(Setting::Effort),
            asked => asked.to_string(),
        };
        #[cfg(feature = "bots")]
        let (say, mode) = match &bot {
            Some(bot) => super::bots::as_worker(bot, prompt, mode),
            None => (prompt.clone(), mode.to_string()),
        };
        #[cfg(not(feature = "bots"))]
        let (say, mode) = (prompt.clone(), mode.to_string());
        let asked = matches!(stage, Stage::Asked);
        // `claude/<model>`: a Claude Code session, visible in the app, its permissions
        // asked there as always (never auto-allowed from here).
        let direct = match other {
            Some(agent) => Some((agent, model.as_str())),
            None => model
                .strip_prefix("claude/")
                .map(|m| (AgentKind::Claude, m)),
        };
        if let Some((agent, claude)) = direct {
            let is_claude = agent == AgentKind::Claude;
            let offered: Vec<String> =
                crate::agent::acp_option(&crate::agent::catalog::claude_options(), Setting::Model)
                    .map(|o| o.options.iter().map(|c| c.id.to_string()).collect())
                    .unwrap_or_default();
            // `claude/` alone (`agent start --agent claude`) keeps Claude Code's default.
            if is_claude
                && !claude.is_empty()
                && !offered.is_empty()
                && !offered.iter().any(|m| m == claude)
            {
                return Reply::err(format!(
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    "Claude doesn't offer {claude}; pick one of: {}",
                    offered.join(", ")
                ));
            }
            let dir = if dir.is_empty() {
                req.cwd.clone()
            } else {
                PathBuf::from(dir)
            };
            // Claude's permissions are asked in the app as always: never
            // auto-allowed from here. Another agent of a bot has no mode here:
            // it is allowed what the bot does alone.
            #[cfg(feature = "bots")]
            let alone = bot.as_ref().is_some_and(super::bots::edits_alone);
            #[cfg(not(feature = "bots"))]
            let alone = false;
            let level = swarm::Level {
                kind: agent,
                mode: if is_claude { mode } else { String::new() },
                auto_allow: !is_claude && ask.is_empty() && alone,
            };
            let level = match self.worker_level(req, level, cx) {
                Ok(level) => level,
                Err(e) => return Reply::err(e),
            };
            if asked && let Some(held) = self.hold_start(req, cx) {
                return held;
            }
            let env_path = match self.target_env(req, &dir, worktree, stage.made(), window, cx) {
                Ok(Some(path)) => path,
                Ok(None) => {
                    *deferred = true;
                    return Reply::ok("");
                }
                Err(e) => return Reply::err(e),
            };
            let title: SharedString = match title.as_str() {
                "" => head(
                    prompt
                        .lines()
                        .map(str::trim)
                        .find(|l| !l.is_empty())
                        .unwrap_or(""),
                    TITLE_CHARS,
                ),
                t => t.to_string(),
            }
            .into();
            let mut extra = Vec::new();
            if !claude.is_empty() {
                extra.push((Setting::Model, claude.to_string()));
            }
            if !effort.is_empty() {
                extra.push((Setting::Effort, effort.to_string()));
            }
            // The permission mode (default, plan, acceptEdits, bypassPermissions):
            // a session asked to bypass is still asked about its tools in the app.
            if is_claude && !level.mode.is_empty() {
                extra.push((Setting::Mode, level.mode));
            }
            #[cfg(feature = "bots")]
            if bot.is_some()
                && let Err(e) = self.no_one_works_in(&env_path)
            {
                return Reply::err(e);
            }
            let Some(id) =
                self.start_session_with(&env_path, agent, title, say, false, extra, window, cx)
            else {
                return Reply::err(format!(
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    "could not start a session in {}",
                    env_path.display()
                ));
            };
            self.mark_opener(&env_path, &id, more(4), more(5) == "report", cx);
            #[cfg(feature = "bots")]
            self.mark_worker(&env_path, &id, bot.as_ref(), cx);
            if !is_claude {
                self.auto_allow(&env_path, &id, level.auto_allow, cx);
            }
            if captain {
                self.lead_swarm(&env_path, &id, true, cx);
            }
            if lean && let Some(s) = self.session_mut(&env_path, &id) {
                s.lean = true;
                if let Some(live) = &s.live {
                    live.thread.update(cx, |t, _| t.set_lean(true));
                }
            }
            self.save(cx);
            cx.notify();
            let model = format!("{}/{claude}", agent.id());
            return Reply::ok(format!(
                "{id}  {}  {}",
                model.trim_end_matches('/'),
                env_path.display()
            ));
        }
        let native = model
            .strip_prefix(workers_ai::CLI_PREFIX)
            .and_then(workers_ai::model);
        if native.is_none() && !model.is_empty() && !crate::agent::opencode_all_models() {
            let offered = crate::agent::opencode_models();
            if !offered.contains(model) {
                let all = [offered, workers_ai::cli_models()].concat();
                return Reply::err(format!(
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    "arakun does not offer {model}; pick one of:\n  {}",
                    all.join("\n  ")
                ));
            }
        }
        let dir = if dir.is_empty() {
            req.cwd.clone()
        } else {
            PathBuf::from(dir)
        };
        let agent = if native.is_some() {
            AgentKind::WorkersAi
        } else {
            AgentKind::OpenCode
        };
        // How careful these two are is whether Arakun allows their tool calls
        // unasked; their own modes are not picked from here.
        let auto_allow = ask.is_empty();
        #[cfg(feature = "bots")]
        let auto_allow = auto_allow && bot.as_ref().is_none_or(super::bots::edits_alone);
        let level = swarm::Level {
            kind: agent,
            mode: String::new(),
            auto_allow,
        };
        let auto_allow = match self.worker_level(req, level, cx) {
            Ok(level) => level.auto_allow,
            Err(e) => return Reply::err(e),
        };
        if asked && let Some(held) = self.hold_start(req, cx) {
            return held;
        }
        let env_path = match self.target_env(req, &dir, worktree, stage.made(), window, cx) {
            Ok(Some(path)) => path,
            Ok(None) => {
                *deferred = true;
                return Reply::ok("");
            }
            Err(e) => return Reply::err(e),
        };
        let title: SharedString = match title.as_str() {
            "" => head(
                prompt
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or(""),
                TITLE_CHARS,
            ),
            t => t.to_string(),
        }
        .into();
        // Not remembered for the environment: the user's next session starts on their own pick.
        let (mut extra, picked) = if let Some(m) = native {
            (vec![(Setting::Model, m.id.to_string())], model.clone())
        } else if model.is_empty() {
            let draft = self.find_env(&env_path).and_then(|e| {
                next_picks(e, AgentKind::OpenCode)
                    .into_iter()
                    .find(|(s, _)| *s == Setting::Model)
                    .map(|(_, v)| v)
            });
            let default = crate::agent::acp_option(
                &crate::agent::catalog::opencode_options(),
                Setting::Model,
            )
            .map(|o| o.current.clone())
            .filter(|m| !m.is_empty());
            let pinned = crate::agent::opencode_models()
                .into_iter()
                .next()
                .filter(|_| !crate::agent::opencode_all_models());
            (
                Vec::new(),
                draft
                    .or(default)
                    .or(pinned)
                    .unwrap_or_else(|| "default".into()),
            )
        } else {
            (vec![(Setting::Model, model.clone())], model.clone())
        };
        if let Err(e) = check_effort(native, &picked, effort) {
            return Reply::err(e);
        }
        if !effort.is_empty() {
            extra.push((Setting::Effort, effort.to_string()));
        }
        #[cfg(feature = "bots")]
        if bot.is_some()
            && let Err(e) = self.no_one_works_in(&env_path)
        {
            return Reply::err(e);
        }
        let started =
            self.start_session_with(&env_path, agent, title, say, false, extra, window, cx);
        let Some(id) = started else {
            return Reply::err(format!(
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "could not start a session in {}",
                env_path.display()
            ));
        };
        self.mark_opener(&env_path, &id, more(4), more(5) == "report", cx);
        #[cfg(feature = "bots")]
        self.mark_worker(&env_path, &id, bot.as_ref(), cx);
        if captain {
            self.lead_swarm(&env_path, &id, true, cx);
        }
        if let Some(s) = self.session_mut(&env_path, &id) {
            s.cli_model = Some(picked.clone());
        }
        self.auto_allow(&env_path, &id, auto_allow, cx);
        self.save(cx);
        cx.notify();
        Reply::ok(format!("{id}  {picked}  {}", env_path.display()))
    }

    /// Whether what session `id` asks to do is allowed without asking.
    fn auto_allow(&mut self, env_path: &Path, id: &str, on: bool, cx: &mut Context<Self>) {
        if let Some(s) = self.session_mut(env_path, id) {
            s.auto_allow = on;
            if let Some(live) = &s.live {
                live.thread.update(cx, |t, _| t.set_auto_allow(on));
            }
        }
    }

    /// Queues a start until the turn of the session `after` names ends, or
    /// goes on with it now, with `after`'s last message, when that already
    /// ended.
    fn queue_chain(
        &mut self,
        req: &Request,
        after: &str,
        model: &str,
        stage: Stage,
        deferred: &mut bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let (dep_env, dep_id) = match self.find_session(after) {
            Ok(found) => found,
            Err(e) => return Reply::err(e),
        };
        let mut stripped = req.clone();
        // Clear `after` so launching the chain executes directly; the opener
        // after it stays.
        if let Some(after) = stripped.args.get_mut(9) {
            after.clear();
        }
        let (dep_status, _, dep_err) = self.agent_state(&dep_env, &dep_id, cx);
        if dep_status == Status::Error || dep_err.is_some() {
            // l10n: CLI output stays English.
            return Reply::err(format!("cannot chain after {dep_id}: it ended in error"));
        }
        let handoff = self
            .with_entries(&dep_id, cx, |entries| {
                entries.iter().rev().find_map(|e| match &**e {
                    Entry::Agent { text } if !text.trim().is_empty() => {
                        Some(text.trim().to_string())
                    }
                    _ => None,
                })
            })
            .flatten()
            .unwrap_or_default();
        // Waiting for permission or an answer is not finished either.
        let held = if matches!(dep_status, Status::Working | Status::NeedsInput) {
            let wait = Wait::After(dep_id.clone());
            Some((wait.to_string(), wait))
        } else {
            apply_handoff(&mut stripped, &dep_id, &handoff);
            claude_quota_hold(model, NEARLY_USED_PCT)
                .map(|pct| (swarm::Why::Quota(pct).to_string(), Wait::Quota))
        };
        let Some((why, wait)) = held else {
            return self.agent_new(&stripped, stage, deferred, window, cx);
        };
        let root = self.swarm_root(opener_of(req), cx);
        if let Some(root) = &root
            && let Some(full) = self.swarm_full(root, cx)
        {
            return Reply::err(full.to_string());
        }
        let ticket = self.start_queue.push(wait, root, stripped);
        self.swarm_grew(opener_of(req), cx);
        Reply::ok(format!("{}  {ticket}  {why}", control::QUEUED))
    }

    /// Goes on with the starts queued with `--after <id>` once `id`'s turn ended.
    pub(super) fn run_chains_after(
        &mut self,
        id: &str,
        status: Status,
        last_reply: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ready = match take_finished_chains(&mut self.start_queue.chains, id, status) {
            Finished::Waiting => return,
            Finished::Failed(cancelled) => {
                let count = cancelled.len();
                self.notify(
                    AlertKind::Failure,
                    // l10n: internal chain notice.
                    "Chained session cancelled",
                    // l10n: internal chain notice.
                    &format!("{id} ended in error; {count} queued follow-up(s) cancelled"),
                    None,
                    cx,
                );
                for chain in cancelled {
                    // l10n: a reply to `arakun agent`, printed in the terminal.
                    let why = Left::Failed(format!("{id} ended in error"));
                    self.start_queue.left.insert(chain.ticket, why);
                }
                return;
            }
            Finished::Done(ready) => ready,
        };
        for mut chain in ready {
            apply_handoff(&mut chain.req, id, last_reply);
            self.release_chain(chain, window, cx);
        }
    }

    /// Goes on with the Claude starts held while Claude's 5-hour window was
    /// at 90% or more, once it is under 85%.
    pub(super) fn resume_quota_chains(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.start_queue.chains.iter().any(|c| c.why == Wait::Quota) {
            return;
        }
        if claude_quota_hold("claude/", CHAIN_RESUME_PCT).is_some() {
            return;
        }
        for chain in take_quota_held(&mut self.start_queue.chains) {
            self.release_chain(chain, window, cx);
        }
    }

    /// Starts the queued starts whose swarm has a place free again, in the
    /// order they came. Called after anything that can free one (a session's
    /// state changed, it was removed, more may work at once) and every 20
    /// seconds, for a worker that went without any of those.
    pub(super) fn swarm_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.start_queue.chains.iter().any(|c| c.why == Wait::Place) {
            return;
        }
        let limits = swarm::limits();
        // Each round starts one or holds it for the 5-hour limit: either
        // way it is in line no more.
        loop {
            let next = self
                .start_queue
                .next_placed(&self.swarm_members(cx), limits);
            let Some(at) = next else { break };
            let chain = self.start_queue.chains.remove(at);
            self.launch_chain(chain, window, cx);
        }
    }

    /// A start whose `--after` or 5-hour wait is over: started, or put in
    /// line for a place in its swarm.
    fn release_chain(
        &mut self,
        mut chain: PendingChain,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waits = chain.root.as_deref().is_some_and(|root| {
            let members = self.swarm_members(cx);
            let coming = self.start_queue.coming(root);
            members.iter().position(|m| m.id == root).is_some_and(|at| {
                coming.in_line > 0
                    || swarm::places_taken(&members, at, coming.making) >= swarm::limits().at_once
            })
        });
        if waits {
            chain.why = Wait::Place;
            self.start_queue.chains.push(chain);
            return;
        }
        self.launch_chain(chain, window, cx);
    }

    /// Starts a queued start that has its place, unless Claude's 5-hour
    /// limit holds it. Its ticket names the session from then on.
    fn launch_chain(
        &mut self,
        mut chain: PendingChain,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = chain.req.args.get(1).map_or("", String::as_str);
        if let Some(pct) = claude_quota_hold(model, NEARLY_USED_PCT) {
            let ticket = chain.ticket.clone();
            chain.why = Wait::Quota;
            self.start_queue.chains.push(chain);
            self.notify(
                AlertKind::Warning,
                // l10n: internal chain notice.
                "Chained session paused",
                // l10n: internal chain notice.
                &format!("Claude 5-hour limit is at {pct}%; holding the queued start {ticket}"),
                None,
                cx,
            );
            return;
        }
        let ticket = chain.ticket;
        let starting = Left::Starting(title_of(&chain.req));
        self.start_queue.left.insert(ticket.clone(), starting);
        self.start_cli_session(
            chain.req,
            Stage::Placed,
            window,
            cx,
            Box::new(move |this, reply, _, cx| {
                // What a start prints begins with its session's id.
                let id = reply.message.split_whitespace().next().filter(|_| reply.ok);
                let left = match id {
                    Some(id) => Left::Session(id.to_string().into()),
                    None => {
                        this.notify(
                            AlertKind::Failure,
                            // l10n: internal chain notice.
                            "Could not start chained session",
                            &reply.message,
                            None,
                            cx,
                        );
                        Left::Failed(reply.message.clone())
                    }
                };
                this.start_queue.left.insert(ticket, left);
            }),
        );
    }

    /// Every session as a swarm counts it. One whose prompt waits for its
    /// agent to connect, or that left work running in the background, works.
    pub(super) fn swarm_members(&self, cx: &App) -> Vec<swarm::Member<'_>> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .map(|s| swarm::Member {
                id: &s.id,
                opened_by: s.opened_by.as_deref(),
                status: s.live.as_ref().map_or(s.status, |l| {
                    let t = l.thread.read(cx);
                    cli_status(t).listed(t.in_background())
                }),
                settled: s.settled,
            })
            .collect()
    }

    /// The swarm a start that session `opener` asked for counts in, by its
    /// first session: the first of `opener`'s line of openers, or `opener`.
    /// `None` when no session of this window has that id.
    fn swarm_root(&self, opener: &str, cx: &App) -> Option<SharedString> {
        let members = self.swarm_members(cx);
        let at = members.iter().position(|m| m.id == opener)?;
        Some(members[swarm::root_of(&members, at)].id.to_string().into())
    }

    /// Why the swarm `root` leads takes no more workers, when it has its most.
    fn swarm_full(&self, root: &str, cx: &App) -> Option<swarm::Why> {
        let members = self.swarm_members(cx);
        let at = members.iter().position(|m| m.id == root)?;
        let most = swarm::limits().in_all;
        (swarm::workers_in_all(&members, at, self.start_queue.coming(root)) >= most)
            .then_some(swarm::Why::InAll(most))
    }

    /// Holds a start a session asked for to the limits of its swarm. `None`:
    /// it may start now. Else the reply: it is queued, under the ticket that
    /// names it until its session exists, or the swarm has its most workers.
    fn hold_start(&mut self, req: &Request, cx: &mut Context<Self>) -> Option<Reply> {
        let root = self.swarm_root(opener_of(req), cx)?;
        let model = req.args.get(1).map_or("", String::as_str);
        let quota = claude_quota_hold(model, NEARLY_USED_PCT);
        let admit = {
            let members = self.swarm_members(cx);
            let at = members.iter().position(|m| m.id == root.as_ref())?;
            let coming = self.start_queue.coming(&root);
            swarm::admit(&members, at, swarm::limits(), coming, quota)
        };
        match admit {
            swarm::Admit::Start => None,
            swarm::Admit::Queue(why) => {
                let wait = match why {
                    swarm::Why::Quota(_) => Wait::Quota,
                    _ => Wait::Place,
                };
                let ticket = self.start_queue.push(wait, Some(root), req.clone());
                self.swarm_grew(opener_of(req), cx);
                Some(Reply::ok(format!("{}  {ticket}  {why}", control::QUEUED)))
            }
            swarm::Admit::Refuse(why) => Some(Reply::err(why.to_string())),
        }
    }

    /// The level a start asks for, made no less careful than the captain of
    /// the swarm it joins ([`swarm::worker_level`]): the nearest session that
    /// leads a swarm in its line of openers, its opener first. As asked when
    /// none does.
    fn worker_level(
        &self,
        req: &Request,
        asked: swarm::Level,
        cx: &App,
    ) -> Result<swarm::Level, String> {
        let sessions: Vec<&model::Session> = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .collect();
        let opener = opener_of(req);
        let Some(at) = sessions.iter().position(|s| s.id.as_ref() == opener) else {
            return Ok(asked);
        };
        let links: Vec<swarm::Link> = sessions
            .iter()
            .map(|s| swarm::Link {
                id: &s.id,
                opened_by: s.opened_by.as_deref(),
            })
            .collect();
        let mut line = vec![at];
        line.extend(swarm::line_of(&links, at));
        let Some(captain) = line.into_iter().map(|i| sessions[i]).find(|s| s.captain) else {
            return Ok(asked);
        };
        let mode = captain
            .live
            .as_ref()
            .and_then(|l| l.thread.read(cx).setting(Setting::Mode))
            .map(|(mode, _)| mode)
            .unwrap_or_default();
        let captain = swarm::Level {
            kind: captain.agent,
            mode,
            auto_allow: captain.auto_allow,
        };
        swarm::worker_level(&captain, asked)
    }

    /// The environment to start the session `req` asks for in: the `made`
    /// worktree, else the existing environment holding `dir`. `None`:
    /// `worktree` asks for a new one, which [`Self::agent_new_worktree`]
    /// makes first.
    ///
    /// A sandboxed agent's start is refused where its session would run
    /// outside the sandbox. Read here, at the start itself: a queued start
    /// comes back long after it was asked for, and a new environment has no
    /// folder to read before.
    fn target_env(
        &mut self,
        req: &Request,
        dir: &Path,
        worktree: bool,
        made: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<PathBuf>, String> {
        let env = match made {
            Some(path) => path,
            None if worktree => return Ok(None),
            None => self.env_holding(dir, window, cx)?,
        };
        if req.sandboxed {
            super::agent_sandbox::stays_inside(&env)?;
        }
        Ok(Some(env))
    }

    /// `arakun agent new --worktree`: answers through `done` once the session
    /// started in its new worktree, or that failed.
    pub(super) fn agent_new_worktree(
        &mut self,
        req: Request,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_cli_session(
            req,
            Stage::Asked,
            window,
            cx,
            Box::new(|_, reply, _, _| {
                let _ = done.send(reply);
            }),
        );
    }

    /// Starts the session `req` (an `agent new`) describes and hands the
    /// outcome to `finish`. The request is checked first; a worktree is made on
    /// the background executor so the window stays responsive, and `finish`
    /// then runs later. Its place in its swarm is held meanwhile, so the
    /// starts that come while the worktree is made can't take it too.
    fn start_cli_session(
        &mut self,
        req: Request,
        stage: Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
        finish: Finish,
    ) {
        let mut deferred = false;
        let reply = self.agent_new(&req, stage, &mut deferred, window, cx);
        if !deferred {
            finish(self, reply, window, cx);
            return;
        }
        let dir = match req.args.get(2).map(String::as_str) {
            Some("") | None => req.cwd.clone(),
            Some(d) => PathBuf::from(d),
        };
        let plan = match self.worktree_plan(&dir, window, cx) {
            Ok(plan) => plan,
            Err(e) => {
                finish(self, Reply::err(e), window, cx);
                return;
            }
        };
        let WorktreePlan {
            repo,
            project_name,
            start,
            name,
        } = plan;
        self.pending_envs.push(PendingEnv {
            repo: repo.clone(),
            name: name.clone(),
        });
        let root = self.swarm_root(opener_of(&req), cx);
        let making = root.map(|root| self.start_queue.make(root, &req));
        self.swarm_grew(opener_of(&req), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (key, shown) = (repo.clone(), name.clone());
            let made = cx
                .background_spawn(crate::guard::task(async move {
                    make_worktree(&repo, &project_name, start.as_deref(), name)
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending_envs
                    .retain(|p| !(p.repo == key && p.name == shown));
                let stopped = (making.as_ref()).is_some_and(|key| this.start_queue.made(key));
                let reply = match made {
                    Ok((path, branch)) => {
                        // The setup script runs in a plain terminal, on a
                        // checkout a sandboxed agent may have written: its
                        // worker's environment starts without it.
                        let setup = !req.sandboxed;
                        this.worktree_created(&key, path.clone(), branch, setup, window, cx);
                        let mut deferred = false;
                        match stopped {
                            // The environment stays: git made it meanwhile.
                            // l10n: CLI output stays English.
                            true => Reply::err("stopped before it started"),
                            false => {
                                let made = Stage::Made(path);
                                this.agent_new(&req, made, &mut deferred, window, cx)
                            }
                        }
                    }
                    Err(e) => {
                        cx.notify();
                        // l10n: CLI output stays English.
                        Reply::err(format!("could not create the environment: {e}"))
                    }
                };
                finish(this, reply, window, cx);
                // A start that failed here gave its place back.
                this.swarm_changed(window, cx);
            });
        })
        .detach();
    }

    /// What making a worktree for `dir` needs from the window: its project is
    /// registered (without changing what is on screen) and a free name picked.
    fn worktree_plan(
        &mut self,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<WorktreePlan, String> {
        if !dir.is_dir() {
            // l10n: CLI output stays English.
            return Err(format!("not a directory: {}", dir.display()));
        }
        let repo = crate::git::main_root(dir)
            // l10n: CLI output stays English.
            .map_err(|_| format!("{} is not a git repository", dir.display()))?;
        if !crate::git::has_commits(&repo).unwrap_or(false) {
            return Err(format!(
                // l10n: CLI output stays English.
                "{} has no commits yet, so a new environment can't be created",
                repo.display()
            ));
        }
        let _ = self.env_holding(&repo, window, cx)?;
        let project = self
            .projects
            .iter()
            .find(|p| p.path == repo)
            // l10n: CLI output stays English.
            .ok_or_else(|| format!("project not found for {}", repo.display()))?;
        let project_name = project.name.to_string();
        let start = project.base.clone();
        let pending: Vec<&str> = self
            .pending_envs
            .iter()
            .filter(|p| p.repo == repo)
            .map(|p| p.name.as_str())
            .collect();
        let name = crate::env_name::random(|n| {
            pending.contains(&n) || crate::dialogs::folder_taken(&project_name, n)
        });
        Ok(WorktreePlan {
            repo,
            project_name,
            start,
            name,
        })
    }

    /// Adds the worktree made for a session to its project and, with `setup`,
    /// runs the project's setup script in a terminal there, the way a new
    /// environment from the sidebar does, but leaves the visible environment
    /// alone.
    fn worktree_created(
        &mut self,
        repo: &Path,
        path: PathBuf,
        branch: String,
        setup: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pi) = self.projects.iter().position(|p| p.path == repo) else {
            return;
        };
        crate::telemetry::capture(
            crate::telemetry::events::ENVIRONMENT_CREATED,
            &[("auto_name", "true")],
        );
        crate::telemetry::count(crate::telemetry::Counter::WorktreeCreated);
        let project = &mut self.projects[pi];
        if project.env_index(&path).is_none() {
            let mut env = crate::model::Environment::new(path.clone(), Some(branch.clone()), false);
            env.placeholder = Some(branch);
            env.follow_branch();
            project.environments.push(env);
        }
        let script = project.setup.clone().filter(|_| setup);
        self.refresh_project(pi, cx);
        self.save(cx);
        cx.notify();
        if let Some(script) = script {
            self.run_in_terminal(&path, &script, false, window, cx);
        }
    }

    /// Pending permission title and id for a live window session, if any.
    fn pending_permission_info(
        &self,
        env_path: &Path,
        id: &str,
        cx: &App,
    ) -> Option<(String, String)> {
        let s = self
            .find_env(env_path)
            .and_then(|e| Some(&e.sessions[e.session_index(id)?]))?;
        let t = s.live.as_ref()?.thread.read(cx);
        let p = t.pending_permission()?;
        Some((p.title.clone(), p.tool_call_id.clone()))
    }

    /// One-line live telemetry while a window session is working.
    fn working_detail(&self, env_path: &Path, id: &str, cx: &App) -> Option<String> {
        let s = self
            .find_env(env_path)
            .and_then(|e| Some(&e.sessions[e.session_index(id)?]))?;
        let t = s.live.as_ref()?.thread.read(cx);
        let mut parts = Vec::new();
        let turns = t
            .entries()
            .iter()
            .filter(|e| matches!(&***e, Entry::User { .. }))
            .count();
        if turns > 0 {
            // l10n: CLI output stays English.
            parts.push(if turns == 1 {
                "1 turn".into()
            } else {
                format!("{turns} turns")
            });
        }
        if let Some(pct) = t.usage().context_percent() {
            // l10n: CLI output stays English.
            parts.push(format!("{pct}% context"));
        }
        if let Some(elapsed) = t.turn_elapsed() {
            parts.push(format!("{}s", elapsed.as_secs()));
        }
        if let Some(detail) = t.status_detail().filter(|d| !d.trim().is_empty()) {
            parts.push(detail.trim().to_string());
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// Pending permission requests across all live window sessions.
    fn window_pending(&self, json: bool, cx: &App) -> String {
        let mut items = Vec::new();
        for e in self.projects.iter().flat_map(|p| &p.environments) {
            for s in &e.sessions {
                let Some(live) = &s.live else { continue };
                let t = live.thread.read(cx);
                let Some(p) = t.pending_permission() else {
                    continue;
                };
                items.push((
                    s.id.to_string(),
                    p.tool_call_id.clone(),
                    s.title.to_string(),
                    p.title.clone(),
                    e.path.display().to_string(),
                ));
            }
        }
        if json {
            let v: Vec<serde_json::Value> = items
                .into_iter()
                .map(|(session, req_id, title, summary, cwd)| {
                    crate::control::pending_item(&session, &req_id, &title, &summary, &cwd)
                })
                .collect();
            return serde_json::to_string(&v).unwrap_or_else(|_| "[]".into());
        }
        items
            .into_iter()
            .map(|(session, req_id, title, summary, cwd)| {
                format!("{session}  {req_id}  [window]  {title}  {cwd}\n  {summary}")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn resolve_window_permission(
        &mut self,
        env_path: &Path,
        id: &str,
        req_id: &str,
        approve: bool,
        note: &str,
        cx: &mut Context<Self>,
    ) -> Reply {
        let thread = self
            .session_mut(env_path, id)
            .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()));
        let Some(thread) = thread else {
            // l10n: CLI output stays English.
            return Reply::err(format!("{id} is not running"));
        };
        let perm = thread
            .read(cx)
            .pending_permission()
            .map(|p| (p.tool_call_id.clone(), p.title.clone()));
        let Some((tool_call_id, title)) = perm else {
            // l10n: CLI output stays English.
            return Reply::err(format!("{id} has nothing pending"));
        };
        if !req_id.is_empty() && req_id != tool_call_id {
            // l10n: CLI output stays English.
            return Reply::err(format!("{id} is waiting on {tool_call_id}, not {req_id}"));
        }
        let keychain = |p: &crate::agent::PermissionRequest| p.keychain.is_some();
        if approve && thread.read(cx).pending_permission().is_some_and(keychain) {
            // l10n: CLI output stays English.
            return Reply::err("only the user can allow the keychain, in the session");
        }
        let automation = |p: &crate::agent::PermissionRequest| p.automation.is_some();
        if approve && thread.read(cx).pending_permission().is_some_and(automation) {
            // l10n: CLI output stays English.
            return Reply::err("only the user can allow an automation, in the session");
        }
        thread.update(cx, |t, cx| {
            if approve {
                t.allow_permission(cx);
            } else if !note.trim().is_empty() {
                t.decline_permission(note.trim(), cx);
            } else {
                t.reject_permission(cx);
            }
        });
        cx.notify();
        let verb = if approve { "approved" } else { "denied" };
        Reply::ok(format!("{verb} {tool_call_id}: {title}"))
    }

    /// The environment holding `dir`. A folder of no project becomes one,
    /// quietly: what is on screen stays as it is.
    fn env_holding(
        &mut self,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, String> {
        if let Some(env) = self.env_for(dir) {
            return Ok(env);
        }
        if !dir.is_dir() {
            // l10n: a reply to `arakun agent`, printed in the terminal.
            return Err(format!("not a directory: {}", dir.display()));
        }
        let root = crate::git::main_root(dir).unwrap_or_else(|_| dir.to_path_buf());
        let known = self.projects.iter().position(|p| p.path == root);
        let pi = match known {
            Some(pi) => pi,
            None => {
                self.projects.push(state::new_project(&root));
                self.projects.len() - 1
            }
        };
        // Its worktrees now, so a folder in one of them finds its environment.
        if let Ok(trees) = crate::git::worktrees(&root) {
            self.projects[pi].sync_worktrees(trees);
        }
        // The first project: the row gets the tab it must never be without.
        self.settle_strip(cx);
        self.refresh_project(pi, cx);
        self.sync_ci_roots(cx);
        self.push_linear_host(cx);
        // A mapping broken when the project went can be sent again.
        if known.is_none() {
            self.sync_linear(window, cx);
        }
        self.sync_poll(window, cx);
        self.save(cx);
        cx.notify();
        self.env_for(dir).ok_or_else(|| {
            format!(
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "{} is in no environment of {}",
                dir.display(),
                root.display()
            )
        })
    }

    /// Remembers `opener`, the session whose agent ran `arakun agent new`,
    /// as session `id`'s opener. Only a session of this window by its whole
    /// id: a value made up in the variable names nobody.
    /// With `reports`, the opener hears when its turns end, and the new
    /// session is told so with its first prompt. A captain's worker reports
    /// without `--report`: a captain is told not to poll.
    fn mark_opener(
        &mut self,
        env_path: &Path,
        id: &str,
        opener: &str,
        reports: bool,
        cx: &mut Context<Self>,
    ) {
        let leads = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .find(|s| s.id.as_ref() == opener)
            .map(|s| (s.captain, s.title.clone()));
        let Some((captain, title)) = leads.filter(|_| opener != id) else {
            return;
        };
        let reports = reports || captain;
        if let Some(s) = self.session_mut(env_path, id) {
            s.opened_by = Some(opener.to_string().into());
            s.reports = reports;
            if reports && let Some(live) = &s.live {
                let note = swarm::worker_note(&title, opener);
                live.thread.update(cx, |t, _| t.add_note(note));
            }
        }
        self.swarm_grew(opener, cx);
    }

    /// Sends the end of session `id`'s turn to its opener, when it was started
    /// with `--report`: as a prompt, which waits while the opener works.
    pub(super) fn report_to_opener(
        &mut self,
        env_path: &Path,
        id: &str,
        end: Result<&str, &str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session_mut(env_path, id).filter(|s| s.reports) else {
            return;
        };
        let (Some(opener), title) = (s.opened_by.clone(), s.title.clone()) else {
            return;
        };
        // The opener may have been deleted since.
        let Ok((path, opener)) = self.find_session(&opener) else {
            return;
        };
        let text = report_text(id, &title, end);
        // An opener the person stopped holds the report (`Thread::hold`), and
        // only its thread has the queue for it: its agent comes back first,
        // as it would to read the report.
        if self.session_mut(&path, &opener).is_some_and(|s| s.held) {
            self.ensure_live(&path, &opener, window, cx);
        }
        // Reports that come while the opener works reach it together: each
        // turn it takes reads its whole conversation again.
        let live = self
            .session_mut(&path, &opener)
            .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()));
        let is_report = |q: &str| q.starts_with(REPORT_START);
        if live.is_some_and(|t| t.update(cx, |t, cx| t.queue_if_busy(&text, is_report, cx))) {
            return;
        }
        self.send_to_session(&path, &opener, text, window, cx);
    }

    /// The session `id` names, by its id or the start of one, in any environment.
    pub(super) fn find_session(&self, id: &str) -> Result<(PathBuf, SharedString), String> {
        if id.is_empty() {
            // l10n: a reply to `arakun agent`, printed in the terminal.
            return Err("say which session (`arakun agent ls` lists them)".into());
        }
        let all: Vec<(&Path, &SharedString)> = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| e.sessions.iter().map(move |s| (e.path.as_path(), &s.id)))
            .collect();
        let hits: Vec<_> = match all.iter().find(|(_, s)| s.as_ref() == id) {
            Some(exact) => vec![exact],
            None => all.iter().filter(|(_, s)| s.starts_with(id)).collect(),
        };
        match hits[..] {
            [(path, sid)] => Ok((path.to_path_buf(), (*sid).clone())),
            // l10n: a reply to `arakun agent`, printed in the terminal.
            [] => Err(format!("no session {id} (`arakun agent ls` lists them)")),
            // l10n: a reply to `arakun agent`, printed in the terminal.
            _ => Err(format!("more than one session starts with {id}")),
        }
    }

    /// A session's status, model and error, from its agent when it is running.
    fn agent_state(&self, env_path: &Path, id: &str, cx: &App) -> (Status, String, Option<String>) {
        let Some(s) = self
            .find_env(env_path)
            .and_then(|e| Some(&e.sessions[e.session_index(id)?]))
        else {
            return (Status::Idle, "-".into(), None);
        };
        let saved = s
            .cli_model
            .clone()
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "-".into());
        let Some(live) = &s.live else {
            return (s.status, saved, None);
        };
        let t = live.thread.read(cx);
        let model = t
            .setting(Setting::Model)
            .map(|(m, _)| m)
            .filter(|m| !m.is_empty())
            .map(|m| {
                if t.kind() == AgentKind::WorkersAi {
                    format!("{}{m}", workers_ai::CLI_PREFIX)
                } else {
                    m
                }
            })
            .unwrap_or(saved);
        let error = match t.status() {
            ThreadStatus::Error(e) => Some(e.lines().next().unwrap_or("").trim().to_string()),
            _ => None,
        };
        (cli_status(t), model, error)
    }

    /// `f` over a session's entries: its agent's when it is running, else its transcript's.
    fn with_entries<R>(
        &self,
        id: &str,
        cx: &App,
        f: impl FnOnce(&[std::sync::Arc<Entry>]) -> R,
    ) -> Option<R> {
        let live = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .find(|s| s.id.as_ref() == id)
            .and_then(|s| s.live.as_ref());
        if let Some(live) = live {
            return Some(f(live.thread.read(cx).entries()));
        }
        let path = state::transcript_path(id);
        let transcript = path
            .exists()
            .then(|| Thread::read_transcript(&path).ok())
            .flatten()?;
        Some(f(&transcript.entries))
    }

    fn agent_listing(&self, all: bool, working: bool, limit: Option<usize>, cx: &App) -> String {
        let mut rows: Vec<(u64, String)> = Vec::new();
        for e in self.projects.iter().flat_map(|p| &p.environments) {
            let listed = |s: &&model::Session| {
                (all || matches!(s.agent, AgentKind::OpenCode | AgentKind::WorkersAi))
                    && !crate::headless::shown(&s.id)
            };
            for s in e.sessions.iter().filter(listed) {
                let (status, model, _) = self.agent_state(&e.path, &s.id, cx);
                if working && status != Status::Working {
                    continue;
                }
                let cli = if s.cli_model.is_some() { "  [cli]" } else { "" };
                let kind = if all {
                    format!("{:?}  ", s.agent)
                } else {
                    String::new()
                };
                rows.push((
                    s.updated,
                    format!(
                        "{}  {}  {kind}{model}  {}  {}{cli}",
                        s.id,
                        wire::status(status),
                        s.title,
                        e.path.display()
                    ),
                ));
            }
        }
        rows.sort_by_key(|(updated, _)| std::cmp::Reverse(*updated));
        // Queued follow-ups are the newest entries: first, and inside `-n`.
        let mut out: Vec<String> = Vec::new();
        if all || working {
            for c in &self.start_queue.chains {
                // `claude/` is Claude Code on its default model.
                let model = c.req.args.get(1).map_or("-", |m| m.trim_end_matches('/'));
                let dir = match c.req.args.get(2).map(String::as_str) {
                    Some("") | None => c.req.cwd.display().to_string(),
                    Some(dir) => dir.to_string(),
                };
                let title = c.req.args.get(3).map_or("", String::as_str);
                out.push(format!(
                    "{}  {}  {}  {model}  {title}  {dir}",
                    c.ticket,
                    control::QUEUED,
                    c.why
                ));
            }
        }
        out.extend(rows.into_iter().map(|(_, row)| row));
        if let Some(n) = limit {
            out.truncate(n);
        }
        if out.is_empty() {
            return if working {
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "no working sessions".into()
            } else {
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "no OpenCode or Workers AI sessions; `arakun agent new <prompt>` starts one".into()
            };
        }
        out.join("\n")
    }
}

/// What happens with the outcome of [`Shell::start_cli_session`].
type Finish = Box<dyn FnOnce(&mut Shell, Reply, &mut Window, &mut Context<Shell>)>;

/// What [`Shell::agent_new_worktree`] hands to the background executor.
struct WorktreePlan {
    repo: PathBuf,
    project_name: String,
    start: Option<String>,
    name: String,
}

/// Adds the worktree and returns its path and branch. A branch can already
/// have the random name, and git would check it out instead, so another is
/// picked then, and once more if git refuses the first.
fn make_worktree(
    repo: &Path,
    project_name: &str,
    start: Option<&str>,
    mut name: String,
) -> anyhow::Result<(PathBuf, String)> {
    let local = crate::git::branches(repo)
        .map(|b| b.local)
        .unwrap_or_default();
    let taken = |n: &str, also: &str| {
        n == also || local.iter().any(|b| b == n) || crate::dialogs::folder_taken(project_name, n)
    };
    if local.contains(&name) {
        name = crate::env_name::random(|n| taken(n, ""));
    }
    let base = crate::git::new_env_base(repo, start);
    let mut result = Err(anyhow::anyhow!("not tried"));
    for _ in 0..2 {
        let path = crate::model::worktree_path(project_name, &name);
        result = crate::git::add_worktree(repo, &path, &name, base.as_deref(), true)
            .map(|()| (path, name.clone()));
        if result.is_ok() {
            break;
        }
        name = crate::env_name::random(|n| taken(n, &name));
    }
    result
}

/// Returns the current Claude 5-hour usage percent when `model` targets Claude
/// and usage is at or above `threshold`, signalling that a queued chain should wait.
fn claude_quota_hold(model: &str, threshold: u64) -> Option<u64> {
    let now = crate::account::unix_now();
    let pct = plan::latest().and_then(|p| p.five_hour_at(now));
    quota_hold(model, pct, threshold)
}

/// [`claude_quota_hold`] for a known 5-hour percent; `None` for models that
/// are not Claude and when the usage is not known.
fn quota_hold(model: &str, pct: Option<u64>, threshold: u64) -> Option<u64> {
    if !model.starts_with("claude/") {
        return None;
    }
    pct.filter(|p| *p >= threshold)
}

/// What a finished turn of session `id` means for the chains queued after it.
#[derive(Debug)]
enum Finished {
    /// `id` is not finished (it asks for input, or subagents still run).
    Waiting,
    /// `id` ended in error: these chains are cancelled.
    Failed(Vec<PendingChain>),
    /// `id` finished: these chains are ready to start.
    Done(Vec<PendingChain>),
}

/// Takes the chains waiting on `id` out of `chains`, unless `id` is not done.
fn take_finished_chains(chains: &mut Vec<PendingChain>, id: &str, status: Status) -> Finished {
    if !matches!(status, Status::Idle | Status::Error) {
        return Finished::Waiting;
    }
    let (ready, keep): (Vec<_>, Vec<_>) = std::mem::take(chains)
        .into_iter()
        .partition(|c| matches!(&c.why, Wait::After(after) if after.as_ref() == id));
    *chains = keep;
    if status == Status::Error && !ready.is_empty() {
        return Finished::Failed(ready);
    }
    Finished::Done(ready)
}

/// Takes the chains held for the 5-hour limit out of `chains`.
fn take_quota_held(chains: &mut Vec<PendingChain>) -> Vec<PendingChain> {
    let (held, keep): (Vec<_>, Vec<_>) = std::mem::take(chains)
        .into_iter()
        .partition(|c| c.why == Wait::Quota);
    *chains = keep;
    held
}

/// Prepends a bounded handoff from `dep_id` onto the prompt in `req.args[5]`.
fn apply_handoff(req: &mut Request, dep_id: &str, handoff: &str) {
    let trimmed = handoff.trim();
    if trimmed.is_empty() {
        return;
    }
    let Some(prompt) = req.args.get_mut(5) else {
        return;
    };
    let cut = trimmed.floor_char_boundary(HANDOFF_MAX_BYTES.min(trimmed.len()));
    let suffix = if cut < trimmed.len() { "…" } else { "" };
    *prompt = format!(
        // l10n: prompt text sent to an agent stays English.
        "Previous session ({dep_id}) finished with:\n{}{suffix}\n\n{prompt}",
        &trimmed[..cut]
    );
}

/// What a session is doing, for an agent waiting on it: a prompt still waiting
/// for the agent to connect already counts as work.
pub(super) fn cli_status(t: &Thread) -> Status {
    match status_of(t) {
        Status::Idle if !t.queued().is_empty() && !t.queue_paused() => Status::Working,
        s => s,
    }
}

/// An `--effort` the model can't take, with the ones it can. OpenCode's levels
/// are known only for the model its sessions start on.
fn check_effort(
    native: Option<&workers_ai::Model>,
    model: &str,
    effort: &str,
) -> Result<(), String> {
    if effort.is_empty() {
        return Ok(());
    }
    let offered: Vec<String> = match native {
        Some(m) => m.efforts.iter().map(|e| e.to_string()).collect(),
        None => {
            let options = crate::agent::catalog::opencode_options();
            let default =
                crate::agent::acp_option(&options, Setting::Model).map(|o| o.current.clone());
            if !model.is_empty() && default.as_deref() != Some(model) {
                return Ok(());
            }
            match crate::agent::acp_option(&options, Setting::Effort) {
                Some(o) => o.options.iter().map(|c| c.id.clone()).collect(),
                None => {
                    return Err(format!(
                        // l10n: a reply to `arakun agent`, printed in the terminal.
                        "{} takes no --effort",
                        if model.is_empty() {
                            // l10n: a reply to `arakun agent`, printed in the terminal.
                            "this model"
                        } else {
                            model
                        }
                    ));
                }
            }
        }
    };
    if offered.iter().any(|e| e == effort) {
        Ok(())
    } else {
        let name = if model.is_empty() {
            // l10n: a reply to `arakun agent`, printed in the terminal.
            "the default model"
        } else {
            model
        };
        Err(format!(
            // l10n: a reply to `arakun agent`, printed in the terminal.
            "{name} takes no --effort {effort}; pick one of: {}",
            offered.join(", ")
        ))
    }
}

const TITLE_CHARS: usize = 60;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_handoff_prepends_and_bounds_previous_reply() {
        let mut req = Request {
            cwd: PathBuf::from("/p"),
            cmd: "agent".into(),
            args: vec![
                "new".into(),
                "claude/sonnet".into(),
                "/p".into(),
                String::new(),
                String::new(),
                "run tests".into(),
                String::new(),
                String::new(),
            ],
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        apply_handoff(&mut req, "s1", "all green");
        assert!(req.args[5].starts_with("Previous session (s1) finished with:\nall green\n\n"));
        assert!(req.args[5].ends_with("run tests"));

        let mut req2 = Request {
            cwd: PathBuf::from("/p"),
            cmd: "agent".into(),
            args: vec![
                "new".into(),
                "claude/sonnet".into(),
                "/p".into(),
                String::new(),
                String::new(),
                "next".into(),
            ],
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        let huge = "a".repeat(HANDOFF_MAX_BYTES + 200);
        apply_handoff(&mut req2, "s2", &huge);
        assert!(req2.args[5].contains('…'));
        assert!(req2.args[5].len() < HANDOFF_MAX_BYTES + 100);
    }

    #[test]
    fn non_claude_models_never_trigger_claude_quota_hold() {
        assert_eq!(claude_quota_hold("workers-ai/@cf/test", 0), None);
        assert_eq!(claude_quota_hold("", 0), None);
    }

    fn start() -> Request {
        Request {
            cwd: PathBuf::from("/p"),
            cmd: "agent".into(),
            args: vec!["new".into(), "claude/sonnet".into()],
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        }
    }

    fn after(id: &str) -> Wait {
        Wait::After(id.to_string().into())
    }

    fn chain(why: Wait) -> PendingChain {
        PendingChain {
            ticket: "q0".into(),
            why,
            root: None,
            req: start(),
        }
    }

    #[test]
    fn a_chain_waits_while_its_dependency_works() {
        for status in [Status::Working, Status::NeedsInput] {
            let mut chains = vec![chain(after("a"))];
            assert!(matches!(
                take_finished_chains(&mut chains, "a", status),
                Finished::Waiting
            ));
            assert_eq!(chains.len(), 1);
        }
    }

    #[test]
    fn a_chain_starts_when_its_dependency_goes_idle() {
        let mut chains = vec![chain(after("a")), chain(after("b")), chain(Wait::Quota)];
        let Finished::Done(ready) = take_finished_chains(&mut chains, "a", Status::Idle) else {
            panic!("the chain should be ready");
        };
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].why, after("a"));
        // The other session's chain and the one held for the limit stay queued.
        assert_eq!(chains.len(), 2);
    }

    #[test]
    fn a_chain_is_cancelled_when_its_dependency_fails() {
        let mut chains = vec![chain(after("a")), chain(after("a")), chain(after("b"))];
        assert!(matches!(
            take_finished_chains(&mut chains, "a", Status::Error),
            Finished::Failed(cancelled) if cancelled.len() == 2
        ));
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].why, after("b"));
    }

    #[test]
    fn an_error_with_no_chain_after_it_cancels_nothing() {
        let mut chains = vec![chain(after("b"))];
        assert!(matches!(
            take_finished_chains(&mut chains, "a", Status::Error),
            Finished::Done(ready) if ready.is_empty()
        ));
    }

    #[test]
    fn claude_chains_pause_at_90_and_resume_below_85() {
        let model = "claude/sonnet";
        assert_eq!(quota_hold(model, Some(89), NEARLY_USED_PCT), None);
        assert_eq!(quota_hold(model, Some(90), NEARLY_USED_PCT), Some(90));
        assert_eq!(quota_hold(model, Some(100), NEARLY_USED_PCT), Some(100));
        // Held at 90 and above, released only once under 85: 85 still holds.
        assert_eq!(quota_hold(model, Some(87), CHAIN_RESUME_PCT), Some(87));
        assert_eq!(quota_hold(model, Some(85), CHAIN_RESUME_PCT), Some(85));
        assert_eq!(quota_hold(model, Some(84), CHAIN_RESUME_PCT), None);
        // No reading of the window: do not hold.
        assert_eq!(quota_hold(model, None, NEARLY_USED_PCT), None);
        assert_eq!(quota_hold("workers-ai/x", Some(99), NEARLY_USED_PCT), None);
    }

    #[test]
    fn only_held_chains_resume() {
        let mut chains = vec![chain(Wait::Quota), chain(after("b")), chain(Wait::Place)];
        assert_eq!(take_quota_held(&mut chains).len(), 1);
        assert_eq!(chains.len(), 2);
        assert_eq!(chains[0].why, after("b"));
    }

    fn member<'a>(id: &'a str, opened_by: Option<&'a str>, status: Status) -> swarm::Member<'a> {
        swarm::Member {
            id,
            opened_by,
            status,
            settled: false,
        }
    }

    /// A start session `opener` asked for, in the swarm `root` leads.
    fn asked_by(opener: &str) -> Request {
        let mut req = start();
        req.args.resize(control::OPENER_ARG + 1, String::new());
        req.args[control::OPENER_ARG] = opener.into();
        req
    }

    const TWO: swarm::Limits = swarm::Limits {
        at_once: 2,
        in_all: 24,
    };

    #[test]
    fn a_queued_start_is_named_by_its_ticket_until_its_session_exists() {
        let mut queue = Queue::default();
        let first = queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        let second = queue.push(after("w1"), Some("c".into()), asked_by("c"));
        assert_eq!((first.as_ref(), second.as_ref()), ("q1", "q2"));
        assert_eq!(
            queue.named("q1"),
            Some(Ticketed::Waiting("waiting-place".into()))
        );
        assert_eq!(
            queue.named("q2"),
            Some(Ticketed::Waiting("after=w1".into()))
        );
        assert_eq!(queue.named("w1"), None);
        // Out of the queue: starting, then the session it became or why not.
        queue.chains.remove(0);
        queue
            .left
            .insert(first.clone(), Left::Starting("Docs".into()));
        assert_eq!(
            queue.named("q1"),
            Some(Ticketed::Waiting("starting".into()))
        );
        // A start card reads the same: it waits until its session is there.
        let waiting = |title: &str| TicketNow::Waiting(title.into());
        let (tickets, _) = queue.tickets();
        assert_eq!(tickets[0], ("q1".to_string(), waiting("Docs")));
        assert_eq!(tickets[1].0, "q2");
        queue.left.insert(first, Left::Session("w9".into()));
        assert_eq!(queue.named("q1"), Some(Ticketed::Session("w9".into())));
        queue
            .left
            .insert(second, Left::Failed("no such model".into()));
        queue.chains.clear();
        let now = [TicketNow::Session("w9".into()), TicketNow::Dropped];
        let named = ["q1", "q2"].map(String::from).into_iter().zip(now);
        assert_eq!(queue.tickets().0, named.collect::<Vec<_>>());
        assert_eq!(
            queue.named("q2"),
            Some(Ticketed::Failed("no such model".into()))
        );
    }

    #[test]
    fn a_ticket_keeps_who_asked_for_its_start() {
        let mut queue = Queue::default();
        let mine = queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        let nobodys = queue.push(Wait::Quota, None, start());
        assert_eq!(queue.opener(&mine), Some("c"));
        assert_eq!(queue.opener(&nobodys), None);
        assert_eq!(queue.opener("q9"), None);
        // Out of the queue, started or not, it is still that session's.
        queue.chains.clear();
        queue.left.insert(mine.clone(), Left::Failed("no".into()));
        assert_eq!(queue.opener(&mine), Some("c"));
    }

    #[test]
    fn a_swarm_counts_its_starts_that_are_no_session_yet() {
        let mut queue = Queue::default();
        queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        queue.push(Wait::Quota, Some("c".into()), asked_by("w1"));
        queue.push(after("x"), Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("other".into()), asked_by("other"));
        queue.push(after("x"), None, start());
        for root in ["c", "other", "c"] {
            queue.make(root.into(), &asked_by(root));
        }
        assert_eq!(
            queue.coming("c"),
            swarm::Coming {
                making: 2,
                in_line: 1,
                held: 2,
            }
        );
        assert_eq!(queue.coming("nobody"), swarm::Coming::default());
    }

    #[test]
    fn a_swarm_lists_its_starts_with_what_each_waits_for() {
        use swarm::Waits;
        let mut queue = Queue::default();
        queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("other".into()), asked_by("other"));
        queue.push(Wait::Quota, Some("c".into()), asked_by("w1"));
        queue.push(Wait::Place, Some("c".into()), asked_by("w1"));
        queue.push(after("x"), Some("c".into()), asked_by("c"));
        queue.make("c".into(), &asked_by("w1"));
        let title = |id: &str| (id == "x").then(|| "Billing routes".to_string());
        // Session `c` lists what it and its worker asked for: the one whose
        // environment is being made, then the queued in the order they came.
        let starts = queue.starts(|id| matches!(id, "c" | "w1"), title);
        let ids: Vec<&str> = starts.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["making-1", "q1", "q3", "q4", "q5"]);
        assert!(matches!(starts[0].waits, Waits::Environment(_)));
        let waits: Vec<Waits> = starts[1..].iter().map(|s| s.waits.clone()).collect();
        assert_eq!(
            waits,
            [
                Waits::Place(1),
                Waits::Limit,
                Waits::Place(2),
                Waits::After("Billing routes".into()),
            ]
        );
        // The worker lists its own, each at its place in the swarm's line.
        let own = queue.starts(|id| id == "w1", title);
        let own: Vec<(&str, &Waits)> = own.iter().map(|s| (s.id.as_str(), &s.waits)).collect();
        assert_eq!(own.len(), 3);
        assert_eq!(own[2], ("q4", &Waits::Place(2)));
        // A session that is gone is named by its id.
        let gone = queue.starts(|id| id == "c", |_| None);
        assert_eq!(gone[1].waits, Waits::After("x".into()));
    }

    #[test]
    fn a_start_is_titled_by_its_name_or_its_prompts_first_line() {
        let mut req = asked_by("c");
        assert_eq!(title_of(&req), "");
        req.args[5] = "\n  Fix the login\nand the logout".into();
        assert_eq!(title_of(&req), "Fix the login");
        req.args[3] = "Login".into();
        assert_eq!(title_of(&req), "Login");
    }

    #[test]
    fn starts_leave_the_line_in_the_order_they_came() {
        let mut queue = Queue::default();
        queue.push(after("x"), Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("d".into()), asked_by("d"));
        let full = [
            member("c", None, Status::Working),
            member("w1", Some("c"), Status::Working),
            member("w2", Some("w1"), Status::NeedsInput),
            member("d", None, Status::Idle),
        ];
        // `c`'s swarm is full, so its first in line keeps the second waiting
        // too; `d`'s start does not wait behind another swarm's.
        assert_eq!(queue.next_placed(&full, TWO), Some(3));
        let mut free = full;
        free[2].status = Status::Idle;
        assert_eq!(queue.next_placed(&free, TWO), Some(1));
        // A start whose environment is being made holds the place.
        queue.make("c".into(), &asked_by("c"));
        assert_eq!(queue.next_placed(&free, TWO), Some(3));
        queue.chains.remove(3);
        assert_eq!(queue.next_placed(&free, TWO), None);
    }

    #[test]
    fn stop_all_takes_the_swarms_starts_out_before_any_turn_is_stopped() {
        let mut queue = Queue::default();
        queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        queue.push(after("w1"), Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("other".into()), asked_by("other"));
        // A person asked for it: the stop of `w1` would start it all the same.
        queue.push(after("w1"), None, start());
        let made = queue.make("c".into(), &asked_by("c"));
        let theirs = queue.make("other".into(), &asked_by("other"));
        let members = [
            member("c", None, Status::Working),
            member("w1", Some("c"), Status::NeedsInput),
            member("w2", Some("c"), Status::Idle),
            member("other", None, Status::Idle),
        ];
        let plan = queue.stop_plan(&members, "c").unwrap();
        queue.stop_starts(&plan, "c");
        assert_eq!(plan.stop, ["w1", "c"]);
        // The other swarm's start is the only one left in line.
        assert_eq!(queue.chains.len(), 1);
        assert_eq!(queue.chains[0].ticket.as_ref(), "q3");
        let never = Ticketed::Failed("stopped before it started".into());
        for ticket in ["q1", "q2", "q4"] {
            assert_eq!(queue.named(ticket), Some(never.clone()));
        }
        // A start whose environment is being made starts no session.
        assert!(queue.made(&made));
        assert!(!queue.made(&theirs));
        assert!(queue.making.is_empty());
        // A session that is gone leads no swarm to stop.
        assert!(queue.stop_plan(&members, "nobody").is_none());
    }

    #[test]
    fn a_removed_session_takes_its_queued_starts_with_it() {
        let mut queue = Queue::default();
        queue.push(Wait::Place, Some("c".into()), asked_by("c"));
        queue.push(Wait::Place, Some("c".into()), asked_by("w1"));
        queue.push(after("x"), Some("d".into()), asked_by("d"));
        queue.forget("w1");
        assert_eq!(queue.chains.len(), 2);
        queue.forget("c");
        assert_eq!(queue.chains.len(), 1);
        assert_eq!(queue.chains[0].root.as_deref(), Some("d"));
    }
}
