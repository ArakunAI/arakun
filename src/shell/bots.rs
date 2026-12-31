//! A bot's chats in the window (`core/src/bots`). A bot's folder is a space
//! project named after the bot, so its chats are sessions like any other:
//! tabs, the sidebar, the Inbox and the phone need nothing new for them, and
//! an Arakun without bots shows the folder as a plain space. The sidebar's
//! Bots section (plan step 3) lists these projects apart.

use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use super::bot_folders::{DraggedRow, nested};
use super::bot_look::avatar;
use super::{ContextMenu, MenuTarget, Shell, bot_form, bot_runs};
use crate::agent::{AgentKind, Setting};
use crate::bots::automation::State;
use crate::bots::autonomy::{Act, Level};
use crate::bots::folder::{Entry, Folders, To};
use crate::bots::group::Groups;
use crate::bots::{Bot, gate, session, store};
use crate::control::Reply;
use crate::model::{self, Project, Status, unix_now};
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _};

/// How many times a bot's folder is tried while its agent goes away.
const DELETE_TRIES: usize = 20;

/// A bot as the Bots section shows it.
#[derive(Clone, PartialEq)]
pub(super) struct Listed {
    pub bot: Bot,
    pub items: crate::bots::Items,
    pub automations: crate::bots::Automations,
    /// Its open items that wait on the person.
    pub asks: usize,
}

impl Listed {
    pub fn count_asks(&self) -> usize {
        self.items
            .items
            .iter()
            .filter(|i| i.status == crate::bots::Status::WaitingOnYou)
            .count()
    }
}

/// Every bot with its items, read from the disk.
fn read_bots() -> Vec<Listed> {
    let root = store::root();
    store::list(&root)
        .into_iter()
        .map(|bot| {
            let items = store::items(&root, &bot.id).load();
            let automations = store::automations(&root, &bot.id).load();
            let mut listed = Listed {
                bot,
                items,
                automations,
                asks: 0,
            };
            listed.asks = listed.count_asks();
            listed
        })
        .collect()
}

/// The bots, their groups and how the list is arranged; nothing while bots
/// are off.
fn read_all() -> (Vec<Listed>, Groups, Folders) {
    if !crate::settings::bots() {
        return Default::default();
    }
    let root = store::root();
    let groups = store::groups(&root).load();
    (read_bots(), groups, store::folders(&root).load())
}

/// What a session of a bot is on, as the bot's row needs it.
struct Doing {
    status: Status,
    about: SharedString,
    updated: u64,
}

/// How a bot is doing, on its row.
#[derive(Debug, PartialEq)]
pub(super) struct Glance {
    pub dot: Option<Status>,
    /// The dot in words, for a screen reader.
    pub state: SharedString,
    pub line: SharedString,
    pub at: Option<u64>,
}

/// What needs the person wins over what it does, and that over what failed:
/// one line has room for one thing.
fn glance(l: &Listed, sessions: &[Doing], answers: Option<&str>) -> Glance {
    // The person just wrote there, so for a moment it wins over the rest.
    if let Some(title) = answers {
        return Glance {
            dot: Some(Status::Working),
            state: t!("bots-state-working"),
            line: t!("bots-row-answering", title = title),
            at: None,
        };
    }
    let latest = |status: Option<Status>| {
        sessions
            .iter()
            .filter(|s| status.is_none_or(|want| s.status == want))
            .max_by_key(|s| s.updated)
    };
    let asks = |about: &str, at: u64| Glance {
        dot: Some(Status::NeedsInput),
        state: t!("bots-state-needs-you"),
        line: t!("bots-row-asks", what = about),
        at: Some(at),
    };
    let item = l
        .items
        .items
        .iter()
        .filter(|i| i.status == crate::bots::Status::WaitingOnYou)
        .max_by_key(|i| (i.asked_at(), i.number));
    if let Some(i) = item {
        return asks(&i.title, i.touched);
    }
    if let Some(s) = latest(Some(Status::NeedsInput)) {
        return asks(&s.about, s.updated);
    }
    if let Some(s) = latest(Some(Status::Working)) {
        let item = l
            .items
            .items
            .iter()
            .filter(|i| i.status == crate::bots::Status::Working)
            .max_by_key(|i| i.touched);
        // A session is called like its bot until it has a subject.
        let line = match item {
            Some(i) => i.title.clone().into(),
            None if s.about.is_empty() || s.about == l.bot.name => t!("bots-row-working"),
            None => s.about.clone(),
        };
        return Glance {
            dot: Some(Status::Working),
            state: t!("bots-state-working"),
            line,
            at: Some(s.updated),
        };
    }
    let failed = |about: &str, at: u64| Glance {
        dot: Some(Status::Error),
        state: SharedString::default(),
        line: t!("bots-row-failed", what = about),
        at: Some(at),
    };
    if let Some((a, r)) = l.automations.unseen_failure().filter(|_| l.bot.active) {
        return failed(&a.name, r.ended.unwrap_or(r.started));
    }
    if let Some(s) = latest(Some(Status::Error)) {
        return failed(&s.about, s.updated);
    }
    let quiet = |line: SharedString, at: Option<u64>| Glance {
        dot: None,
        state: SharedString::default(),
        line,
        at,
    };
    if !l.bot.active {
        return quiet(t!("bots-row-off"), None);
    }
    match latest(None) {
        Some(s) if !s.about.is_empty() => quiet(s.about.clone(), Some(s.updated)),
        None if !l.bot.greeted => quiet(t!("bots-row-new"), None),
        _ => {
            let first = l.bot.identity.lines().next().unwrap_or_default();
            quiet(first.to_string().into(), None)
        }
    }
}

/// A row of the list: a bot, or a group.
pub(super) struct Row {
    pub id: (&'static str, usize),
    /// Whose menu it has, and what moves when it is dragged.
    pub entry: Entry,
    pub name: String,
    /// Beside the name.
    pub mark: Option<SharedString>,
    pub face: AnyElement,
    pub selected: bool,
    pub glance: Glance,
    /// After all of it.
    pub end: Option<AnyElement>,
}

/// The small mark of the bot that leads its group.
pub(super) fn leads_mark(label: SharedString) -> gpui::Div {
    div()
        .flex_none()
        .px(ui::sp(6.))
        .rounded(ui::rad(6.))
        .border_1()
        .border_color(theme::border())
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(label)
}

/// Gives each bot's project its bot's name: its folder is named by the id.
pub(super) fn name_projects(projects: &mut [Project]) {
    let root = store::root();
    for p in projects {
        if let Some(bot) = session::bot_at(&root, &p.path) {
            p.name = bot.name.into();
        }
    }
}

/// The model and reasoning `bot` names for `agent`; none once the agent no
/// longer offers that model, and then the bot goes on with its default.
fn own_model(bot: &Bot, agent: AgentKind) -> Vec<(Setting, String)> {
    let offered = |m: &String| crate::model_default::offered(agent, m);
    if agent.id() != bot.agent.kind || !bot.agent.model.as_ref().is_none_or(offered) {
        return Vec::new();
    }
    bot_form::picks(&bot.agent)
}

/// What a chat that is there already goes to when the bot's agent settings
/// change: what it names, or the agent's default where it names nothing.
fn changed_to(bot: &Bot, agent: AgentKind) -> Vec<(Setting, String)> {
    let mut picks = own_model(bot, agent);
    if let Some(default) = crate::model_default::usable(agent) {
        crate::model_default::fill(&mut picks, &default);
    }
    for s in [Setting::Model, Setting::Effort] {
        if !picks.iter().any(|(p, _)| *p == s)
            && let Some((now, _)) = crate::model_default::choices(agent, &picks, s)
            && !now.is_empty()
        {
            picks.push((s, now));
        }
    }
    // The model first: the levels depend on it.
    picks.sort_by_key(|(s, _)| *s != Setting::Model);
    picks
}

/// The settings a chat of `bot` on `agent` starts with.
fn settings(bot: &Bot, agent: AgentKind) -> Vec<(Setting, String)> {
    let mut out = Vec::new();
    // Its model and effort are for the agent it names; a chat started on
    // another agent keeps that agent's own.
    out.extend(own_model(bot, agent));
    if agent == AgentKind::Claude {
        out.push((Setting::Mode, session::CLAUDE_CHAT_MODE.to_string()));
    }
    out
}

/// Whether `bot` may start a worker on `model`; else what it is told.
pub(super) fn may_start_worker(bot: &Bot, model: &str) -> Result<(), String> {
    if bot.autonomy.code == Level::Never {
        return Err(gate::refused(bot, &[Act::Code]));
    }
    if model.starts_with(crate::agent::workers_ai::CLI_PREFIX) {
        return Err(t!("bots-gate-workers-ai").to_string());
    }
    Ok(())
}

/// Whether a worker of `bot` edits without asking the person each time.
pub(super) fn edits_alone(bot: &Bot) -> bool {
    bot.autonomy.code == Level::Alone
}

/// What a worker runs on when the bot named no model: its own agent, model
/// and reasoning, not whatever `arakun agent start` starts with nothing said.
pub(super) fn worker_on(bot: &Bot, asked: &str) -> Option<(AgentKind, Vec<(Setting, String)>)> {
    let agent = AgentKind::from_id(&bot.agent.kind);
    let own = asked.is_empty() || (asked == "claude/" && agent == AgentKind::Claude);
    own.then(|| (agent, own_model(bot, agent)))
}

/// The prompt and Claude's mode for a worker of `bot`, from what the bot
/// asked for. One the person has to approve asks before each edit, whatever
/// mode the bot picked; planning edits nothing.
pub(super) fn as_worker(bot: &Bot, prompt: &str, mode: &str) -> (String, String) {
    let held = session::claude_worker_mode(&bot.autonomy);
    let mode = match mode {
        "" => held,
        "plan" => mode,
        _ if bot.autonomy.code == Level::Ask => held,
        _ => mode,
    };
    (
        format!("{prompt}\n\n{}", session::worker_note(bot)),
        mode.to_string(),
    )
}

/// Puts the chat in `thread` on what `bot` works with now, unless it runs on
/// another agent.
fn tune(thread: &gpui::Entity<crate::agent::Thread>, bot: &Bot, cx: &mut gpui::Context<Shell>) {
    let agent = AgentKind::from_id(&bot.agent.kind);
    if thread.read(cx).kind() != agent {
        return;
    }
    thread.update(cx, |t, cx| {
        for (s, value) in changed_to(bot, agent) {
            t.set_setting(s, &value, cx);
        }
    });
}

/// Adds to `picks` each of `wanted` the person has not picked.
fn fill_picks(picks: &mut Vec<(Setting, String)>, wanted: Vec<(Setting, String)>) {
    for (s, v) in wanted {
        if !picks.iter().any(|(p, _)| *p == s) {
            picks.push((s, v));
        }
    }
}

impl Shell {
    /// Reads the bots again every few seconds, so one made with `arakun bot
    /// create` shows without a restart, and starts what their automations
    /// have due.
    pub(super) fn watch_bots(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_spawn(async {
                store::keep_in_use(&store::root());
                bot_runs::strand_runs();
            })
            .await;
            loop {
                let (bots, groups, folders) = cx.background_spawn(async { read_all() }).await;
                let Ok(()) = this.update_in(cx, |this, window, cx| {
                    if this.bots != bots {
                        this.bots = bots;
                        cx.notify();
                    }
                    if this.groups != groups {
                        this.groups = groups;
                        cx.notify();
                    }
                    if this.folders != folders {
                        this.folders = folders;
                        cx.notify();
                    }
                    this.see_bot_failures(cx);
                    this.tell_bot_asks(window, cx);
                    this.run_bot_automations(window, cx);
                    this.run_groups(window, cx);
                }) else {
                    break;
                };
                cx.background_executor().timer(bot_runs::TICK).await;
            }
        })
        .detach();
    }

    /// The bot whose Home Chat is session `id` of `env`.
    pub(super) fn home_chat_of(&self, env: &Path, id: &str) -> Option<&Bot> {
        let root = store::root();
        self.bots
            .iter()
            .map(|l| &l.bot)
            .find(|b| b.home_chat.as_deref() == Some(id) && store::dir(&root, &b.id) == env)
    }

    /// Reads the bots again now, after the window changed one.
    pub(super) fn bots_changed(&mut self, cx: &mut Context<Self>) {
        (self.bots, self.groups, self.folders) = read_all();
        cx.notify();
    }

    /// Settings › Bots turned. Off with some at work, it asks first: until the
    /// answer they stay on.
    pub(super) fn bots_switched(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::settings::bots() {
            self.bots_changed(cx);
            return;
        }
        let working: Vec<String> = self
            .bots
            .iter()
            .filter(|l| self.bot_works(&l.bot.id))
            .map(|l| l.bot.name.clone())
            .collect();
        if working.is_empty() {
            self.stop_bots(window, cx);
            return;
        }
        let _ = crate::settings::set_bots(true);
        let names = super::bot_talk::names(&working).to_string();
        let then = |this: &mut Self, yes, window: &mut Window, cx: &mut Context<Self>| {
            if yes {
                let _ = crate::settings::set_bots(false);
                this.stop_bots(window, cx);
            }
            crate::settings_view::start_on_setting(crate::settings_registry::Id::Bots);
            this.open_settings(window, cx);
        };
        self.ask(
            t!("bots-off-title"),
            t!("bots-off-body", count = working.len(), names = names),
            t!("bots-off-yes"),
            false,
            then,
            window,
            cx,
        );
    }

    /// Whether a chat or a worker of bot `id` works now.
    fn bot_works(&self, id: &str) -> bool {
        let dir = store::dir(&store::root(), id);
        let envs = self.projects.iter().flat_map(|p| &p.environments);
        envs.flat_map(|e| e.sessions.iter().map(|s| (&e.path, s)))
            .filter(|(env, s)| **env == dir || s.bot.as_deref() == Some(id))
            .any(|(_, s)| s.status == Status::Working)
    }

    /// Ends what the bots do and leaves their spaces, as when Arakun closes:
    /// their chats, tasks and memory stay.
    fn stop_bots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut stopped = Vec::new();
        for p in &mut self.projects {
            let own = super::is_bot_folder(&p.path);
            for s in p.environments.iter_mut().flat_map(|e| &mut e.sessions) {
                if own || s.bot.is_some() {
                    s.status = Status::Idle;
                    stopped.extend(s.live.take());
                }
            }
        }
        for live in stopped {
            live.thread.update(cx, |t, _| t.shutdown());
        }
        for l in &self.bots {
            if l.automations.runs.iter().any(|r| r.state == State::Running) {
                bot_runs::edit(&l.bot.id, |all| (all.cancel_running(unix_now()), ()));
            }
        }
        if self.groups.list.iter().any(|g| g.active().next().is_some()) {
            let done = self.edit_groups(cx, |all| {
                all.list.iter_mut().for_each(|g| g.stop_all(unix_now()));
                Ok(())
            });
            if let Err(e) = done {
                eprintln!("arakun: could not stop what the groups do: {e}");
            }
        }
        self.bots_changed(cx);
        let other = self
            .projects
            .iter()
            .position(|p| !super::is_bot_folder(&p.path));
        if let Some(pi) = other {
            self.strip
                .remove_where(|t| t.env.as_deref().is_some_and(super::is_bot_folder));
            let on_screen = &self.projects[self.active_project].path;
            let pi = if super::is_bot_folder(on_screen) {
                pi
            } else {
                self.active_project
            };
            self.select_project(pi, window, cx);
            self.settle_strip(cx);
        }
        self.save(cx);
        cx.notify();
    }

    /// The bot's settings changed: its folder goes by its name now, and its
    /// next chat starts on its agent.
    pub(super) fn bot_renamed(&mut self, bot: &Bot, cx: &mut Context<Self>) {
        let dir = store::dir(&store::root(), &bot.id);
        if let Some(p) = self.projects.iter_mut().find(|p| p.path == dir) {
            p.name = bot.name.clone().into();
            if let Some(env) = p.environments.first_mut() {
                env.agent = AgentKind::from_id(&bot.agent.kind);
            }
        }
        self.save(cx);
        cx.notify();
    }

    /// Deletes the bot with its queue, automations, memory and chats. The
    /// sessions it started in the person's projects stop and stay, theirs
    /// from now on.
    pub(super) fn delete_bot(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let workers = self
            .projects
            .iter_mut()
            .flat_map(|p| &mut p.environments)
            .flat_map(|e| &mut e.sessions)
            .filter(|s| s.bot.as_deref() == Some(id));
        let mut stopped = Vec::new();
        for s in workers {
            s.bot = None;
            s.status = Status::Idle;
            // Its process is held for a bot that is gone; the next one is not.
            stopped.extend(s.live.take());
        }
        for live in stopped {
            live.thread.update(cx, |t, _| t.shutdown());
        }
        // Its chats first: Windows deletes no folder a process works in.
        if let Some(pi) = self.bot_project(id) {
            self.remove_project(pi, window, cx);
        }
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let mut done = Ok(());
            for _ in 0..DELETE_TRIES {
                let id = id.clone();
                done = cx
                    .background_spawn(async move { store::delete(&store::root(), &id) })
                    .await;
                if done.is_ok() {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                if let Err(why) = done {
                    this.notify(
                        crate::island::AlertKind::Failure,
                        &t!("bots-delete-failed"),
                        &why,
                        None,
                        cx,
                    );
                }
                this.bots_changed(cx);
            });
        })
        .detach();
    }

    /// The index of the bot's folder among the projects, once it was opened.
    fn bot_project(&self, id: &str) -> Option<usize> {
        let dir = store::dir(&store::root(), id);
        self.projects.iter().position(|p| p.path == dir)
    }

    /// `list`, with the Bots section under it once there is a bot.
    pub(super) fn bots_after(&self, list: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        if !crate::settings::bots() {
            return list;
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .mt(ui::sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .pl(ui::sp(8.))
                    .pr(ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(div().flex_1().child(t!("bots-section-title")))
                    .child(
                        ui::icon_button("bots-new", "add01", 14., t!("bots-new-title"))
                            .aria_expanded(matches!(
                                self.menu.as_ref().map(|m| m.target),
                                Some(MenuTarget::NewBot)
                            ))
                            // action: none, a menu; its rows are actions.
                            .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                                this.menu = Some(ContextMenu {
                                    target: MenuTarget::NewBot,
                                    at: ev.position() + gpui::point(px(-8.), px(12.)),
                                });
                                cx.notify();
                            })),
                    ),
            );
        if self.bots.is_empty() {
            section = section.child(
                div()
                    .px(ui::sp(8.))
                    .pb(ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!("bots-section-empty")),
            );
        }
        for row in self.placed_bots() {
            let shown = match &row.entry {
                Entry::Folder(id) => self.folders.get(*id).map(|f| {
                    let rows = if f.open {
                        let rows = row.inside.iter();
                        rows.filter_map(|e| self.render_bot_entry(e, cx)).collect()
                    } else {
                        Vec::new()
                    };
                    self.render_folder(f, &row.inside, rows, cx)
                }),
                entry => self.render_bot_entry(entry, cx),
            };
            section = section.children(shown);
        }
        // Room under the last row to drop one at the end, out of any folder.
        section = section.child(div().h(px(24.))).on_drop(cx.listener(
            |this, d: &DraggedRow, window, cx| {
                this.landed(cx);
                this.drop_row(&d.entry, To::End, window, cx);
            },
        ));
        div()
            .flex()
            .flex_col()
            .child(list)
            .child(section)
            .into_any_element()
    }

    /// A bot with its chats, or a group with its bots.
    fn render_bot_entry(&self, entry: &Entry, cx: &mut Context<Self>) -> Option<AnyElement> {
        let block = div().flex().flex_col().gap(ui::sp(2.));
        let all = || self.bots.iter().enumerate();
        let block = match entry {
            Entry::Bot(id) => {
                let (i, l) = all().find(|(_, l)| l.bot.id == *id)?;
                block.child(self.render_bot(i, l, cx))
            }
            Entry::Group(id) => {
                let g = self.groups.list.iter().find(|g| g.id == *id)?;
                let (i, leader) = all().find(|(_, l)| l.bot.id == g.leader)?;
                let open = self.group_is_open(g);
                let block = block.child(self.render_group_row(i, g, leader, open, cx));
                let mut members = nested();
                for id in g.bots().filter(|_| open) {
                    if let Some((j, m)) = all().find(|(_, l)| l.bot.id == id) {
                        members = members.child(self.render_bot(j, m, cx));
                    }
                }
                block.when(open, |d| d.child(members))
            }
            Entry::Folder(_) => return None,
        };
        let block = match entry {
            Entry::Group(id) => self.drops_on_group(block, *id, cx),
            _ => self.drops_above(block, entry.clone(), cx),
        };
        Some(block.into_any_element())
    }

    /// A bot's row, with its chats under it while its folder is on screen.
    fn render_bot(&self, i: usize, listed: &Listed, cx: &mut Context<Self>) -> gpui::Div {
        let chats = self
            .bot_project(&listed.bot.id)
            .filter(|pi| *pi == self.active_project)
            .map(|pi| self.render_bot_sessions(pi, &listed.bot, cx))
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .child(self.render_bot_row(i, listed, cx))
            .children(chats)
    }

    /// Where a new bot starts from.
    pub(super) fn render_new_bot_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = ui::menu_panel("new-bot-menu", 200.);
        for (id, icon, label, act) in [
            (
                "new-bot-scratch",
                "add01",
                t!("bots-new-title"),
                crate::actions::Act::NewBot,
            ),
            (
                "new-bot-template",
                "dashboard-square01",
                t!("bots-from-template"),
                crate::actions::Act::NewBotFromTemplate,
            ),
        ] {
            panel = panel.child(
                ui::menu_item(id, icon, label, false, true).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.menu = None;
                        let _ = this.run_action(
                            act.clone(),
                            crate::actions::Caller::Person,
                            None,
                            window,
                            cx,
                        );
                    },
                )),
            );
        }
        // One bot alone is no group.
        if self.bots.len() > 1 {
            panel = panel.child(
                ui::menu_item("new-bot-group", "bot", t!("bots-group-new"), false, true)
                    // action: none, the same as `arakun bot group new`.
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.open_group_form(None, window, cx);
                    })),
            );
        }
        if !self.bots.is_empty() {
            panel = panel.child(
                ui::menu_item(
                    "new-bot-folder",
                    "folder-add",
                    t!("bots-folder-new"),
                    false,
                    true,
                )
                // action: none, opens a dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.menu = None;
                    this.open_folder_form(None, None, window, cx);
                })),
            );
        }
        panel.into_any_element()
    }

    /// Every session of `bot`: its chats, and those it started in the
    /// person's projects.
    fn sessions_of(&self, bot: &str) -> Vec<&model::Session> {
        let dir = store::dir(&store::root(), bot);
        self.projects
            .iter()
            .flat_map(|p| {
                let own = p.path == dir;
                p.environments
                    .iter()
                    .flat_map(|e| &e.sessions)
                    .filter(move |s| own || s.bot.as_deref() == Some(bot))
            })
            .filter(|s| !s.settled)
            .collect()
    }

    /// How `listed` is doing, from its queue and its sessions.
    pub(super) fn glance_of(&self, listed: &Listed, cx: &Context<Self>) -> Glance {
        let bot = &listed.bot;
        let doing: Vec<Doing> = self
            .sessions_of(&bot.id)
            .into_iter()
            .map(|s| Doing {
                status: s.attention(),
                about: s.headline.clone().unwrap_or_else(|| s.title.clone()),
                updated: s.updated,
            })
            .collect();
        let answers = self.bot_answers_on(bot, cx);
        glance(listed, &doing, answers.as_deref())
    }

    /// One bot: its picture, its name, and how it is doing without opening it.
    fn render_bot_row(&self, i: usize, listed: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let bot = &listed.bot;
        let leads = self.groups.led_by(&bot.id).is_some();
        let glance = self.glance_at(listed, cx);
        let row = Row {
            id: ("bot-row", i),
            entry: Entry::Bot(bot.id.clone()),
            name: bot.name.clone(),
            mark: leads.then(|| t!("bots-group-leads")),
            face: avatar(&bot.picture, 24.),
            selected: self.is_bot_in_front(&bot.id),
            glance: Glance {
                // Its mark is where the age would go.
                at: glance.at.filter(|_| !leads),
                ..glance
            },
            end: None,
        };
        self.render_row(bot, row, cx)
    }

    /// Whether the open space is the bot's.
    pub(super) fn is_bot_in_front(&self, id: &str) -> bool {
        self.bot_project(id) == Some(self.active_project)
    }

    /// A row that opens `bot`, or the group it leads.
    pub(super) fn render_row(&self, bot: &Bot, row: Row, cx: &mut Context<Self>) -> AnyElement {
        let Row {
            id: row,
            entry,
            name,
            mark,
            face,
            selected,
            glance: g,
            end,
        } = row;
        let says = [
            name.as_str(),
            mark.as_deref().unwrap_or_default(),
            g.state.as_ref(),
            g.line.as_ref(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        let joins = matches!(&entry, Entry::Group(id) if self.joins_on_drop(*id, cx));
        let color = match g.dot {
            _ if joins => theme::accent(),
            Some(Status::NeedsInput) => theme::needs_you(),
            Some(Status::Error) => theme::error().into(),
            _ => theme::text_subtle(),
        };
        let id = bot.id.clone();
        let hover = SharedString::from(format!("{}-{}", row.0, row.1));
        let row = div()
            .id(row)
            .group(hover.clone())
            .map(|d| ui::labelled(d, gpui::Role::Button, says))
            .aria_selected(selected)
            .map(ui::focusable)
            .flex()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selection_strong()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::fill_hover())))
            .child(
                div()
                    .flex_none()
                    .when(!bot.active, |d| d.opacity(0.5))
                    .child(face),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if bot.active {
                                        theme::content()
                                    } else {
                                        theme::text_faint()
                                    })
                                    .child(name),
                            )
                            .children(mark.map(leads_mark))
                            .child(div().flex_1())
                            .children(g.dot.map(super::rail::status_dot))
                            .child(self.row_end(g.at.map(model::age), &hover, &entry, cx)),
                    )
                    .when(!g.line.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(color)
                                .child(g.line),
                        )
                    }),
            )
            .children(end)
            .on_click(cx.listener(move |this, _, window, cx| {
                let _ = this.run_action(
                    crate::actions::Act::OpenBot(id.clone()),
                    crate::actions::Caller::Person,
                    None,
                    window,
                    cx,
                );
            }));
        let row = self.row_menu_on(row, entry.clone(), cx);
        self.drags(row, entry, cx).into_any_element()
    }

    /// The open bot's sessions under its row, its Home Chat first.
    fn render_bot_sessions(&self, pi: usize, bot: &Bot, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(env) = self.projects[pi].environments.first() else {
            return Vec::new();
        };
        let open = self.active_session_id();
        let mut sessions: Vec<&model::Session> =
            env.sessions.iter().filter(|s| !s.settled).collect();
        sessions.sort_by_key(|s| {
            (
                bot.home_chat.as_deref() != Some(s.id.as_ref()),
                std::cmp::Reverse(s.updated),
            )
        });
        sessions
            .into_iter()
            .take(8)
            .map(|s| {
                let home = bot.home_chat.as_deref() == Some(s.id.as_ref());
                let title: SharedString = if home {
                    t!("bots-home-chat")
                } else {
                    s.title.clone()
                };
                let act = crate::actions::Act::OpenSession {
                    env: env.path.clone(),
                    id: s.id.clone(),
                };
                let selected = open.as_ref() == Some(&s.id);
                div()
                    .id(SharedString::from(format!("bot-session-{}", s.id)))
                    .map(|d| ui::labelled(d, gpui::Role::Button, title.clone()))
                    .aria_selected(selected)
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .h(px(26.))
                    .ml(ui::sp(32.))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(6.))
                    .cursor_pointer()
                    .ty(Type::Caption)
                    .text_color(if selected {
                        theme::content()
                    } else {
                        theme::text_muted()
                    })
                    .when(selected, |d| d.bg(theme::fill_hover()))
                    .hover(|d| d.bg(theme::fill_hover()).text_color(theme::content()))
                    .child(
                        ui::icon(if home { "home01" } else { "message01" }, 12.)
                            .text_color(theme::text_faint()),
                    )
                    .child(
                        div()
                            .when(home, |d| d.flex_none())
                            .when(!home, |d| d.min_w_0().truncate())
                            .child(title),
                    )
                    // The Home Chat's subject changes with what it is about.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme::text_faint())
                            .when(home && !s.title.is_empty(), |d| d.child(s.title.clone())),
                    )
                    .when(s.attention() != Status::Idle, |d| {
                        d.child(super::rail::status_dot(s.attention()))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = this.run_action(
                            act.clone(),
                            crate::actions::Caller::Person,
                            None,
                            window,
                            cx,
                        );
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The bot works with another agent, model or reasoning from now on: its
    /// next chats start on it, and its Home Chat goes on with it. Chats that
    /// do a job end on what they had.
    pub(super) fn bot_agent_changed(&mut self, bot: &Bot, cx: &mut Context<Self>) {
        let dir = store::dir(&store::root(), &bot.id);
        let agent = AgentKind::from_id(&bot.agent.kind);
        if let Some(env) = self.find_env_mut(&dir) {
            crate::model_default::drop_picks(super::sessions::agent_draft_mut(env, agent));
        }
        self.seed_bot_picks(&dir, agent);
        match self.home_chat_live(&bot.id) {
            Some(home) => tune(&home, bot, cx),
            None if bot.home_chat.is_some() => {
                let done = store::change(&store::root(), &bot.id, |b| b.home_is_behind = true);
                if let Err(e) = done {
                    eprintln!("arakun: {e}");
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// Session `id` runs again: a Home Chat takes the settings its bot got
    /// meanwhile.
    pub(super) fn home_chat_catches_up(
        &mut self,
        env_path: &Path,
        id: &str,
        thread: &gpui::Entity<crate::agent::Thread>,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.bot_of_env(env_path) else {
            return;
        };
        if bot.home_is_behind && bot.home_chat.as_deref() == Some(id) {
            tune(thread, &bot, cx);
            if let Err(e) = store::change(&store::root(), &bot.id, |b| b.home_is_behind = false) {
                eprintln!("arakun: {e}");
            }
        }
    }

    /// A chat of a bot that starts in the background is on the bot's model,
    /// not on one the person picked for the chat they are about to start.
    pub(super) fn bot_background_picks(
        &self,
        env_path: &Path,
        agent: AgentKind,
        extra: &mut Vec<(Setting, String)>,
    ) {
        if let Some(bot) = self.bot_of_env(env_path) {
            fill_picks(extra, own_model(&bot, agent));
        }
    }

    /// The bot whose folder `env_path` is.
    pub(super) fn bot_of_env(&self, env_path: &Path) -> Option<Bot> {
        session::bot_at(&store::root(), env_path)
    }

    /// Fills the picks for `agent`'s next session in a bot's folder with
    /// the bot's settings, where the person picked none: the New session
    /// tab then shows what the chat starts on, and a pick made there wins.
    pub(super) fn seed_bot_picks(&mut self, env_path: &Path, agent: AgentKind) {
        let Some(bot) = self.bot_of_env(env_path) else {
            return;
        };
        if let Some(env) = self.find_env_mut(env_path) {
            fill_picks(
                super::sessions::agent_draft_mut(env, agent),
                settings(&bot, agent),
            );
        }
    }

    /// The bot a session `opener` started another for: its own, or the one
    /// it works for. `held` is what its command carried, for one whose
    /// opener is not known.
    pub(super) fn bot_behind(&self, held: &[(String, String)], opener: &str) -> Option<Bot> {
        let root = store::root();
        let by_opener = || {
            let (env, s) = self
                .projects
                .iter()
                .flat_map(|p| &p.environments)
                .flat_map(|e| e.sessions.iter().map(move |s| (e, s)))
                .find(|(_, s)| s.id.as_ref() == opener)?;
            session::bot_of(&root, &env.path).or_else(|| s.bot.clone())
        };
        let id = gate::carried_bot(held)
            .map(str::to_string)
            .or_else(by_opener)?;
        // Gone or not, it is held: a bot deleted meanwhile may do nothing.
        Some(store::find(&root, &id).unwrap_or_else(|| Bot {
            autonomy: crate::bots::Autonomy::of(crate::bots::autonomy::Preset::OnlyTell),
            ..Bot::new(&id, &id, "", 0)
        }))
    }

    /// Session `id` does the work of `bot`: it is held to what the bot may do.
    pub(super) fn mark_worker(
        &mut self,
        env_path: &Path,
        id: &str,
        bot: Option<&Bot>,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = bot else {
            return;
        };
        let Some(s) = self.session_mut(env_path, id) else {
            return;
        };
        s.bot = Some(bot.id.clone());
        let opener = s.opened_by.clone();
        // Its process has not started yet: `attach` says why.
        if let Some(live) = &s.live {
            live.thread.update(cx, |t, _| t.set_works_for(&bot.id));
        }
        if let Some(opener) = opener {
            self.mark_group_worker(id, &opener, cx);
        }
    }

    /// Refuses a worker in a folder where a session is working: two would
    /// write over each other.
    pub(super) fn no_one_works_in(&self, env_path: &Path) -> Result<(), String> {
        let busy = self.find_env(env_path).and_then(|e| {
            e.sessions
                .iter()
                .find(|s| matches!(s.status, Status::Working | Status::NeedsInput))
        });
        match busy {
            None => Ok(()),
            Some(s) => Err(format!(
                // l10n: a reply to `arakun agent`, printed in the terminal.
                "the session {} ({}) is working in {}; start this one with --worktree, or wait for it",
                s.id,
                s.title,
                env_path.display()
            )),
        }
    }

    /// Whether the held session behind `held` may do `sub` to session `id`:
    /// it reads any, talks only to its bot's own, and answers no permission
    /// request, which are the person's to answer.
    pub(super) fn bot_may_steer(
        &self,
        held: &[(String, String)],
        sub: &str,
        env_path: &Path,
        id: &str,
    ) -> Result<(), String> {
        let Some(bot) = gate::carried_bot(held) else {
            return Ok(());
        };
        match sub {
            "approve" | "deny" => {
                // l10n: a reply to `arakun agent`, printed in the terminal.
                Err("Arakun stopped this: only the person answers what a session asks permission for".into())
            }
            "send" | "stop" => {
                let theirs = session::bot_of(&store::root(), env_path).as_deref() == Some(bot)
                    || self.find_env(env_path).is_some_and(|e| {
                        e.session_index(id)
                            .is_some_and(|i| e.sessions[i].bot.as_deref() == Some(bot))
                    });
                if theirs {
                    Ok(())
                } else {
                    Err(format!(
                        // l10n: a reply to `arakun agent`, printed in the terminal.
                        "Arakun stopped this: {id} is not one of your workers; tell the person instead"
                    ))
                }
            }
            _ => Ok(()),
        }
    }

    /// A session `id` started in `env_path`. In a bot's folder it is the
    /// bot's Home Chat when the bot has none. Claude Code asks only what
    /// matters by itself (`session::CLAUDE_CHAT_MODE`); another agent would
    /// ask about every command with nobody there, so it doesn't when the bot
    /// may change code. What it sends out is held either way.
    pub(super) fn bot_chat_started(&mut self, env_path: &Path, id: &SharedString) {
        let Some(bot) = self.bot_of_env(env_path) else {
            return;
        };
        if bot.autonomy.code == Level::Alone
            && let Some(s) = self.session_mut(env_path, id)
            && s.agent != AgentKind::Claude
        {
            s.auto_allow = true;
        }
        let home = bot.home_chat.as_deref();
        let has_home = home.is_some_and(|h| {
            self.find_env(env_path)
                .is_some_and(|e| e.session_index(h).is_some())
        });
        if !has_home {
            set_home_chat(&bot.id, Some(id.to_string()));
        }
    }

    /// `arakun bot chat`: `[id, "new" or "", prompt]`.
    pub(super) fn bot_command(
        &mut self,
        args: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let [id, new, prompt] = args else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err("arakun bot chat: the window was asked wrongly");
        };
        if !crate::settings::bots() {
            return Reply::err(crate::bots::cli::OFF);
        }
        let Some(bot) = store::find(&store::root(), id) else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err(format!("no bot named {id}"));
        };
        match self.open_home_chat(&bot, new == "new", prompt, window, cx) {
            Ok(m) => Reply::ok(m),
            Err(m) => Reply::err(m),
        }
    }

    /// Opens the bot's Home Chat, a fresh one with `fresh`, and sends
    /// `prompt` there when it isn't empty. Says what it did, for the CLI.
    pub(super) fn open_home_chat(
        &mut self,
        bot: &Bot,
        fresh: bool,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let dir = store::dir(&store::root(), &bot.id);
        self.open_bot_folder(bot, &dir, window, cx);
        if fresh {
            self.retire_home_chat(bot, &dir, window, cx);
        }
        let home = self.bot_of_env(&dir).and_then(|b| b.home_chat).filter(|h| {
            self.find_env(&dir)
                .is_some_and(|e| e.session_index(h).is_some())
        });
        match home {
            Some(home) => {
                self.open_session(home.clone().into(), window, cx);
                if !prompt.is_empty() {
                    self.send_to_session(&dir, &home, prompt.to_string(), window, cx);
                }
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                Ok(format!("opened {}'s Home Chat", bot.name))
            }
            None if prompt.is_empty() => {
                self.new_session(window, cx);
                Ok(format!(
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    "opened a new session for {}; the first message sent there starts its Home Chat",
                    bot.name
                ))
            }
            None => {
                let agent = AgentKind::from_id(&bot.agent.kind);
                let title: SharedString = bot.name.clone().into();
                match self.start_session_with(
                    &dir,
                    agent,
                    title,
                    prompt.to_string(),
                    true,
                    Vec::new(),
                    window,
                    cx,
                ) {
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    Some(_) => Ok(format!("started {}'s Home Chat", bot.name)),
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    None => Err(format!("could not start a session for {}", bot.name)),
                }
            }
        }
    }

    /// Puts the bot's folder on screen as a space named after it, with its
    /// agent picked for the next chat.
    pub(super) fn open_bot_folder(
        &mut self,
        bot: &Bot,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_folder(dir.to_path_buf(), model::ProjectKind::Space, window, cx);
        let agent = AgentKind::from_id(&bot.agent.kind);
        if let Some(p) = self.projects.iter_mut().find(|p| p.path == dir) {
            p.name = bot.name.clone().into();
            if let Some(env) = p.environments.first_mut() {
                env.agent = agent;
            }
        }
        self.seed_bot_picks(dir, agent);
    }

    /// `/new` or `arakun bot chat --new`: the Home Chat leaves the tab bar
    /// and stays in the bot's history; the next chat started is the new one.
    fn retire_home_chat(
        &mut self,
        bot: &Bot,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = &bot.home_chat {
            if self.bot_home_busy(bot, dir, cx) {
                self.bot_watch.left.insert(old.clone(), bot.id.clone());
            }
            let tab = self.strip.tabs.iter().position(|t| {
                t.is_in(dir)
                    && matches!(&t.kind, model::TabKind::Session { id, .. } if id.as_ref() == old.as_str())
            });
            if let Some(tab) = tab {
                self.close_tab(tab, window, cx);
            }
        }
        let done = store::record(&store::root(), &bot.id).edit(|b| (b.retire_home_chat(), ()));
        if let Err(e) = done {
            eprintln!("arakun: could not save bot {}: {e}", bot.id);
        }
    }

    /// `/new` typed in a chat of a bot's folder: a fresh Home Chat. False
    /// when the composer's folder is not a bot's, so the text goes on.
    pub(super) fn bot_new_home_chat(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if text.trim() != "/new" {
            return false;
        }
        let dir = self.env().path.clone();
        let Some(bot) = self.bot_of_env(&dir) else {
            return false;
        };
        self.retire_home_chat(&bot, &dir, window, cx);
        self.new_session(window, cx);
        cx.notify();
        true
    }
}

/// Saves `id` as the bot's Home Chat.
pub(super) fn set_home_chat(bot: &str, id: Option<String>) {
    let done = store::record(&store::root(), bot).edit(|b| (b.set_home_chat(id), ()));
    if let Err(e) = done {
        eprintln!("arakun: could not save bot {bot}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot() -> Bot {
        let mut b = Bot::new("pip", "Pip", "", 1);
        b.agent.model = Some("opus".into());
        b.agent.effort = Some("high".into());
        b
    }

    #[test]
    fn a_bots_row_says_first_what_needs_the_person() {
        let mut l = Listed {
            bot: bot(),
            items: Default::default(),
            automations: Default::default(),
            asks: 0,
        };
        l.bot.identity = "Looks after PRs\nand more".into();
        let doing = |status, about: &str, updated| Doing {
            status,
            about: about.to_string().into(),
            updated,
        };
        // Nobody has written to it yet.
        assert_eq!(glance(&l, &[], None).line, "New");
        l.bot.greeted = true;
        assert_eq!(glance(&l, &[], None).line, "Looks after PRs");
        let mut all = vec![doing(Status::Idle, "Pushed the fix", 9)];
        let g = glance(&l, &all, None);
        assert_eq!((g.dot, g.line.as_ref()), (None, "Pushed the fix"));
        // An automation that failed, until the person looks.
        let mut a = crate::bots::Automation::new("Checks", "fix it", 1);
        a.on = vec![crate::bots::event::Trigger::parse("ci_failed").unwrap()];
        let id = l.automations.add(a, 1).unwrap();
        l.automations.runs.push(crate::bots::automation::Run {
            id: 1,
            automation: id,
            name: "Checks".into(),
            why: crate::bots::automation::Why::Hand,
            about: None,
            started: 5,
            ended: Some(6),
            state: crate::bots::automation::State::Failed,
            reason: None,
            session: None,
            cancel: false,
            late: false,
            nothing_new: false,
        });
        let g = glance(&l, &all, None);
        assert_eq!(g.dot, Some(Status::Error));
        assert_eq!(g.line, "Couldn't finish: Checks");
        l.automations.looked = 7;
        assert_eq!(glance(&l, &all, None).dot, None);
        l.automations.looked = 0;
        // A session of its own in a project counts, and beats the failure.
        all.push(doing(Status::Working, "Fixing clippy", 8));
        let g = glance(&l, &all, None);
        assert_eq!(g.dot, Some(Status::Working));
        assert_eq!(g.line, "Fixing clippy");
        assert_eq!(
            glance(&l, &[doing(Status::Working, "Pip", 8)], None).line,
            "Working…"
        );
        all.push(doing(Status::NeedsInput, "Which one?", 2));
        let g = glance(&l, &all, None);
        assert_eq!(g.dot, Some(Status::NeedsInput));
        assert_eq!(g.line, "Asks: Which one?");
        let g = glance(&l, &all, Some("Discounts"));
        assert_eq!(g.dot, Some(Status::Working));
        assert_eq!(g.line, "Answering: Discounts");
    }

    #[test]
    fn a_bots_chat_starts_on_its_model_and_mode() {
        let got = settings(&bot(), AgentKind::Claude);
        assert_eq!(
            got,
            [
                (Setting::Model, "opus".to_string()),
                (Setting::Effort, "high".to_string()),
                (Setting::Mode, "auto".to_string()),
            ]
        );
    }

    #[test]
    fn what_the_person_picked_wins() {
        let mut picks = vec![(Setting::Mode, "default".to_string())];
        fill_picks(&mut picks, settings(&bot(), AgentKind::Claude));
        assert!(picks.contains(&(Setting::Mode, "default".to_string())));
        assert!(!picks.contains(&(Setting::Mode, "auto".to_string())));
        assert!(picks.contains(&(Setting::Model, "opus".to_string())));
    }

    #[test]
    fn another_agent_keeps_its_own_settings() {
        assert!(settings(&bot(), AgentKind::Codex).is_empty());
    }

    #[test]
    fn a_worker_goes_as_far_as_its_bot() {
        let mut b = bot();
        let (say, mode) = as_worker(&b, "Fix it", "");
        assert!(say.starts_with("Fix it\n\n") && say.contains("you work for Pip"));
        assert_eq!(mode, "auto");
        assert_eq!(as_worker(&b, "x", "acceptEdits").1, "acceptEdits");
        b.autonomy = b.autonomy.parse("code=ask").unwrap();
        assert_eq!(as_worker(&b, "x", "bypassPermissions").1, "default");
        assert_eq!(as_worker(&b, "x", "plan").1, "plan");
        let own = Some((AgentKind::Claude, own_model(&b, AgentKind::Claude)));
        assert_eq!(worker_on(&b, ""), own);
        assert_eq!(worker_on(&b, "claude/"), own);
        assert_eq!(worker_on(&b, "openai/gpt"), None, "the bot picked one");
        assert!(may_start_worker(&b, "claude/opus").is_ok());
        assert!(may_start_worker(&b, "workers-ai/@cf/x").is_err());
        b.autonomy = b.autonomy.parse("tell").unwrap();
        assert!(may_start_worker(&b, "claude/opus").is_err());
    }
}
