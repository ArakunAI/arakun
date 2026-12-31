//! Groups of bots in the window (`core/src/bots/group.rs`): sends the work a
//! leader gives to its members, takes back what they say, and shows the group
//! as one row, with what each bot does under it.

use std::path::Path;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use super::Shell;
use super::bot_loader::{dots, step_of};
use super::bot_look::avatar;
use super::bot_panel::{panel_row, part, part_head, small_note};
use super::bots::{Glance, Listed, Row};
use crate::agent::Thread;
use crate::bots::automation::State as RunState;
use crate::bots::folder::Entry;
use crate::bots::group::{self, Group, Groups, State, Task};
use crate::bots::held::Held;
use crate::bots::item::{By, Link, LinkKind};
use crate::bots::{Bot, aside, store};
use crate::island::{fmt_elapsed, one_line};
use crate::model::{self, Status, unix_now};
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _, icon};

/// A member's session still quiet this long after it was sent work lost it.
const SETTLE_SECS: u64 = 60;

/// The links of an item to the session `id` that `who` works in.
fn session_link(id: &str, who: &str, title: &str) -> Link {
    Link {
        kind: LinkKind::Session,
        target: id.to_string(),
        title: Some(format!("{who}: {title}")),
    }
}

/// What a member does now, or did last.
fn latest_task<'a>(g: &'a Group, member: &str) -> Option<&'a Task> {
    let own = g.tasks.iter().filter(|t| t.member == member);
    own.max_by_key(|t| (t.state == State::Working, t.state.is_active(), t.at, t.id))
}

impl Shell {
    pub(super) fn listed_bot(&self, id: &str) -> Option<&Listed> {
        self.bots.iter().find(|l| l.bot.id == id)
    }

    pub(super) fn bot_name(&self, id: &str) -> String {
        let bot = self.listed_bot(id);
        bot.map_or_else(|| id.to_string(), |l| l.bot.name.clone())
    }

    /// Changes the groups on disk and shows the change at once.
    pub(super) fn edit_groups<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Groups) -> Result<R, String>,
    ) -> Result<R, String> {
        let (out, now) = store::groups(&store::root())
            .edit(|all| {
                let out = f(all);
                (out.is_ok(), (out, all.clone()))
            })
            .map_err(|e| t!("bots-group-not-saved", why = e.to_string()).to_string())?;
        if out.is_ok() {
            self.groups = now;
            cx.notify();
        }
        out
    }

    pub(super) fn edit_group(
        &mut self,
        id: u32,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Group),
    ) {
        let done = self.edit_groups(cx, |all| {
            f(all.get_mut(id).ok_or_else(String::new)?);
            Ok(())
        });
        if let Err(e) = done {
            eprintln!("arakun: could not change group {id}: {e}");
        }
    }

    /// The person made or changed a group: its leader's open chat is told,
    /// since it read what it leads when it started.
    pub(super) fn group_changed(
        &mut self,
        id: u32,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.groups.list.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let bots: Vec<Bot> = self.bots.iter().map(|l| l.bot.clone()).collect();
        if let Some(home) = self.home_chat_live(&g.leader) {
            home.update(cx, |t, _| t.add_note(g.changed_note(&bots)));
        }
        if new && let Some(l) = self.listed_bot(&g.leader) {
            let bot = l.bot.clone();
            let _ = self.open_home_chat(&bot, false, "", window, cx);
        }
    }

    /// Sends what the leaders gave, stops what was asked to stop, and tells
    /// each leader what came back. A look every few seconds.
    pub(super) fn run_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for g in self.groups.list.clone() {
            let Some(leader) = self.listed_bot(&g.leader).map(|l| l.bot.clone()) else {
                continue;
            };
            self.note_request(&leader.id, cx);
            for t in g.tasks.iter().filter(|t| t.state == State::Working) {
                self.settle_task(&g, t, cx);
            }
            for t in g.to_send() {
                self.send_task(&g, t, &leader, window, cx);
            }
            self.tell_leader(g.id, &leader, window, cx);
        }
        self.sync_talks(cx);
    }

    /// Writes down what the leader `bot` is on, so its commands know when the
    /// person asked for it and on which item.
    pub(super) fn note_request(&mut self, bot: &str, cx: &mut Context<Self>) {
        let Some(g) = self.groups.led_by(bot).map(|g| (g.id, g.request)) else {
            return;
        };
        let Some(home) = self.home_chat_live(bot) else {
            return;
        };
        let now = group::request(home.read(cx).entries());
        // A chat opened anew may not have its entries yet.
        let same = (now.at, now.item) == (g.1.at, g.1.item);
        if !same && now.at >= g.1.at {
            self.edit_group(g.0, cx, |g| g.asked(now));
        }
    }

    /// Ends a task that was stopped, or whose session is gone or went quiet
    /// without an end, as after a restart.
    fn settle_task(&mut self, g: &Group, t: &Task, cx: &mut Context<Self>) {
        let dir = store::dir(&store::root(), &t.member);
        let (Some(session), now) = (t.session.as_deref(), unix_now()) else {
            return;
        };
        let (state, why) = if t.cancel {
            (State::Stopped, String::new())
        } else {
            match self.bot_chat_busy(&dir, session, cx) {
                None => (State::Failed, t!("bots-group-lost").to_string()),
                Some(false) if now.saturating_sub(t.at) > SETTLE_SECS => {
                    (State::Failed, t!("bots-group-cut").to_string())
                }
                Some(_) => return,
            }
        };
        self.edit_group(g.id, cx, |g| {
            g.ended(t.id, state, &why, now);
        });
        // Written down first: the turn's own end then finds it over.
        if t.cancel
            && let Some(thread) = self.live_session(&dir, session)
        {
            thread.update(cx, |t, cx| t.cancel(cx));
        }
    }

    pub(super) fn live_session(&self, dir: &Path, id: &str) -> Option<gpui::Entity<Thread>> {
        let env = self.find_env(dir)?;
        let live = env.sessions[env.session_index(id)?].live.as_ref()?;
        Some(live.thread.clone())
    }

    fn send_task(
        &mut self,
        g: &Group,
        t: &Task,
        leader: &Bot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(member) = self.listed_bot(&t.member).map(|l| l.bot.clone()) else {
            return;
        };
        let dir = store::dir(&store::root(), &member.id);
        let there = t.session.clone().filter(|id| {
            self.find_env(&dir)
                .is_some_and(|e| e.session_index(id).is_some())
        });
        let sent = match &there {
            Some(id) => {
                let prompt = g.task_prompt(t, &leader.name);
                self.send_to_session(&dir, id, prompt, window, cx)
                    .then(|| id.clone())
            }
            None => {
                // Its first session may have been deleted: this one starts over.
                let fresh = Task {
                    session: None,
                    ..t.clone()
                };
                let prompt = g.task_prompt(&fresh, &leader.name);
                self.send_to_bot(&member, Some(&t.title), prompt, window, cx)
            }
        };
        let now = unix_now();
        self.edit_group(g.id, cx, |g| match &sent {
            Some(session) => g.sent(t.id, session, now),
            None => {
                g.ended(t.id, State::Failed, &t!("bots-group-not-started"), now);
            }
        });
        if let (Some(n), Some(session)) = (t.item, sent) {
            let link = session_link(&session, &member.name, &t.title);
            self.edit_bot_items(&leader.id, cx, |its, now| {
                its.link(n, link, By::Arakun, now)?;
                its.started(n, now)
            });
        }
    }

    /// A free leader hears what its members brought back.
    fn tell_leader(&mut self, id: u32, leader: &Bot, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.groups.list.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let back = g.to_tell();
        let dir = store::dir(&store::root(), &leader.id);
        if back.is_empty() || self.bot_home_busy(leader, &dir, cx) {
            return;
        }
        let item = back[0].item.filter(|_| !back[0].chat);
        let title = item.and_then(|n| Some(self.bot_item(&leader.id, n)?.title.clone()));
        let prompt = g.told_prompt(&back, title.as_deref(), &|id| self.bot_name(id));
        let ids: Vec<u32> = back.iter().map(|t| t.id).collect();
        self.edit_group(id, cx, |g| g.told(&ids));
        self.send_to_bot(leader, None, prompt, window, cx);
    }

    /// The turn in session `id` ended as `end`: the end of a member's task,
    /// or the person stopped the leader, and then those it gave work to.
    pub(super) fn group_turn_ended(
        &mut self,
        bot: &str,
        id: &str,
        t: &Thread,
        end: RunState,
    ) -> Option<GroupEnd> {
        if let Some((g, task)) = self
            .groups
            .task_of(id)
            .filter(|(_, task)| task.session.as_deref() == Some(id))
        {
            let (state, reply) = match end {
                RunState::Done => (
                    State::Done,
                    super::island::last_text(t.entries())
                        .unwrap_or_default()
                        .to_string(),
                ),
                RunState::Canceled => (State::Stopped, String::new()),
                _ => (State::Failed, super::sessions::error_text(t)),
            };
            return Some(GroupEnd::Task(g.id, task.id, state, reply));
        }
        // One sent now stops the turn too, and the bot goes on.
        let stopped = end == RunState::Canceled
            && !t.is_busy()
            && (t.queued().is_empty() || t.queue_paused());
        let g = self.groups.led_by(bot).filter(|_| stopped)?;
        let item = aside::last(t.entries()).map(|a| a.item);
        Some(GroupEnd::Stop(g.id, item))
    }

    pub(super) fn apply_group_end(&mut self, end: GroupEnd, cx: &mut Context<Self>) {
        let now = unix_now();
        match end {
            GroupEnd::Task(g, task, state, reply) => self.edit_group(g, cx, |g| {
                g.ended(task, state, &reply, now);
            }),
            GroupEnd::Stop(g, item) => self.stop_group_work(g, item, cx),
        }
        self.sync_talks(cx);
    }

    /// The person said yes or no to what a session of a group wanted to do:
    /// its thread says so.
    pub(super) fn group_heard(&mut self, held: &Held, yes: bool, cx: &mut Context<Self>) {
        let Some(session) = held.session.as_deref() else {
            return;
        };
        let Some(id) = self.groups.task_of(session).map(|(g, _)| g.id) else {
            return;
        };
        let what = held.asks();
        let what = what.trim_matches(['?', '¿']).to_string();
        self.edit_group(id, cx, |g| {
            g.decided(session, yes, &what, unix_now());
        });
        self.sync_talks(cx);
    }

    /// Stops what group `id` does for `item`, or for no item.
    fn stop_group_work(&mut self, id: u32, item: Option<u32>, cx: &mut Context<Self>) {
        let mut groups = self.groups.list.iter();
        let some = groups.any(|g| g.id == id && !g.stops_with(item).is_empty());
        if some {
            self.edit_group(id, cx, |g| {
                for t in g.stops_with(item) {
                    let _ = g.stop(t, By::Person, unix_now());
                }
            });
        }
    }

    /// Stops what the group `bot` leads does for its item `n`.
    pub(super) fn stop_item_work(&mut self, bot: &str, n: u32, cx: &mut Context<Self>) {
        if let Some(g) = self.groups.led_by(bot).map(|g| g.id) {
            self.stop_group_work(g, Some(n), cx);
        }
    }

    /// Whether session `id` does work for a group: its leader is told, not
    /// the person.
    pub(super) fn is_group_work(&self, id: &str) -> bool {
        self.groups.task_of(id).is_some()
    }

    /// Whether the group `bot` leads still works on something: its own turn
    /// ending is not the end.
    pub(super) fn group_still_works(&self, bot: &str) -> bool {
        self.groups
            .led_by(bot)
            .is_some_and(|g| g.active().next().is_some())
    }

    /// Session `id`, started by `opener`, helps with that one's task: what it
    /// pushes asks in the leader's queue too.
    pub(super) fn mark_group_worker(&mut self, id: &str, opener: &str, cx: &mut Context<Self>) {
        let Some((g, t)) = self
            .groups
            .task_of(opener)
            .map(|(g, t)| (g.clone(), t.clone()))
        else {
            return;
        };
        self.edit_group(g.id, cx, |g| {
            if let Some(t) = g.tasks.iter_mut().find(|x| x.id == t.id) {
                t.workers.push(id.to_string());
            }
        });
        if let Some(n) = t.item {
            let link = session_link(id, &self.bot_name(&t.member), &t.title);
            self.edit_bot_items(&g.leader, cx, |its, now| its.link(n, link, By::Arakun, now));
        }
    }

    // ---- what the person sees ----

    /// The group's row in the sidebar: a folder with its bots in it. Closed,
    /// it says what the leader's would, or who works when nothing waits on
    /// the person; open, the rows in it do.
    pub(super) fn render_group_row(
        &self,
        i: usize,
        g: &Group,
        leader: &Listed,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let glance = if open {
            Glance {
                line: SharedString::default(),
                state: SharedString::default(),
                dot: None,
                at: None,
            }
        } else {
            self.group_glance(g, leader, cx)
        };
        let id = g.id;
        let joins = self.joins_on_drop(id, cx);
        let glance = if joins {
            Glance {
                line: t!("bots-group-drop", group = g.name.as_str()),
                ..glance
            }
        } else {
            glance
        };
        let fold = ui::icon_button(
            ("group-fold", i),
            if open {
                "arrow-down01"
            } else {
                "arrow-right01"
            },
            12.,
            if open {
                t!("bots-group-fold")
            } else {
                t!("bots-group-unfold")
            },
        )
        .aria_expanded(open)
        .map(ui::focusable)
        // action: none, folds a row of this list.
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.group_open.insert(id, !open);
            cx.notify();
        }));
        let row = Row {
            id: ("group-row", i),
            entry: Entry::Group(id),
            name: g.name.clone(),
            mark: None,
            face: self.row_face(&Entry::Group(id)).draw(),
            selected: !open && g.bots().any(|id| self.is_bot_in_front(id)),
            glance,
            end: Some(fold.into_any_element()),
        };
        self.render_row(&leader.bot, row, cx)
    }

    /// How the group is doing: as its leader, else who works in it when
    /// nothing waits on the person.
    fn group_glance(&self, g: &Group, leader: &Listed, cx: &Context<Self>) -> Glance {
        let mut glance = self.glance_of(leader, cx);
        let working: Vec<&Task> = g.active().filter(|t| t.state == State::Working).collect();
        let quiet = !matches!(
            glance.dot,
            Some(Status::NeedsInput | Status::Working | Status::Error)
        );
        let asks = working.iter().find(|t| {
            let dir = store::dir(&store::root(), &t.member);
            let id = t.session.as_deref().unwrap_or_default();
            self.find_env(&dir)
                .and_then(|e| Some(e.sessions[e.session_index(id)?].status))
                == Some(Status::NeedsInput)
        });
        if let Some(t) = asks {
            glance.dot = Some(Status::NeedsInput);
            glance.line = t!("bots-row-asks", what = self.bot_name(&t.member));
        } else if quiet && !working.is_empty() {
            glance.dot = Some(Status::Working);
            glance.state = t!("bots-state-working");
            let names: Vec<String> = working.iter().map(|t| self.bot_name(&t.member)).collect();
            glance.line = t!("bots-group-working", names = names.join(", "));
        }
        glance
    }

    /// How `listed` is doing in its row: in a group, by the work it has there.
    pub(super) fn glance_at(&self, listed: &Listed, cx: &Context<Self>) -> Glance {
        let id = &listed.bot.id;
        let Some(g) = self.groups.of(id) else {
            return self.glance_of(listed, cx);
        };
        if g.leader == *id {
            return self.group_glance(g, listed, cx);
        }
        let mut glance = self.glance_of(listed, cx);
        if !listed.bot.active || matches!(glance.dot, Some(Status::NeedsInput | Status::Error)) {
            return glance;
        }
        let Some(t) = latest_task(g, id) else {
            return glance;
        };
        glance.line = match t.state {
            State::Waiting => t!("bots-group-task-waiting", what = t.title.as_str()),
            _ if self.held_for(g, t).is_some() => t!("bots-group-row-held"),
            State::Working => t.title.clone().into(),
            State::Asks => t!("bots-group-row-asked", bot = self.bot_name(&g.leader)),
            State::Done => t!("bots-group-task-done", what = t.title.as_str()),
            State::Failed => t!("bots-row-failed", what = t.title.as_str()),
            State::Stopped => t!("bots-group-task-stopped", what = t.title.as_str()),
        };
        glance
    }

    /// The item of the leader's that asks the person about what `t` wants to
    /// push or merge.
    pub(super) fn held_for(&self, g: &Group, t: &Task) -> Option<(u32, &Held)> {
        self.listed_bot(&g.leader)?
            .items
            .items
            .iter()
            .find_map(|i| {
                let held = i.question.as_ref()?.held.as_deref()?;
                let ours = held.session.as_deref().is_some_and(|s| t.is_done_by(s));
                (ours && i.status == crate::bots::Status::WaitingOnYou).then_some((i.number, held))
            })
    }

    /// Whether the group's bots show under its row: as the person left it,
    /// else while one of them is on screen.
    pub(super) fn group_is_open(&self, g: &Group) -> bool {
        self.group_open
            .get(&g.id)
            .copied()
            .unwrap_or_else(|| self.bot_on_screen().is_some_and(|l| g.has(&l.bot.id)))
    }

    /// The group in its leader's queue: each member, and what it does now.
    pub(super) fn render_group_part(
        &self,
        leader: &Bot,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let g = self.groups.led_by(&leader.id)?;
        let id = g.id;
        let gear = ui::icon_button(
            "group-settings",
            "settings01",
            12.,
            t!("bots-group-settings"),
        )
        .map(ui::focusable)
        // action: none, the same as `arakun bot group set`.
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_group_form(Some(id), window, cx);
        }));
        let mut col = part().child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(part_head(g.name.clone().into(), g.members.len())),
                )
                .child(gear),
        );
        for m in &g.members {
            let Some(l) = self.listed_bot(m) else {
                continue;
            };
            col = col.child(match latest_task(g, m) {
                Some(t) => self.render_task(g, t, Some(l), cx),
                None => self.render_idle_member(l, cx),
            });
        }
        Some(col.into_any_element())
    }

    fn render_idle_member(&self, l: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let act = crate::actions::Act::OpenBot(l.bot.id.clone());
        let line = if l.bot.active {
            t!("bots-group-idle")
        } else {
            t!("bots-row-off")
        };
        panel_row(
            SharedString::from(format!("group-member-{}", l.bot.id)),
            avatar(&l.bot.picture, 18.),
            l.bot.name.clone().into(),
            None,
            Some(line),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            let person = crate::actions::Caller::Person;
            let _ = this.run_action(act.clone(), person, None, window, cx);
        }))
        .into_any_element()
    }

    /// A task: whose it is, what it is and how it stands. A click opens the
    /// session that does it.
    fn render_task(
        &self,
        g: &Group,
        t: &Task,
        member: Option<&Listed>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = store::dir(&store::root(), &t.member);
        let live = t
            .session
            .as_deref()
            .and_then(|id| self.live_session(&dir, id));
        let thread = live.as_ref().map(|l| l.read(cx));
        let step = thread.and_then(|t| step_of(t.entries()));
        let elapsed = thread
            .and_then(Thread::turn_elapsed)
            .or_else(|| Some(Duration::from_secs(unix_now().saturating_sub(t.at))));
        let works = t.state == State::Working;
        let line: SharedString = match t.state {
            State::Waiting => t!("bots-group-task-waiting", what = t.title.as_str()),
            _ if self.held_for(g, t).is_some() => t!("bots-group-row-held"),
            State::Working => match step {
                Some(step) => format!("{} · {step}", t.title).into(),
                None => t.title.clone().into(),
            },
            State::Asks => t!("bots-group-task-asks", what = t.title.as_str()),
            State::Done => t!("bots-group-task-done", what = t.title.as_str()),
            State::Failed => t!(
                "bots-group-task-failed",
                what = t.title.as_str(),
                why = one_line(&t.reply)
            ),
            State::Stopped => t!("bots-group-task-stopped", what = t.title.as_str()),
        };
        let who = member.map_or_else(|| t.member.clone(), |l| l.bot.name.clone());
        let lead = match member {
            Some(l) => avatar(&l.bot.picture, 18.),
            None => icon("bot", 14.).into_any_element(),
        };
        let when = if works {
            elapsed.map(|e| fmt_elapsed(e).into())
        } else {
            Some(model::age(t.at))
        };
        let open = t
            .session
            .clone()
            .map(|id| crate::actions::Act::OpenSession {
                env: dir,
                id: id.into(),
            });
        let (gid, tid) = (g.id, t.id);
        div()
            .flex()
            .items_center()
            .gap(ui::sp(4.))
            .child(
                panel_row(
                    SharedString::from(format!("group-task-{gid}-{tid}")),
                    lead,
                    who.into(),
                    when,
                    Some(line),
                )
                .flex_1()
                .min_w_0()
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(act) = open.clone() {
                        let person = crate::actions::Caller::Person;
                        let _ = this.run_action(act, person, None, window, cx);
                    }
                })),
            )
            .when(works, |d| d.child(dots(theme::working())))
            .when(t.state.is_active(), |d| {
                d.child(
                    ui::icon_button(
                        SharedString::from(format!("group-stop-{gid}-{tid}")),
                        "square",
                        12.,
                        t!("bots-group-stop"),
                    )
                    .map(ui::focusable)
                    // action: none, the same as `arakun bot group stop`.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_group(gid, cx, |g| {
                            let _ = g.stop(tid, By::Person, unix_now());
                        });
                    })),
                )
            })
            .into_any_element()
    }

    /// In a bot's panel, under its name: the group it is in.
    pub(super) fn render_group_of(&self, bot: &Bot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let g = self.groups.of(&bot.id)?;
        if g.leader == bot.id {
            let line = t!("bots-group-leads-it", group = g.name.as_str());
            return Some(
                small_note(line, theme::text_subtle())
                    .truncate()
                    .into_any_element(),
            );
        }
        let leader = self.bot_name(&g.leader);
        let line = t!("bots-group-led-by", group = g.name.as_str(), bot = leader);
        let act = crate::actions::Act::OpenBot(g.leader.clone());
        Some(
            div()
                .id("bot-group-of")
                .map(|d| ui::labelled(d, gpui::Role::Link, line.clone()))
                .map(ui::focusable)
                .cursor_pointer()
                .truncate()
                .ty(Type::Caption)
                .text_color(theme::link())
                .hover(|d| d.underline())
                .child(line)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let person = crate::actions::Caller::Person;
                    let _ = this.run_action(act.clone(), person, None, window, cx);
                }))
                .into_any_element(),
        )
    }
}

/// What the end of a turn means for a group.
pub(super) enum GroupEnd {
    Task(u32, u32, State, String),
    /// The leader was stopped: its group, and the item it was on.
    Stop(u32, Option<u32>),
}
