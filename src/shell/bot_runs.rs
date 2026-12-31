//! Runs a bot's automations while the window is open, and tells the person
//! when a bot asks something. What is due is decided in
//! `core/src/bots/automation.rs`; this starts the chats, watches how their
//! turns end and writes that down.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, SharedString, Window};

use super::Shell;
use super::bots::Listed;
use super::island::Open;
use crate::agent::{AgentKind, Thread, ThreadEvent, ThreadStatus, plan};
use crate::automation::limits;
use crate::bots::automation::{Moment, Reason, Run, RunsIn, Start, State, day_start};
use crate::bots::item::{By, Change};
use crate::bots::{Automations, Bot, aside, session, store};
use crate::github::bot_events;
use crate::island::{self as isl, AlertKind, Row};
use crate::model::{self, Status, unix_now};
use crate::phone::notify::Kind;
use crate::t;

/// How often the bots' files are read; a run starts at most this late.
pub(super) const TICK: Duration = Duration::from_secs(3);
const PRECHECK_LIMIT: Duration = Duration::from_secs(60);
/// A chat still quiet this long after its run started lost it.
const SETTLE_SECS: u64 = 60;
/// A turn that ends this soon after its question was told needs no second
/// notice.
const ASKED_SECS: u64 = 60;

/// An item that waits on the person: bot, item number, question.
type Ask = (String, u32, String);

/// What the window remembers between looks at the bots.
#[derive(Default)]
pub(super) struct Watch {
    /// The questions seen so far; None until the first look, which tells
    /// none: the person saw those before.
    asks: Option<HashSet<Ask>>,
    /// What ended before the last look, told the same way.
    ended: Option<HashSet<Ended>>,
    /// When each bot's last question or end was told.
    asked: HashMap<String, u64>,
    /// Home Chats the person replaced while they worked, with their bot: what
    /// they end with goes to the new one.
    pub left: HashMap<String, String>,
    /// Of those, the ones whose last turn went to the new one: it waits on
    /// the person there.
    moved: HashSet<String>,
    /// Why GitHub could not be read the last time, so no event arrives.
    pub github_problem: Option<String>,
    /// The same of Linear.
    pub linear_problem: Option<String>,
}

/// Every question in `bots` that is not put off. One put off counts as new
/// when it comes back.
fn asks(bots: &[Listed], now: u64) -> HashSet<Ask> {
    bots.iter()
        .flat_map(|l| {
            l.items
                .items
                .iter()
                .filter(|i| i.status == crate::bots::Status::WaitingOnYou && !i.is_snoozed(now))
                .filter_map(|i| {
                    let q = i.question.as_ref()?;
                    Some((l.bot.id.clone(), i.number, q.shown()))
                })
        })
        .collect()
}

/// Something of a bot that ended: the bot, whether it failed, its number and
/// what it is called.
type Ended = (String, bool, u32, String);

/// The items the bots finished, and the runs that failed.
fn ended(bots: &[Listed]) -> HashSet<Ended> {
    let done = |l: &Listed| -> Vec<Ended> {
        let by_bot = |i: &&crate::bots::Item| {
            let last = i.history.iter().rev().find_map(|e| match e.change {
                Change::Status { to, .. } => Some((to, e.by)),
                _ => None,
            });
            last == Some((crate::bots::Status::Done, By::Bot))
        };
        let items = l.items.items.iter().filter(by_bot);
        let failed = |r: &&Run| r.state == State::Failed;
        let runs = l.automations.runs.iter().filter(failed);
        let id = || l.bot.id.clone();
        items
            .map(|i| (id(), false, i.number, i.title.clone()))
            .chain(runs.map(|r| (id(), true, r.id, r.name.clone())))
            .collect()
    };
    bots.iter().flat_map(done).collect()
}

/// How a run's turn ended, when `ev` ends it. `waiting`: it waits for the
/// usage limit to reset and goes on after. `behind`: subagents still work, so
/// [`ThreadEvent::Settled`] follows.
fn run_end(ev: &ThreadEvent, waiting: bool, behind: bool) -> Option<State> {
    match ev {
        ThreadEvent::Finished { .. } if waiting => None,
        ThreadEvent::Finished { stop_reason } => match stop_reason.as_str() {
            "cancelled" => Some(State::Canceled),
            "error" => Some(State::Failed),
            _ => (!behind).then_some(State::Done),
        },
        ThreadEvent::Settled => Some(State::Done),
        ThreadEvent::LimitWaitDropped => Some(State::Failed),
        _ => None,
    }
}

/// Ends the runs an Arakun that closed left going. Blocking.
pub(super) fn strand_runs() {
    let root = store::root();
    for bot in store::list(&root) {
        let file = store::automations(&root, &bot.id);
        if file.load().runs.iter().any(|r| r.state == State::Running) {
            edit(&bot.id, |all| (all.strand(unix_now()), ()));
        }
    }
}

/// Changes bot `id`'s automations on disk; None when that failed.
pub(super) fn edit<R>(id: &str, f: impl FnOnce(&mut Automations) -> (bool, R)) -> Option<R> {
    store::automations(&store::root(), id)
        .edit(f)
        .map_err(|e| eprintln!("arakun: could not save the automations of bot {id}: {e}"))
        .ok()
}

fn finish(id: &str, run: u32, state: State, reason: Option<Reason>) {
    edit(id, |all| (all.finish(run, state, reason, unix_now()), ()));
}

/// Whether the 5-hour limit of the plan `bot` works on is nearly used, so
/// nothing starts by itself.
pub(super) fn plan_nearly_used(bot: &Bot) -> bool {
    let five_hour = plan::latest().and_then(|p| p.five_hour_at(unix_now()));
    limits::nearly_used(AgentKind::from_id(&bot.agent.kind), five_hour)
}

/// Runs a precheck in `dir`: why the run is skipped, or None to go on.
/// Blocking.
fn precheck(command: &str, dir: &Path, bot: &str) -> Option<Reason> {
    let mut cmd = crate::platform::shell_command(command);
    crate::platform::no_window(&mut cmd);
    cmd.current_dir(dir).env(session::ENV_VAR, bot);
    match crate::platform::output_within(&mut cmd, None, PRECHECK_LIMIT) {
        Ok(out) if out.status.success() => None,
        Ok(out) => Some(Reason::PrecheckSaidNo(out.status.code())),
        Err(e) => Some(Reason::PrecheckDidNotRun(e.to_string())),
    }
}

impl Shell {
    /// Reads GitHub for the bots' events while some automation listens for
    /// them: at once when one starts to, then as often as the reads' cost
    /// allows. What it finds waits in the automations for the next look.
    pub(super) fn watch_bot_events(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (mut last, mut next) = (BTreeSet::new(), 0);
            loop {
                let Ok((wanted, watched)) = this.update(cx, |this, _| {
                    let bots = this.bots.iter().map(|l| (&l.bot, &l.automations));
                    (bot_events::wanted(bots), this.watched_by_person())
                }) else {
                    break;
                };
                if wanted != last || (!wanted.is_empty() && unix_now() >= next) {
                    last = wanted.clone();
                    let (secs, problem) = cx
                        .background_spawn(async move {
                            let root = store::root();
                            let secs = bot_events::look(&root, &wanted, &watched);
                            (secs, store::github(&root).load().problem)
                        })
                        .await;
                    next = unix_now() + secs;
                    let told = this.update(cx, |this, cx| {
                        if this.bot_watch.github_problem != problem {
                            this.bot_watch.github_problem = problem;
                            cx.notify();
                        }
                    });
                    if told.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    /// Asks Linear for the bots' events while some automation listens for
    /// them, as [`watch_bot_events`](Self::watch_bot_events) does GitHub.
    pub(super) fn watch_linear_for_bots(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (mut listened, mut next) = (None, 0);
            loop {
                let Ok(listens) = this.update(cx, |this, _| {
                    this.bots
                        .iter()
                        .any(|l| crate::bots::linear::wanted(&l.bot, &l.automations.list))
                }) else {
                    break;
                };
                if (listens && unix_now() >= next) || listened != Some(listens) {
                    listened = Some(listens);
                    let (secs, problem) = cx
                        .background_spawn(async move {
                            let root = store::root();
                            if !listens {
                                crate::linear::bot_events::stop(&root);
                                return (0, None);
                            }
                            let secs = crate::linear::bot_events::look(&root);
                            (secs, store::linear(&root).load().problem)
                        })
                        .await;
                    next = unix_now() + secs;
                    let told = this.update(cx, |this, cx| {
                        if this.bot_watch.linear_problem != problem {
                            this.bot_watch.linear_problem = problem;
                            cx.notify();
                        }
                    });
                    if told.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    /// Tells the person each question asked since the last look, on the
    /// island and in the Inbox, unless the bot's page is in front of them.
    pub(super) fn tell_bot_asks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_bot_ends(window, cx);
        let now = asks(&self.bots, unix_now());
        let Some(before) = self.bot_watch.asks.replace(now.clone()) else {
            return self.feed_island(window, cx);
        };
        if before == now {
            return;
        }
        let root = store::root();
        for (id, _, question) in now.difference(&before) {
            let Some(bot) = self.bots.iter().map(|l| &l.bot).find(|b| b.id == *id) else {
                continue;
            };
            let (name, n) = (bot.name.clone(), bot.notifications.clone());
            let in_front = window.is_window_active()
                && self.has_projects()
                && self.env().path == store::dir(&root, id);
            self.bot_watch.asked.insert(id.clone(), unix_now());
            if in_front || n.mute || !n.waiting_on_you {
                continue;
            }
            self.notify(
                AlertKind::Input,
                &t!("bots-item-asks", bot = name),
                question,
                Some(Open::Bot(id.clone())),
                cx,
            );
        }
        self.feed_island(window, cx);
    }

    /// Tells the person what a bot finished or could not, when they asked to
    /// hear it and are not looking at that bot.
    fn tell_bot_ends(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = ended(&self.bots);
        let Some(before) = self.bot_watch.ended.replace(now.clone()) else {
            return;
        };
        for (id, failed, _, what) in now.difference(&before) {
            let Some(bot) = self.bots.iter().map(|l| &l.bot).find(|b| b.id == *id) else {
                continue;
            };
            let n = &bot.notifications;
            let wanted = if *failed {
                n.could_not_finish
            } else {
                n.finished
            };
            let in_front = window.is_window_active()
                && self.has_projects()
                && self.env().path == store::dir(&store::root(), id);
            if n.mute || !wanted || in_front {
                continue;
            }
            let (kind, title) = if *failed {
                let title = t!("bots-notice-says-failed", bot = bot.name.as_str());
                (AlertKind::Failure, title)
            } else {
                let title = t!("bots-notice-says-finished", bot = bot.name.as_str());
                (AlertKind::Success, title)
            };
            self.bot_watch.asked.insert(id.clone(), unix_now());
            self.notify(kind, &title, what, Some(Open::Bot(id.clone())), cx);
        }
    }

    fn told_a_moment_ago(&self, bot: &str) -> bool {
        let at = self.bot_watch.asked.get(bot).copied().unwrap_or(0);
        unix_now().saturating_sub(at) < ASKED_SECS
    }

    /// Whether a notice of `kind` about a chat in `env` stays untold: the
    /// bot's own settings, a question told a moment ago, or a run with
    /// nothing to say.
    pub(super) fn bot_stays_quiet(&self, env: &Path, id: &str, kind: Kind, t: &Thread) -> bool {
        let Some(Listed {
            bot, automations, ..
        }) = self.bot_in(env)
        else {
            return false;
        };
        // Its leader is told, and tells the person once all of it is back.
        if kind != Kind::Input && self.is_group_work(id)
            || kind == Kind::Done && self.group_still_works(&bot.id)
        {
            return true;
        }
        let n = &bot.notifications;
        n.mute
            || match kind {
                Kind::Input => !n.waiting_on_you,
                // A run's failure is told as the run's.
                Kind::Error => {
                    let now = unix_now();
                    let just = |r: &Run| r.ended.is_none_or(|at| now.saturating_sub(at) < 10);
                    let mut runs = automations.runs.iter();
                    !n.could_not_finish || runs.any(|r| r.session.as_deref() == Some(id) && just(r))
                }
                Kind::Done => {
                    !n.finished
                        || self.told_a_moment_ago(&bot.id)
                        || session::is_nothing_new(&super::sessions::last_reply(t))
                }
            }
    }

    /// Whether a turn that ended in a bot's chat needs no look: it had
    /// nothing new or was stopped, and the bot asks nothing.
    pub(super) fn bot_run_is_quiet(
        &self,
        env: &Path,
        id: &str,
        stop_reason: &str,
        t: &Thread,
    ) -> bool {
        self.is_group_work(id)
            || self.bot_watch.moved.contains(id)
            || self.bot_in(env).is_some_and(|l| {
                l.asks == 0
                    && (stop_reason == "cancelled"
                        || session::is_nothing_new(&super::sessions::last_reply(t)))
            })
    }

    /// The bot whose folder `env` is, as last read.
    pub(super) fn bot_in(&self, env: &Path) -> Option<&Listed> {
        let root = store::root();
        // Most sessions are no bot's: told without going through the bots.
        session::in_bots_folder(&root, env)
            .then(|| {
                self.bots
                    .iter()
                    .find(|l| store::dir(&root, &l.bot.id) == env)
            })
            .flatten()
    }

    /// Starts what is due in every bot, and ends the runs that were canceled
    /// or lost their chat.
    pub(super) fn run_bot_automations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = unix_now();
        let root = store::root();
        let mut changed = false;
        let bots: Vec<(Bot, Automations)> = self
            .bots
            .iter()
            .filter(|l| {
                !l.automations.list.is_empty()
                    || l.automations.runs.iter().any(|r| r.state == State::Running)
            })
            .map(|l| (l.bot.clone(), l.automations.clone()))
            .collect();
        for (bot, mut seen) in bots {
            let dir = store::dir(&root, &bot.id);
            changed |= self.settle_bot_runs(&bot, &dir, &seen, now, cx);
            let m = Moment {
                now,
                day_start: day_start(now),
                active: bot.active,
                limit: bot.max_runs_a_day,
                home_busy: self.bot_home_busy(&bot, &dir, cx),
                plan_nearly_used: plan_nearly_used(&bot),
            };
            // Tried on the copy first: most looks find nothing, and write
            // nothing.
            if !seen.take(&m).changed {
                continue;
            }
            let Some(taken) = edit(&bot.id, |all| {
                let t = all.take(&m);
                (t.changed, t)
            }) else {
                continue;
            };
            changed |= taken.changed;
            if taken.limit_reached && !bot.notifications.mute && bot.notifications.could_not_finish
            {
                self.notify(
                    AlertKind::Warning,
                    &t!("bots-limit-title", bot = bot.name.clone()),
                    &t!("bots-limit-body", count = bot.max_runs_a_day.unwrap_or(0)),
                    Some(Open::Bot(bot.id.clone())),
                    cx,
                );
            }
            for start in taken.start {
                self.start_bot_run(bot.clone(), start, window, cx);
            }
        }
        if changed {
            self.bots_changed(cx);
        }
    }

    /// Whether the bot's Home Chat has work or a question of its own: a run
    /// sent now would only queue behind it.
    pub(super) fn bot_home_busy(&self, bot: &Bot, dir: &Path, cx: &Context<Self>) -> bool {
        bot.home_chat
            .as_deref()
            .is_some_and(|id| self.bot_chat_busy(dir, id, cx) == Some(true))
    }

    /// Whether the chat `id` works, waits or left something running; None
    /// when it is gone.
    pub(super) fn bot_chat_busy(&self, dir: &Path, id: &str, cx: &Context<Self>) -> Option<bool> {
        let env = self.find_env(dir)?;
        let s = &env.sessions[env.session_index(id)?];
        Some(
            matches!(s.status, Status::Working | Status::NeedsInput)
                || s.live.as_ref().is_some_and(|l| {
                    let t = l.thread.read(cx);
                    t.is_busy() || t.in_background() || t.limit_due().is_some()
                }),
        )
    }

    /// Ends the runs the person canceled, and those whose chat is gone or
    /// stopped without an end: one left running would hold its automation
    /// back for good.
    fn settle_bot_runs(
        &mut self,
        bot: &Bot,
        dir: &Path,
        seen: &Automations,
        now: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut any = false;
        for r in seen.runs.iter().filter(|r| r.state == State::Running) {
            if r.cancel {
                // Written down first: the turn's own end then finds it over.
                finish(&bot.id, r.id, State::Canceled, None);
                any = true;
                let thread = r.session.as_deref().and_then(|id| {
                    let env = self.find_env(dir)?;
                    let live = env.sessions[env.session_index(id)?].live.as_ref()?;
                    Some(live.thread.clone())
                });
                if let Some(thread) = thread {
                    thread.update(cx, |t, cx| t.cancel(cx));
                }
                continue;
            }
            let Some(id) = r.session.as_deref() else {
                continue;
            };
            let reason = match self.bot_chat_busy(dir, id, cx) {
                None => Reason::ChatDeleted,
                Some(false) if now.saturating_sub(r.started) > SETTLE_SECS => Reason::ChatStopped,
                Some(_) => continue,
            };
            finish(&bot.id, r.id, State::Failed, Some(reason));
            any = true;
        }
        any
    }

    fn start_bot_run(
        &mut self,
        bot: Bot,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = start.precheck.clone() else {
            return self.send_bot_run(&bot, &start, window, cx);
        };
        let dir = store::dir(&store::root(), &bot.id);
        let at = bot.projects().find(|p| p.is_dir()).cloned().unwrap_or(dir);
        let id = bot.id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let skip = cx
                .background_spawn(async move { precheck(&command, &at, &id) })
                .await;
            if let Some(why) = skip {
                finish(&bot.id, start.run, State::Skipped, Some(why));
                let _ = this.update(cx, |this, cx| this.bots_changed(cx));
                return;
            }
            // The person may have started talking to it meanwhile.
            loop {
                let sent = this.update_in(cx, |this, window, cx| {
                    let going = store::automations(&store::root(), &bot.id)
                        .load()
                        .runs
                        .iter()
                        .any(|r| r.id == start.run && r.state == State::Running && !r.cancel);
                    let dir = store::dir(&store::root(), &bot.id);
                    if going && start.runs_in == RunsIn::Home && this.bot_home_busy(&bot, &dir, cx)
                    {
                        return false;
                    }
                    if going {
                        this.send_bot_run(&bot, &start, window, cx);
                    }
                    true
                });
                if !matches!(sent, Ok(false)) {
                    return;
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    /// Sends the run's prompt to its chat, in the background: what is on
    /// screen stays.
    fn send_bot_run(
        &mut self,
        bot: &Bot,
        start: &Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let own = (start.runs_in == RunsIn::New).then_some(start.name.as_str());
        match self.send_to_bot(bot, own, start.prompt.clone(), window, cx) {
            Some(chat) => {
                edit(&bot.id, |all| (all.started_in(start.run, &chat), ()));
            }
            None => finish(
                &bot.id,
                start.run,
                State::Failed,
                Some(Reason::ChatNotStarted),
            ),
        }
        self.bots_changed(cx);
    }

    /// Sends `prompt` to the bot in the background: in a chat of its own
    /// named `own`, else in its Home Chat, which starts when there is none.
    /// The chat it went to.
    pub(super) fn send_to_bot(
        &mut self,
        bot: &Bot,
        own: Option<&str>,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let dir = store::dir(&store::root(), &bot.id);
        self.list_bot_folder(bot, &dir, cx);
        let home = self.bot_of_env(&dir).and_then(|b| b.home_chat);
        let open_home = home.clone().filter(|h| {
            own.is_none()
                && self
                    .find_env(&dir)
                    .is_some_and(|e| e.session_index(h).is_some())
        });
        if let Some(home) = open_home {
            return self
                .send_to_session(&dir, &home, prompt, window, cx)
                .then_some(home);
        }
        let title: SharedString = own.unwrap_or(&bot.name).to_string().into();
        // After `/new` the person looks at the empty chat this one starts in.
        let waits_here = own.is_none()
            && self.try_env().is_some_and(|e| e.path == dir)
            && self.active_session_id().is_none();
        let id = self.start_session_with(
            &dir,
            AgentKind::from_id(&bot.agent.kind),
            title,
            prompt,
            waits_here,
            Vec::new(),
            window,
            cx,
        );
        // A bot's first chat becomes its Home Chat; a run's own chat must not.
        if own.is_some() && id.is_some() {
            super::bots::set_home_chat(&bot.id, home);
        }
        id.map(|id| id.to_string())
    }

    /// Something happened in the chat `id` of `env`: ends the run it was, if
    /// it was one. Questions its turn left are told first, so its end needs
    /// no notice of its own.
    pub(super) fn bot_chat_event(
        &mut self,
        env: &Path,
        id: &str,
        thread: &Entity<Thread>,
        ev: &ThreadEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !session::in_bots_folder(&store::root(), env) {
            return;
        }
        // Also with work left behind: what it said so far is for the person.
        if matches!(ev, ThreadEvent::Finished { stop_reason }
            if !matches!(stop_reason.as_str(), "cancelled" | "error"))
            && let Some(bot) = session::bot_of(&store::root(), env)
        {
            self.reply_on_item(&bot, thread, cx);
        }
        if matches!(ev, ThreadEvent::StatusChanged)
            && let Some(bot) = session::bot_of(&store::root(), env)
        {
            self.note_request(&bot, cx);
        }
        let t = thread.read(cx);
        let failed_to_start = matches!(ev, ThreadEvent::StatusChanged)
            && matches!(t.status(), ThreadStatus::Error(_));
        let end = if failed_to_start {
            Some(State::Failed)
        } else {
            run_end(ev, t.limit_due().is_some(), t.in_background())
        };
        let Some(end) = end else {
            return;
        };
        let reason = match end {
            State::Failed => Some(Reason::Agent(super::sessions::error_text(t))),
            _ => None,
        };
        let nothing =
            end == State::Done && session::is_nothing_new(&super::sessions::last_reply(t));
        let Some(bot) = session::bot_of(&store::root(), env) else {
            return;
        };
        if let Some(end) = self.group_turn_ended(&bot, id, thread.read(cx), end) {
            self.apply_group_end(end, cx);
        }
        self.bot_watch.moved.remove(id);
        if self.bot_watch.left.remove(id).is_some()
            && end == State::Done
            && !nothing
            && !self.group_still_works(&bot)
            && let Some(record) = store::find(&store::root(), &bot)
        {
            let reply = super::sessions::last_reply(thread.read(cx));
            self.send_to_bot(&record, None, session::moved_prompt(&reply), window, cx);
            self.bot_watch.moved.insert(id.to_string());
        }
        let runs = store::automations(&store::root(), &bot).load();
        if let Some(run) = runs.running_in(id) {
            let run = run.id;
            edit(&bot, |all| {
                let ended = all.finish(run, end, reason, unix_now());
                if ended && nothing {
                    all.found_nothing(run);
                }
                (ended, ())
            });
        }
        self.bots_changed(cx);
        self.tell_bot_asks(window, cx);
    }

    /// The turn that ended was about an item: what the bot answered goes on
    /// it, where the person wrote.
    fn reply_on_item(&mut self, bot: &str, thread: &Entity<Thread>, cx: &mut Context<Self>) {
        let Some(turn) = aside::answered(thread.read(cx).entries()) else {
            return;
        };
        let n = turn.about.item;
        // What the person did not ask for is no answer to them.
        let asked = turn.about.kind == aside::Kind::Message;
        let items = store::items(&store::root(), bot).load();
        let Some(says) = items.get(n).and_then(|i| turn.for_item(i)) else {
            return;
        };
        let in_front =
            self.shows_item(bot, n) && self.bot_on_screen().is_some_and(|l| l.bot.id == bot);
        self.edit_bot_items(bot, cx, |its, now| {
            its.comment(n, says, By::Bot, now)?;
            if in_front || !asked {
                Ok(())
            } else {
                its.unsee(n)
            }
        });
        self.show_item_end(bot, n);
    }

    /// Lists the bot's folder among the projects, without going there.
    fn list_bot_folder(&mut self, bot: &Bot, dir: &PathBuf, cx: &mut Context<Self>) {
        if self.projects.iter().any(|p| p.path == *dir) {
            return;
        }
        let mut project = super::state::new_space(dir);
        project.name = bot.name.clone().into();
        project.icon = model::unique_icon(project.icon, |icon| {
            self.projects.iter().any(|p| p.icon == icon)
        });
        self.projects.push(project);
        self.save(cx);
    }

    /// The bot whose session `s` in `env` is: its own chat, or a worker's.
    pub(super) fn bot_behind_session(&self, env: &Path, s: &model::Session) -> Option<String> {
        let own = self.bot_in(env).map(|l| l.bot.id.clone());
        let started = || s.bot.clone().filter(|id| self.listed_bot(id).is_some());
        own.or_else(started)
    }

    /// The bots on the island, one row each. A group is its leader's: the
    /// person talks with that one.
    pub(super) fn bot_rows(&self, sessions: &BotSessions) -> Vec<Row> {
        let now = unix_now();
        let mut rows = Vec::new();
        for l in &self.bots {
            let id = &l.bot.id;
            let group = self.groups.of(id);
            if group.is_some_and(|g| g.leader != *id) {
                continue;
            }
            let of = |id: &str| sessions.get(id).map(Vec::as_slice).unwrap_or_default();
            let members = group.iter().flat_map(|g| &g.members);
            let others: Vec<_> = members.flat_map(|m| of(m)).collect();
            let asked = l
                .items
                .items
                .iter()
                .filter(|_| l.bot.active && !l.bot.notifications.mute)
                .filter(|i| i.status == crate::bots::Status::WaitingOnYou && !i.is_snoozed(now))
                .max_by_key(|i| (i.asked_at(), i.number))
                .and_then(|i| Some((i.question.as_ref()?.shown(), i.touched)));
            let mut at_it: Vec<String> = Vec::new();
            for t in group.iter().flat_map(|g| g.active()) {
                let name = self.listed_bot(&t.member).map(|l| l.bot.name.clone());
                if let Some(name) = name.filter(|n| !at_it.contains(n)) {
                    at_it.push(name);
                }
            }
            let at_it = (!at_it.is_empty()).then(|| {
                let count = at_it.len();
                let who = super::bot_talk::names(&at_it).to_string();
                t!("bots-island-working", count = count, who = who)
            });
            let row = Row {
                key: Open::Bot(id.clone()).key(),
                status: isl::Status::Waiting,
                model: l.bot.name.clone().into(),
                name: SharedString::default(),
                project: SharedString::default(),
                doing: SharedString::default(),
                elapsed: SharedString::default(),
                cost: SharedString::default(),
                updated: 0,
                stops: false,
            };
            rows.extend(bot_row(row, l.bot.active, asked, at_it, of(id), &others));
        }
        rows
    }
}

/// The sessions of each bot that the island would list, with their cost.
pub(super) type BotSessions = HashMap<String, Vec<(Row, f64)>>;

/// The one row of a bot, from `row` with its name: what it asks the person,
/// else what it does or did last. `others` are the sessions of the bots it
/// leads, which count while they work. A bot that is off shows only while it
/// works.
fn bot_row(
    mut row: Row,
    active: bool,
    asked: Option<(String, u64)>,
    at_it: Option<SharedString>,
    own: &[(Row, f64)],
    others: &[&(Row, f64)],
) -> Option<Row> {
    use isl::Status;
    let usd: f64 = own
        .iter()
        .chain(others.iter().copied())
        .map(|(_, c)| c)
        .sum();
    if usd > 0. {
        row.cost = crate::agent::fmt_cost(usd, "USD", false).into();
    }
    let latest = |status: Status| {
        let with = own.iter().filter(move |(r, _)| r.status == status);
        with.map(|(r, _)| r).max_by_key(|r| r.updated)
    };
    if let Some((question, at)) = asked {
        (row.doing, row.updated) = (question.into(), at);
        return Some(row);
    }
    let waits = others.iter().find(|(r, _)| r.status == Status::Waiting);
    let from = |mut row: Row, r: &Row| {
        (row.key, row.status, row.stops) = (r.key.clone(), r.status, r.stops);
        (row.doing, row.elapsed) = (r.doing.clone(), r.elapsed.clone());
        row.updated = r.updated;
        row
    };
    if let Some(r) = latest(Status::Waiting).or(waits.map(|(r, _)| r)) {
        return Some(from(row, r));
    }
    if let Some(says) = at_it {
        let works = own.iter().chain(others.iter().copied());
        let works = works
            .map(|(r, _)| r)
            .filter(|r| r.status == Status::Working);
        // The one that began first: "12:04" is longer than "1:06".
        let since = works.max_by_key(|r| (r.elapsed.len(), r.elapsed.clone()));
        row.elapsed = since.map(|r| r.elapsed.clone()).unwrap_or_default();
        row.updated = since.map_or(0, |r| r.updated);
        (row.status, row.doing) = (Status::Working, says);
        return Some(row);
    }
    let last = latest(Status::Working)
        .or_else(|| latest(Status::Error).filter(|_| active))
        .or_else(|| latest(Status::Done).filter(|_| active))?;
    Some(from(row, last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::item::{Move, Question};

    fn row(key: &str, status: isl::Status, elapsed: &str) -> Row {
        Row {
            key: key.to_string().into(),
            status,
            model: "Opus 5.5".into(),
            name: SharedString::default(),
            project: SharedString::default(),
            doing: key.to_string().into(),
            elapsed: elapsed.to_string().into(),
            cost: SharedString::default(),
            updated: 5,
            stops: false,
        }
    }

    #[test]
    fn a_bot_is_one_row_whatever_its_group_does() {
        use isl::Status;
        let bot = || row("pip", Status::Waiting, "");
        let own = [(row("home", Status::Done, "0:05"), 0.5)];
        let docs = (row("docs", Status::Working, "0:12"), 0.25);
        let code = (row("code", Status::Working, "12:04"), 0.25);
        let others = [&docs, &code];

        let asks = Some(("Push it?".to_string(), 9));
        let r = bot_row(bot(), true, asks, None, &own, &others).unwrap();
        assert_eq!((r.doing.as_ref(), r.status), ("Push it?", Status::Waiting));
        assert_eq!(r.cost, "$1.00");

        let at_it = Some("Docs and Code are working".into());
        let r = bot_row(bot(), true, None, at_it, &own, &others).unwrap();
        assert_eq!(r.doing, "Docs and Code are working");
        assert_eq!((r.elapsed.as_ref(), r.status), ("12:04", Status::Working));

        let r = bot_row(bot(), true, None, None, &own, &[]).unwrap();
        assert_eq!((r.key.as_ref(), r.status), ("home", Status::Done));
        assert!(bot_row(bot(), false, None, None, &own, &[]).is_none());
        assert!(bot_row(bot(), true, None, None, &[], &[]).is_none());
    }

    fn finished(r: &str) -> ThreadEvent {
        ThreadEvent::Finished {
            stop_reason: r.into(),
        }
    }

    #[test]
    fn a_run_ends_as_its_turn_does() {
        assert_eq!(
            run_end(&finished("end_turn"), false, false),
            Some(State::Done)
        );
        assert_eq!(
            run_end(&finished("cancelled"), false, false),
            Some(State::Canceled)
        );
        assert_eq!(
            run_end(&finished("error"), false, false),
            Some(State::Failed)
        );
        // Subagents still work: it ends once they settle.
        assert_eq!(run_end(&finished("end_turn"), false, true), None);
        assert_eq!(
            run_end(&ThreadEvent::Settled, false, false),
            Some(State::Done)
        );
        // It goes on when the usage limit resets.
        assert_eq!(run_end(&finished("error"), true, false), None);
        assert_eq!(run_end(&ThreadEvent::Changed, false, false), None);
    }

    #[test]
    fn only_items_that_wait_on_the_person_are_asks() {
        let mut items = crate::bots::Items::default();
        let n = items.add("Lint", None, None, By::Bot, 1).unwrap();
        items.add("Other", None, None, By::Bot, 1).unwrap();
        let ask = Move {
            question: Some(Question {
                text: "Allow it?".into(),
                ..Question::default()
            }),
            ..Move::default()
        };
        items
            .set_status(n, crate::bots::Status::WaitingOnYou, ask, By::Bot, 2)
            .unwrap();
        let listed = Listed {
            bot: Bot::new("pip", "Pip", "", 1),
            items,
            automations: Automations::default(),
            asks: 1,
        };
        assert_eq!(
            asks(&[listed], 3),
            HashSet::from([("pip".to_string(), n, "Allow it?".to_string())])
        );
    }

    #[test]
    fn a_precheck_goes_on_only_when_it_exits_0() {
        let dir = std::env::temp_dir();
        assert_eq!(precheck("exit 0", &dir, "pip"), None);
        assert_eq!(
            precheck("exit 3", &dir, "pip"),
            Some(Reason::PrecheckSaidNo(Some(3)))
        );
    }
}
