//! New bot and a bot's settings: one frame that never changes size, with its
//! parts listed at the left. New bot opens empty, or filled in by a template
//! (`gallery`); settings open with what the bot has now.

mod agent;
mod connections;
mod gallery;
mod look;
mod repos;

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

pub(super) use self::agent::{picks, works_on};
use self::connections::Connect;
use self::gallery::Gallery;
use self::repos::{Known, OnGitHub};
use super::Shell;
use super::bot_automation_form::{AutomationForm, FormEvent, Settled, apply, labelled};
use super::bot_automations::when_line;
use crate::agent::AgentKind;
use crate::bots::automation::Automation;
use crate::bots::autonomy::{Act, Level, Preset};
use crate::bots::folder::Entry;
use crate::bots::look::{Picture, Show};
use crate::bots::record::{self, Agent, Notifications, Repo};
use crate::bots::service::Connection;
use crate::bots::watch::Source;
use crate::bots::{Automations, Autonomy, Bot, store, template};
use crate::input::{InputEvent, TextInput};
use crate::model::unix_now;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

/// The caps on the runs of a day to choose from.
const RUNS: [u16; 4] = [5, 10, 20, 50];

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 600.;
/// The list of parts at the left.
const NAV: f32 = 212.;
/// Under this window width the list keeps its names and drops the values.
const NARROW: f32 = 760.;

/// A part of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    General,
    Permissions,
    Repositories,
    Connections,
    Automations,
    Agent,
    /// Only in settings, as what follows: a new bot has told and learned
    /// nothing yet.
    Notifications,
    Memory,
}

impl Section {
    const ALL: [Section; 8] = [
        Section::General,
        Section::Permissions,
        Section::Repositories,
        Section::Connections,
        Section::Automations,
        Section::Agent,
        Section::Notifications,
        Section::Memory,
    ];

    fn icon(self) -> &'static str {
        match self {
            Section::General => "user",
            Section::Permissions => "square-lock02",
            Section::Repositories => "github",
            Section::Connections => "link01",
            Section::Automations => "flash",
            Section::Agent => "bot",
            Section::Notifications => "notification01",
            Section::Memory => "note01",
        }
    }

    fn label(self) -> SharedString {
        match self {
            Section::General => t!("bots-form-general"),
            Section::Permissions => t!("bots-form-permissions"),
            Section::Repositories => t!("bots-auto-repos"),
            Section::Connections => t!("bots-form-connections"),
            Section::Automations => t!("bots-auto-title"),
            Section::Agent => t!("bots-form-agent"),
            Section::Notifications => t!("bots-form-notices"),
            Section::Memory => t!("bots-form-memory"),
        }
    }

    fn only_in_settings(self) -> bool {
        matches!(self, Section::Notifications | Section::Memory)
    }
}

/// What the frame shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    /// The templates to start from.
    Templates,
    In(Section),
    SaveTemplate,
}

/// A question over the frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Delete,
    /// Out of the service that is open in Connections.
    SignOut,
    /// Leaving would lose what was changed.
    Discard {
        to_templates: bool,
    },
}

/// One automation of the form.
#[derive(Clone, PartialEq)]
pub(super) struct Row {
    /// Its number in the bot; None for one the form adds.
    id: Option<u32>,
    automation: Automation,
    changed: bool,
}

/// The automation open in the form, over their list.
struct OpenRow {
    form: Entity<AutomationForm>,
    /// Its place in the list; None for a new one.
    at: Option<usize>,
    enabled: bool,
    _sub: Subscription,
}

/// What the bot wrote about itself: as it was read, and as the person left it.
#[derive(Clone, PartialEq)]
struct Note {
    file: &'static str,
    was: String,
    now: String,
}

/// What the form says, checked.
#[derive(Clone, PartialEq)]
pub(super) struct Filled {
    name: String,
    identity: String,
    picture: Picture,
    autonomy: Autonomy,
    repos: Vec<Repo>,
    connections: Vec<Connection>,
    agent: Agent,
    max_runs: Option<u16>,
    stale_after: Option<u8>,
    notifications: Notifications,
    rows: Vec<Row>,
    /// The bot's automations taken out.
    removed: Vec<u32>,
    notes: Vec<Note>,
}

impl Filled {
    /// Whether it says the same as `other`. Where a repository is on this
    /// computer is found out while the form is open, and is no change.
    fn says(&self, other: &Filled) -> bool {
        let names = |f: &Filled| f.repos.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        names(self) == names(other)
            && Filled {
                repos: Vec::new(),
                ..self.clone()
            } == Filled {
                repos: Vec::new(),
                ..other.clone()
            }
    }
}

pub(super) enum BotFormEvent {
    Save(Box<Filled>),
    /// Turned on or off, at once.
    Active(bool),
    Delete,
    OpenFolder,
    Dismissed,
}

/// A bot there is already, and where its automations listen.
struct Other {
    name: String,
    picture: Picture,
    active: bool,
    listens: Vec<Source>,
}

/// The fields of a bot's memory.
struct Notes {
    memory: Entity<TextInput>,
    soul: Entity<TextInput>,
    was: [String; 2],
}

pub(super) struct BotForm {
    /// The bot whose settings these are; None makes one.
    editing: Option<Bot>,
    page: Page,
    ask: Option<Ask>,
    /// The template the form was filled in with.
    template: Option<SharedString>,
    gallery: Gallery,
    name: Entity<TextInput>,
    identity: Entity<TextInput>,
    picture: Picture,
    /// The person picked a color or shuffled: the name no longer picks one.
    picked: bool,
    shuffles: u32,
    picking: Option<look::Picking>,
    image_failed: bool,
    autonomy: Autonomy,
    repos: Vec<Repo>,
    /// The person's projects on GitHub, once read.
    known: Vec<Known>,
    /// The project New bot was opened from, for a template to start with.
    here: Option<PathBuf>,
    /// The list of repositories to add is open.
    adding: bool,
    repo: Entity<TextInput>,
    /// The highlighted one in that list.
    cursor: usize,
    on_github: OnGitHub,
    /// The repository being cloned.
    cloning: Option<String>,
    connections: Vec<Connection>,
    connect: Connect,
    rows: Vec<Row>,
    removed: Vec<u32>,
    automation: Option<OpenRow>,
    agent: Agent,
    agents: Vec<AgentKind>,
    max_runs: Option<u16>,
    stale_after: Option<u8>,
    notifications: Notifications,
    others: Vec<Other>,
    notes: Option<Notes>,
    template_name: Entity<TextInput>,
    template_line: Entity<TextInput>,
    /// The template just saved, said in the foot.
    template_saved: Option<SharedString>,
    /// What the form said when it opened: closing it asks when it changed.
    opened: Option<Filled>,
    error: Option<SharedString>,
    /// Has the focus where no field does.
    first: FocusHandle,
    nav: Vec<FocusHandle>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<BotFormEvent> for BotForm {}

/// What the person may see of an act.
fn act_label(a: Act) -> SharedString {
    match a {
        Act::Code => t!("bots-act-code"),
        Act::Push => t!("bots-act-push"),
        Act::Comment => t!("bots-act-comment"),
        Act::Open => t!("bots-act-open"),
        Act::Merge => t!("bots-act-merge"),
        Act::Delete => t!("bots-act-delete"),
    }
}

fn level_label(l: Level) -> SharedString {
    match l {
        Level::Never => t!("bots-level-never"),
        Level::Ask => t!("bots-level-ask"),
        Level::Alone => t!("bots-level-alone"),
    }
}

fn preset_label(p: Preset) -> SharedString {
    match p {
        Preset::OnlyTell => t!("bots-alone-tell"),
        Preset::AskFirst => t!("bots-alone-ask"),
        Preset::OnItsOwn => t!("bots-alone-own"),
    }
}

/// What a choice means, under it.
fn preset_line(p: Option<Preset>) -> SharedString {
    match p {
        Some(Preset::OnlyTell) => t!("bots-alone-tell-line"),
        Some(Preset::AskFirst) => t!("bots-alone-ask-line"),
        Some(Preset::OnItsOwn) => t!("bots-alone-own-line"),
        None => t!("bots-alone-custom-line"),
    }
}

/// The agents a bot can work with: those Arakun can hold to its choice.
fn agents(current: &str) -> Vec<AgentKind> {
    let current = AgentKind::from_id(current);
    AgentKind::all()
        .into_iter()
        .filter(|a| *a != AgentKind::WorkersAi)
        .filter(|a| a.registry_id().is_none() || *a == current)
        .collect()
}

/// A note as the field shows it: the same text on every system.
fn read_note(root: &std::path::Path, id: &str, file: &str) -> String {
    std::fs::read_to_string(store::dir(root, id).join(file))
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .trim_end()
        .to_string()
}

/// The bots of `others` that listen in `repo` too, when `rows` do.
fn also_there<'a>(others: &'a [Other], rows: &[Row], repo: &str) -> Vec<&'a str> {
    let here = Source::Repo(repo.to_lowercase());
    let names = [repo.to_string()];
    if !Source::wanted(rows.iter().map(|r| &r.automation), &names).contains(&here) {
        return Vec::new();
    }
    others
        .iter()
        .filter(|o| o.active && o.listens.contains(&here))
        .map(|o| o.name.as_str())
        .collect()
}

/// The form's automations over the ones the bot has now: those the person
/// did not touch stay as they are, since the bot may have changed them.
fn put_rows(all: &mut Automations, f: &Filled, now: u64) -> Result<(), String> {
    for id in &f.removed {
        all.remove(*id);
    }
    for r in f.rows.iter().filter(|r| r.changed) {
        match r.id {
            Some(id) if all.get(id).is_some() => {
                let new = &r.automation;
                all.update(id, now, |a| {
                    a.name.clone_from(&new.name);
                    a.prompt.clone_from(&new.prompt);
                    a.schedule.clone_from(&new.schedule);
                    a.on.clone_from(&new.on);
                    a.runs_in = new.runs_in;
                    a.precheck.clone_from(&new.precheck);
                    a.enabled = new.enabled;
                })?;
            }
            // Gone meanwhile, as a wait is once it ran.
            Some(_) => {}
            None => {
                all.add(r.automation.clone(), now)?;
            }
        }
    }
    Ok(())
}

/// A field of several rows grows with them; `ui::field` is one high.
fn rows_field(input: &Entity<TextInput>) -> gpui::Div {
    div()
        .px(ui::sp(8.))
        .py(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border_strong())
        .bg(theme::background())
        .ty(Type::Body)
        .child(input.clone())
}

fn small(text: SharedString, color: gpui::Hsla) -> gpui::Div {
    div().ty(Type::Caption).text_color(color).child(text)
}

fn quiet(text: SharedString) -> gpui::Div {
    small(text, theme::text_subtle())
}

fn line() -> gpui::Div {
    div()
        .flex_none()
        .h(px(1.))
        .w_full()
        .bg(theme::border_subtle())
}

impl BotForm {
    fn new(
        editing: Option<(Bot, Automations)>,
        others: Vec<Other>,
        here: Option<PathBuf>,
        from_templates: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let bot = editing.as_ref().map(|(b, _)| b);
        let with = |hint: SharedString,
                    text: &str,
                    rows: Option<(usize, usize)>,
                    cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut i = TextInput::new(hint, cx).tab_stop();
                if let Some((min, max)) = rows {
                    i = i.multiline(min, max);
                }
                i.set_text(text.to_string(), cx);
                i
            })
        };
        let name = with(
            t!("bots-new-name-placeholder"),
            bot.map_or("", |b| &b.name),
            None,
            cx,
        );
        let identity = with(
            t!("bots-new-for-placeholder"),
            bot.map_or("", |b| &b.identity),
            Some((4, 6)),
            cx,
        );
        let repo = with(t!("bots-form-repo-search"), "", None, cx);
        let template_name = with(t!("bots-tpl-name-placeholder"), "", None, cx);
        let template_line = with(t!("bots-tpl-line-placeholder"), "", None, cx);
        let gallery = Gallery::new(&store::root(), cx);
        let notes = bot.map(|b| {
            let read = |file| read_note(&store::root(), &b.id, file);
            let was = [read(store::MEMORY), read(store::SOUL)];
            Notes {
                memory: with(t!("bots-form-memory-empty"), &was[0], Some((6, 8)), cx),
                soul: with(t!("bots-form-soul-empty"), &was[1], Some((5, 6)), cx),
                was,
            }
        });
        let connect = Connect::new(cx);
        let mut fields = vec![
            connect.query.clone(),
            connect.key.clone(),
            name.clone(),
            identity.clone(),
            repo.clone(),
            template_name.clone(),
            template_line.clone(),
            gallery.query.clone(),
            gallery.new_name.clone(),
        ];
        fields.extend(
            notes
                .iter()
                .flat_map(|n| [n.memory.clone(), n.soul.clone()]),
        );
        let subs = fields
            .iter()
            .map(|i| cx.subscribe_in(i, window, Self::on_input))
            .collect();
        let agent = bot.map(|b| b.agent.clone()).unwrap_or_default();
        let rows = editing
            .iter()
            .flat_map(|(_, all)| &all.list)
            // A wait is the bot's own; it ends by itself.
            .filter(|a| !a.once)
            .map(|a| Row {
                id: Some(a.id),
                automation: a.clone(),
                changed: false,
            })
            .collect();
        let picture = bot.map(|b| b.picture.clone()).unwrap_or_default();
        let bot_is_new = bot.is_none();
        let mut form = Self {
            page: if from_templates {
                Page::Templates
            } else {
                Page::In(Section::General)
            },
            ask: None,
            template: None,
            gallery,
            picking: None,
            image_failed: false,
            picture,
            picked: bot.is_some(),
            shuffles: 0,
            autonomy: bot.map(|b| b.autonomy).unwrap_or_default(),
            repos: bot.map(|b| b.repos.clone()).unwrap_or_default(),
            known: Vec::new(),
            here,
            adding: false,
            cursor: 0,
            on_github: OnGitHub::Unread,
            cloning: None,
            connections: bot.map(|b| b.connections.clone()).unwrap_or_default(),
            connect,
            rows,
            removed: Vec::new(),
            automation: None,
            agents: agents(&agent.kind),
            notifications: bot.map(|b| b.notifications.clone()).unwrap_or_default(),
            max_runs: bot.map_or_else(|| Bot::default().max_runs_a_day, |b| b.max_runs_a_day),
            stale_after: bot.map_or_else(|| Bot::default().stale_after, |b| b.stale_after),
            agent,
            others,
            notes,
            template_name,
            template_line,
            template_saved: None,
            opened: None,
            error: None,
            editing: editing.map(|(b, _)| b),
            name,
            identity,
            repo,
            first: cx.focus_handle(),
            nav: Section::ALL.iter().map(|_| cx.focus_handle()).collect(),
            _subs: subs,
        };
        if bot_is_new {
            form.picture = form.usual_picture(cx);
        }
        form.opened = Some(form.filled(cx));
        let focus = match form.page {
            Page::Templates => form.gallery.query.focus_handle(cx),
            _ => form.name.focus_handle(cx),
        };
        window.focus(&focus, cx);
        form
    }

    fn on_input(
        &mut self,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *input == self.repo {
            return self.on_repo_input(ev, window, cx);
        }
        if *input == self.connect.query || *input == self.connect.key {
            return self.on_connect_input(input, ev, window, cx);
        }
        if *input == self.gallery.query || *input == self.gallery.new_name {
            return self.on_gallery_input(input, ev, window, cx);
        }
        let in_template = *input == self.template_name || *input == self.template_line;
        let many_rows = *input == self.identity
            || self
                .notes
                .as_ref()
                .is_some_and(|n| *input == n.memory || *input == n.soul);
        match ev {
            // Enter makes a new line in a field of several; Ctrl+Enter saves.
            InputEvent::Submit if many_rows => {}
            InputEvent::Submit | InputEvent::SubmitAlt if in_template => {
                self.save_template(window, cx);
            }
            InputEvent::Submit | InputEvent::SubmitAlt => self.submit(window, cx),
            InputEvent::Cancel => self.step_back(window, cx),
            InputEvent::Complete => window.focus_next(cx),
            InputEvent::Changed => {
                self.error = None;
                self.template_saved = None;
                if !self.picked {
                    let new = self.usual_picture(cx);
                    self.picture = look::only_raccoon(&self.picture, new);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn typed(input: &Entity<TextInput>, cx: &App) -> String {
        input.read(cx).text().trim().to_string()
    }

    fn name_text(&self, cx: &App) -> String {
        Self::typed(&self.name, cx)
    }

    /// The raccoon its name gives it.
    fn usual_picture(&self, cx: &App) -> Picture {
        let others: Vec<_> = self.others.iter().map(|o| o.picture.clone()).collect();
        Picture::for_name(&self.name_text(cx), &others)
    }

    /// Saving failed: why, with the fields kept.
    fn failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.error = Some(if self.editing.is_some() {
            t!("bots-auto-not-saved", why = why)
        } else {
            t!("bots-new-failed", why = why)
        });
        self.ask = None;
        cx.notify();
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.picking = None;
        self.adding = false;
        self.connect.adding = false;
        self.error = None;
        let focus = match page {
            Page::Templates => self.gallery.query.focus_handle(cx),
            Page::SaveTemplate => self.template_name.focus_handle(cx),
            Page::In(s) => self.nav[s as usize].clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Goes to a part of the form, keeping the automation open in it. False
    /// while that one says too little to be kept.
    fn go_in(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.settle_automation(cx) {
            return false;
        }
        self.go(Page::In(section), window, cx);
        true
    }

    /// Esc and the arrow: one step back, and out of the form from its first
    /// page.
    fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask.take().is_some() {
            window.focus(&self.first, cx);
            cx.notify();
        } else if self.picking.take().is_some() {
            cx.notify();
        } else if self.adding {
            self.go(Page::In(Section::Repositories), window, cx);
        } else if self.connect.adding {
            self.go(Page::In(Section::Connections), window, cx);
        } else if self.automation.is_some() {
            self.go_in(Section::Automations, window, cx);
        } else if self.page == Page::SaveTemplate {
            self.go(Page::In(Section::General), window, cx);
        } else if self.page != Page::Templates && self.template.is_some() {
            self.leave(true, window, cx);
        } else {
            self.leave(false, window, cx);
        }
    }

    /// Closes the form, or goes back to the templates; asks first when
    /// something would be lost.
    pub(super) fn leave(
        &mut self,
        to_templates: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Templates && self.is_changed(cx) {
            self.ask = Some(Ask::Discard { to_templates });
            window.focus(&self.first, cx);
            cx.notify();
        } else {
            self.discard(to_templates, window, cx);
        }
    }

    fn discard(&mut self, to_templates: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ask = None;
        self.automation = None;
        if to_templates {
            self.go(Page::Templates, window, cx);
        } else {
            cx.emit(BotFormEvent::Dismissed);
        }
    }

    /// Whether closing now would lose something.
    fn is_changed(&self, cx: &App) -> bool {
        self.automation
            .as_ref()
            .is_some_and(|o| o.form.read(cx).is_changed(cx))
            || self
                .opened
                .as_ref()
                .is_some_and(|was| !self.filled(cx).says(was))
    }

    fn is_taken(&self, name: &str) -> bool {
        self.others
            .iter()
            .any(|o| o.name.eq_ignore_ascii_case(name))
    }

    /// The picture as it is kept: Image with no image yet is its raccoon.
    fn shown_picture(&self) -> Picture {
        let mut p = self.picture.clone();
        if p.show == Show::Image && p.image.is_none() {
            p.show = Show::Raccoon;
        }
        p
    }

    fn filled(&self, cx: &App) -> Filled {
        let notes = self.notes.iter().flat_map(|n| {
            [(store::MEMORY, &n.memory, 0), (store::SOUL, &n.soul, 1)].map(|(file, field, i)| {
                Note {
                    file,
                    was: n.was[i].clone(),
                    now: field.read(cx).text().trim_end().to_string(),
                }
            })
        });
        Filled {
            name: self.name_text(cx),
            identity: Self::typed(&self.identity, cx),
            picture: self.shown_picture(),
            autonomy: self.autonomy,
            repos: self.repos.clone(),
            connections: self.connections.clone(),
            agent: self.agent.clone(),
            max_runs: self.max_runs,
            stale_after: self.stale_after,
            notifications: self.notifications.clone(),
            rows: self.rows.clone(),
            removed: self.removed.clone(),
            notes: notes.collect(),
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A clone still running would leave the bot without its copy.
        if self.cloning.is_some() || !self.settle_automation(cx) {
            return;
        }
        let filled = self.filled(cx);
        let name = &filled.name;
        let error = if name.is_empty() {
            t!("bots-new-name-empty")
        } else if self.is_taken(name) {
            t!("bots-new-name-taken", name = name.as_str())
        } else if let Err(why) = record::check_name(name) {
            t!("bots-new-failed", why = why)
        } else {
            cx.emit(BotFormEvent::Save(Box::new(filled)));
            return;
        };
        self.go(Page::In(Section::General), window, cx);
        window.focus(&self.name.focus_handle(cx), cx);
        self.error = Some(error);
        cx.notify();
    }

    // ---- automations ----

    fn open_automation(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self
            .rows
            .iter()
            .enumerate()
            .filter(|(j, _)| Some(*j) != at)
            .map(|(_, r)| r.automation.name.clone())
            .collect();
        let editing = at.map(|i| self.rows[i].automation.clone());
        let enabled = editing.as_ref().is_none_or(|a| a.enabled);
        let bot = match self.name_text(cx) {
            n if n.is_empty() => t!("bots-form-this-bot").to_string(),
            n => n,
        };
        let repos = self.repos.iter().map(|r| r.name.clone()).collect();
        let linear = self.has_linear();
        let form = cx.new(|cx| {
            AutomationForm::new(bot, editing, taken, repos, linear, false, window, cx).embedded()
        });
        let sub = cx.subscribe_in(&form, window, |this, _, _: &FormEvent, window, cx| {
            this.go_in(Section::Automations, window, cx);
        });
        self.automation = Some(OpenRow {
            form,
            at,
            enabled,
            _sub: sub,
        });
        cx.notify();
    }

    /// Puts what the open automation says in the list and closes it. False
    /// when it says too little; it shows what is missing.
    fn settle_automation(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(open) = &self.automation else {
            return true;
        };
        let (at, enabled) = (open.at, open.enabled);
        let filled = match open.form.update(cx, |f, cx| f.settle(cx)) {
            Settled::Missing => return false,
            Settled::Empty => None,
            Settled::Ready(filled) => Some(filled),
        };
        if let Some(filled) = filled {
            match at {
                Some(i) => {
                    let r = &mut self.rows[i];
                    let was = r.automation.clone();
                    apply(&mut r.automation, filled);
                    r.automation.enabled = enabled;
                    r.changed |= r.automation != was;
                }
                None => {
                    let mut automation = Automation::new("", "", unix_now());
                    apply(&mut automation, filled);
                    automation.enabled = enabled;
                    self.rows.push(Row {
                        id: None,
                        automation,
                        changed: true,
                    });
                }
            }
        }
        self.automation = None;
        cx.notify();
        true
    }

    fn remove_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.automation.take().and_then(|o| o.at) {
            let row = self.rows.remove(i);
            self.removed.extend(row.id);
        }
        self.go(Page::In(Section::Automations), window, cx);
    }

    // ---- save as template ----

    fn save_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = Self::typed(&self.template_name, cx);
        let f = self.filled(cx);
        let saved = template::save(
            &store::root(),
            template::Template {
                title: title.clone(),
                line: Self::typed(&self.template_line, cx),
                name: f.name,
                identity: f.identity,
                picture: f.picture,
                autonomy: f.autonomy,
                agent: f.agent,
                automations: f.rows.into_iter().map(|r| r.automation).collect(),
            },
        );
        match saved {
            Ok(()) => {
                self.gallery.read(&store::root());
                self.go(Page::In(Section::General), window, cx);
                self.template_saved = Some(t!("bots-tpl-saved", template = title));
            }
            Err(why) => self.error = Some(t!("bots-auto-not-saved", why = why)),
        }
        cx.notify();
    }

    fn open_save_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settle_automation(cx) {
            return;
        }
        if Self::typed(&self.template_name, cx).is_empty() {
            let name = self.name_text(cx);
            self.template_name.update(cx, |i, cx| i.set_text(name, cx));
        }
        self.go(Page::SaveTemplate, window, cx);
    }

    // ---- the frame ----

    /// The dialog: `header`, then `left` and `body` side by side, then `foot`.
    fn frame(
        &self,
        title: SharedString,
        about: Option<SharedString>,
        body: AnyElement,
        foot: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let back = self.template.is_some() && self.page != Page::Templates;
        ui::modal_panel("bot-form", WIDTH, title.clone())
            .h(px(HEIGHT))
            .relative()
            .track_focus(&self.first)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    cx.stop_propagation();
                    this.step_back(window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(56.))
                    .pl(ui::sp(if back { 8. } else { 16. }))
                    .pr(ui::sp(12.))
                    .when(back, |d| {
                        d.child(
                            ui::icon_button(
                                "bot-form-back",
                                "arrow-left01",
                                14.,
                                t!("bots-form-back-templates"),
                            )
                            // action: none, back to the templates in this dialog.
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.leave(true, window, cx);
                                },
                            )),
                        )
                    })
                    .child(div().flex_none().ty(Type::Subtitle).child(title))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .children(about),
                    )
                    .child(
                        // action: none, closes this dialog.
                        ui::close_button("bot-form-close").on_click(
                            cx.listener(|this, _, window, cx| this.leave(false, window, cx)),
                        ),
                    ),
            )
            .child(line())
            .child(div().flex().flex_1().min_h_0().child(body))
            .child(line())
            .child(foot)
            .when_some(self.ask, |d, ask| d.child(self.render_ask(ask, cx)))
    }

    /// A question over the frame, which waits dimmed behind it.
    fn render_ask(&self, ask: Ask, cx: &mut Context<Self>) -> impl IntoElement {
        let bot = self.title(cx);
        let service = self.connect.open_name();
        let (title, body, stay, go) = match ask {
            Ask::Delete => (
                t!("bots-delete-title", bot = bot.as_ref()),
                t!("bots-delete-body"),
                t!("dialog-cancel"),
                t!("automations-delete"),
            ),
            Ask::SignOut => (
                t!("bots-connect-out-title", service = service.as_ref()),
                t!("bots-connect-out-body"),
                t!("dialog-cancel"),
                t!("bots-connect-sign-out"),
            ),
            Ask::Discard { .. } => (
                t!("bots-form-discard-title"),
                if self.editing.is_some() {
                    t!("bots-form-discard-body", bot = bot.as_ref())
                } else {
                    t!("bots-form-discard-new")
                },
                t!("bots-form-discard-stay"),
                t!("bots-form-discard-yes"),
            ),
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.5))
            .child(
                ui::modal_panel("bot-form-ask", 380., title.clone())
                    .gap(ui::sp(8.))
                    .p(ui::sp(16.))
                    .child(div().ty(Type::Subtitle).child(title))
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_muted())
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(ui::sp(8.))
                            .pt(ui::sp(8.))
                            .child(
                                ui::button("bot-form-ask-no", stay, ButtonKind::Ghost, true)
                                    // action: none, back to the form.
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.ask = None;
                                        window.focus(&this.first, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::button("bot-form-ask-yes", go, ButtonKind::Danger, true)
                                    // action: none, the same as `arakun bot delete`,
                                    // or leaves this dialog.
                                    .on_click(cx.listener(move |this, _, window, cx| match ask {
                                        Ask::Delete => cx.emit(BotFormEvent::Delete),
                                        Ask::SignOut => this.sign_out(window, cx),
                                        Ask::Discard { to_templates } => {
                                            this.discard(to_templates, window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
    }

    fn title(&self, cx: &App) -> SharedString {
        match &self.editing {
            Some(_) => match self.name_text(cx) {
                n if n.is_empty() => t!("bots-form-this-bot"),
                n => n.into(),
            },
            None => t!("bots-new-title"),
        }
    }

    /// What a part says of itself in the list, without opening it.
    fn value(&self, s: Section) -> Option<SharedString> {
        match s {
            Section::General | Section::Memory => None,
            Section::Permissions => Some(match self.autonomy.preset() {
                Some(p) => preset_label(p),
                None => t!("bots-alone-custom"),
            }),
            Section::Repositories => Some(self.repos.len().to_string().into()),
            Section::Connections => Some(self.connected().to_string().into()),
            Section::Automations => {
                let on = self.rows.iter().filter(|r| r.automation.enabled).count();
                Some(on.to_string().into())
            }
            Section::Agent => Some(match agent::model_name(&self.agent) {
                Some(model) => model.into(),
                None => self.agent_kind().label().into(),
            }),
            Section::Notifications => {
                let n = &self.notifications;
                let on = [n.waiting_on_you, n.could_not_finish, n.finished];
                Some(on.iter().filter(|on| **on).count().to_string().into())
            }
        }
    }

    fn render_nav(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("bot-form-parts")
            .role(gpui::Role::TabList)
            .aria_label(self.title(cx))
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                let editing = this.editing.is_some();
                let there = |s: &&Section| editing || !s.only_in_settings();
                let shown = Section::ALL.iter().filter(there).count();
                let Page::In(now) = this.page else {
                    return;
                };
                let next = match ev.keystroke.key.as_str() {
                    "down" => (now as usize + 1) % shown,
                    "up" => (now as usize + shown - 1) % shown,
                    _ => return,
                };
                cx.stop_propagation();
                this.go_in(Section::ALL[next], window, cx);
            }));
        for (i, s) in Section::ALL.into_iter().enumerate() {
            if s.only_in_settings() && self.editing.is_none() {
                continue;
            }
            let on = self.page == Page::In(s);
            let value = self.value(s);
            let says = match &value {
                Some(v) => format!("{}, {v}", s.label()),
                None => s.label().to_string(),
            };
            list = list.child(
                div()
                    .id(("bot-form-part", i))
                    .map(|d| ui::labelled(d, gpui::Role::Tab, says))
                    .aria_selected(on)
                    .track_focus(&self.nav[i])
                    .map(ui::focusable)
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(34.))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS))
                    .cursor_pointer()
                    .ty(Type::Body)
                    .map(|d| match on {
                        true => d
                            .bg(theme::fill_selected())
                            .font_weight(FontWeight::SEMIBOLD),
                        false => d
                            .text_color(theme::text_muted())
                            .hover(|d| d.bg(theme::fill_hover())),
                    })
                    .child(icon(s.icon(), 14.).text_color(theme::text_subtle()))
                    .child(div().flex_1().min_w_0().truncate().child(s.label()))
                    .when_some(value.filter(|_| !narrow), |d, v| {
                        d.child(
                            quiet(v)
                                .flex_none()
                                .max_w(px(92.))
                                .truncate()
                                .font_weight(FontWeight::NORMAL),
                        )
                    })
                    // action: none, another part of this dialog.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go_in(s, window, cx);
                    })),
            );
        }
        let deed = |id: &'static str, icon_name: &'static str, label: SharedString, on: bool| {
            div()
                .id(id)
                .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
                .map(ui::focusable)
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .h(px(32.))
                .px(ui::sp(8.))
                .rounded(ui::rad(ui::RADIUS))
                .cursor_pointer()
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .when(on, |d| {
                    d.bg(theme::fill_selected()).text_color(theme::text())
                })
                .hover(|d| d.bg(theme::fill_hover()))
                .child(icon(icon_name, 14.).text_color(theme::text_subtle()))
                .child(label)
        };
        let active = self.editing.as_ref().map(|b| b.active);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(if narrow { 160. } else { NAV }))
            .h_full()
            .px(ui::sp(8.))
            .py(ui::sp(12.))
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(list)
            .child(div().flex_1().min_h(px(8.)))
            .child(line())
            .child(
                deed(
                    "bot-form-as-template",
                    "star",
                    t!("bots-tpl-save-as"),
                    self.page == Page::SaveTemplate,
                )
                .mt(ui::sp(8.))
                // action: none, another page of this dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_save_template(window, cx);
                })),
            )
            .when_some(active, |d, active| {
                let label = if active {
                    t!("bots-form-turn-off")
                } else {
                    t!("bots-form-turn-on")
                };
                let power = if active { "pause" } else { "play" };
                d.child(
                    deed("bot-form-active", power, label, false)
                        // action: none, the same as `arakun bot on` and `off`.
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(BotFormEvent::Active(!active));
                        })),
                )
                .child(
                    deed("bot-form-delete", "delete02", t!("bots-form-delete"), false)
                        .text_color(theme::error())
                        // action: none, asks over this dialog.
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.ask = Some(Ask::Delete);
                            window.focus(&this.first, cx);
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// The row under the frame: what is worth knowing at the left, then the
    /// buttons.
    fn foot(&self, says: SharedString, buttons: Vec<AnyElement>) -> AnyElement {
        let (says, color) = match (&self.error, &self.template_saved) {
            (Some(e), _) => (e.clone(), theme::error().into()),
            (None, Some(saved)) => (saved.clone(), theme::text()),
            (None, None) => (says, theme::text_subtle()),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(56.))
            .px(ui::sp(16.))
            .child(small(says, color).flex_1().min_w_0().line_clamp(2))
            .children(buttons)
            .into_any_element()
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::button(
            "bot-form-cancel",
            t!("dialog-cancel"),
            ButtonKind::Outline,
            true,
        )
        // action: none, closes this dialog or its page.
        .on_click(cx.listener(|this, _, window, cx| {
            if this.page == Page::SaveTemplate {
                this.go(Page::In(Section::General), window, cx);
            } else {
                this.leave(false, window, cx);
            }
        }))
        .into_any_element()
    }

    fn render_foot(&self, cx: &mut Context<Self>) -> AnyElement {
        let cancel = self.cancel_button(cx);
        if self.page == Page::SaveTemplate {
            let ready = !Self::typed(&self.template_name, cx).is_empty();
            let save = ui::button(
                "bot-form-template-save",
                t!("bots-tpl-save"),
                ButtonKind::Primary,
                ready,
            )
            // action: none, saves it on this computer.
            .on_click(cx.listener(|this, _, window, cx| this.save_template(window, cx)));
            return self.foot(t!("bots-tpl-here"), vec![cancel, save.into_any_element()]);
        }
        let name = self.name_text(cx);
        let label = match (&self.editing, name.is_empty()) {
            (Some(_), _) => t!("bots-auto-save"),
            (None, true) => t!("bots-new-create"),
            (None, false) => t!("bots-form-create", bot = name.as_str()),
        };
        let ready = !name.is_empty() && self.cloning.is_none();
        let save = ui::button("bot-form-save", label, ButtonKind::Primary, ready)
            .font_weight(FontWeight::SEMIBOLD)
            // action: none, the same as `arakun bot create` and `set`.
            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)));
        self.foot(
            t!("bots-form-while-open"),
            vec![cancel, save.into_any_element()],
        )
    }

    // ---- the parts ----

    fn render_general(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(labelled(
                t!("bots-new-name"),
                ui::field().child(self.name.clone()),
            ))
            .child(labelled(t!("bots-new-for"), rows_field(&self.identity)))
            .child(self.render_look(cx))
    }

    fn render_permissions(&self, cx: &mut Context<Self>) -> gpui::Div {
        let now = self.autonomy.preset();
        let mut choices = ui::segmented().self_start();
        for (i, p) in Preset::ALL.into_iter().enumerate() {
            choices = choices.child(
                ui::segment(("bot-form-alone", i), None, preset_label(p), now == Some(p))
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.autonomy = Autonomy::of(p);
                        cx.notify();
                    })),
            );
        }
        // What acts without asking is said in the color that calls for a look.
        let color = if now == Some(Preset::OnItsOwn) {
            theme::attention().into()
        } else {
            theme::text_muted()
        };
        let mut table = div().flex().flex_col().mt(ui::sp(8.));
        for (i, act) in Act::ALL.into_iter().enumerate() {
            let label = act_label(act);
            let mut levels = ui::segmented();
            for (j, level) in Level::ALL.into_iter().enumerate() {
                let on = self.autonomy.get(act) == level;
                let says = format!("{label}: {}", level_label(level));
                levels = levels.child(
                    ui::segment(("bot-alone", i * 3 + j), None, level_label(level), on)
                        .aria_label(says)
                        // action: none, a choice in this dialog.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.autonomy.set(act, level);
                            cx.notify();
                        })),
                );
            }
            table = table.child(line()).child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .h(px(42.))
                    .child(div().flex_1().min_w_0().ty(Type::Body).child(label))
                    .child(levels),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(labelled(t!("bots-form-alone"), choices))
            .child(
                div()
                    .ty(Type::Body)
                    .text_color(color)
                    .child(preset_line(now)),
            )
            .child(table.child(line()))
            .child(quiet(t!("bots-form-alone-how")).pt(ui::sp(4.)))
    }

    /// The parts that are a list: what it is, a button that adds, the rows.
    fn list_head(
        &self,
        title: SharedString,
        about: SharedString,
        add: impl IntoElement,
    ) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .pb(ui::sp(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::sp(2.))
                    .child(
                        div()
                            .ty(Type::Body)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(quiet(about)),
            )
            .child(add)
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let now = unix_now();
        let add = ui::button_with(
            "bot-form-auto-new",
            Some("add01"),
            t!("bots-auto-new"),
            ButtonKind::Outline,
            true,
        )
        // action: none, opens it in this dialog.
        .on_click(cx.listener(|this, _, window, cx| this.open_automation(None, window, cx)));
        let mut col = div().flex().flex_col().child(self.list_head(
            t!("bots-form-autos-head"),
            t!("bots-form-autos-about"),
            add,
        ));
        for (i, r) in self.rows.iter().enumerate() {
            let a = &r.automation;
            let when = when_line(a, now);
            col = col.child(line()).child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(
                        div()
                            .id(("bot-form-auto", i))
                            .map(|d| {
                                ui::labelled(d, gpui::Role::Button, format!("{}, {when}", a.name))
                            })
                            .map(ui::focusable)
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .py(ui::sp(8.))
                            .cursor_pointer()
                            .when(!a.enabled, |d| d.text_color(theme::text_subtle()))
                            .hover(|d| d.text_color(theme::content()))
                            .child(div().truncate().ty(Type::Body).child(a.name.clone()))
                            .child(quiet(when.into()).truncate())
                            // action: none, opens it in this dialog.
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_automation(Some(i), window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(("bot-form-auto-on", i))
                            .map(|d| ui::labelled(d, gpui::Role::Switch, a.name.clone()))
                            .aria_toggled(ui::toggled(a.enabled))
                            .map(ui::focusable)
                            .cursor_pointer()
                            .rounded_full()
                            .child(ui::switch(a.enabled))
                            // action: none, a choice in this dialog.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let r = &mut this.rows[i];
                                r.automation.enabled = !r.automation.enabled;
                                r.changed = true;
                                cx.notify();
                            })),
                    )
                    .child(icon("arrow-right01", 12.).text_color(theme::text_faint())),
            );
        }
        let cap = |n: Option<u16>| match n {
            Some(n) => n.to_string().into(),
            None => t!("bots-form-limit-none"),
        };
        let choices = self.limits(
            "bot-form-runs",
            &RUNS,
            self.max_runs,
            cap,
            |f, n| {
                f.max_runs = n;
            },
            cx,
        );
        col.when(!self.rows.is_empty(), |d| d.child(line())).child(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(6.))
                .pt(ui::sp(16.))
                .child(labelled(t!("bots-form-runs"), choices))
                .child(quiet(t!("bots-form-runs-line"))),
        )
    }

    /// The days a task may go without news before it goes back to Up next.
    fn render_stale(&self, cx: &mut Context<Self>) -> gpui::Div {
        let days = |n: Option<u8>| match n {
            Some(n) => t!("bots-form-stale-days", count = n),
            None => t!("bots-form-stale-never"),
        };
        let all = record::STALE_CHOICES;
        let choices = self.limits(
            "bot-form-stale",
            &all,
            self.stale_after,
            days,
            |f, n| {
                f.stale_after = n;
            },
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .child(labelled(t!("bots-form-stale"), choices))
            .child(quiet(t!("bots-form-stale-line")))
    }

    /// `all` to choose from, and none at the end. What a command set to
    /// something else shows among them.
    fn limits<N: Copy + Ord + 'static>(
        &self,
        id: &'static str,
        all: &[N],
        now: Option<N>,
        label: impl Fn(Option<N>) -> SharedString,
        set: fn(&mut Self, Option<N>),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut all = all.to_vec();
        all.extend(now);
        all.sort_unstable();
        all.dedup();
        let mut row = ui::segmented().self_start();
        for (i, n) in all.into_iter().map(Some).chain([None]).enumerate() {
            row = row.child(
                ui::segment((id, i), None, label(n), n == now)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(this, n);
                        cx.notify();
                    })),
            );
        }
        row
    }

    fn render_open_row(&self, open: &OpenRow, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        ui::button_with(
                            "bot-form-auto-back",
                            Some("arrow-left01"),
                            t!("bots-auto-title"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .ml(px(-8.))
                        // action: none, back to the list in this dialog.
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.go_in(Section::Automations, window, cx);
                        })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("bot-form-auto-enabled")
                            .map(|d| {
                                ui::labelled(d, gpui::Role::Switch, t!("bots-form-auto-enabled"))
                            })
                            .aria_toggled(ui::toggled(open.enabled))
                            .map(ui::focusable)
                            .cursor_pointer()
                            .rounded_full()
                            .child(ui::switch(open.enabled))
                            // action: none, a choice in this dialog.
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(o) = &mut this.automation {
                                    o.enabled = !o.enabled;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::icon_button(
                            "bot-form-auto-out",
                            "delete02",
                            14.,
                            t!("bots-form-auto-delete"),
                        )
                        // action: none, takes it out in this dialog.
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.remove_open(window, cx);
                        })),
                    ),
            )
            .child(open.form.clone())
    }

    fn render_notices(&self, cx: &mut Context<Self>) -> gpui::Div {
        type Which = fn(&mut Notifications) -> &mut bool;
        let bot = self.title(cx);
        let n = &self.notifications;
        let rows: [(&'static str, SharedString, SharedString, bool, Which); 3] = [
            (
                "bot-notice-needs-you",
                t!("bots-notice-needs-you"),
                t!("bots-notice-needs-you-line"),
                n.waiting_on_you,
                |n| &mut n.waiting_on_you,
            ),
            (
                "bot-notice-failed",
                t!("bots-notice-failed"),
                t!("bots-notice-failed-line"),
                n.could_not_finish,
                |n| &mut n.could_not_finish,
            ),
            (
                "bot-notice-finished",
                t!("bots-notice-finished"),
                t!("bots-notice-finished-line"),
                n.finished,
                |n| &mut n.finished,
            ),
        ];
        let mut col = div().flex().flex_col().gap(ui::sp(16.)).child(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(4.))
                .child(
                    div()
                        .ty(Type::Body)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t!("bots-notice-title", bot = bot.as_ref())),
                )
                .child(quiet(t!("bots-notice-where"))),
        );
        for (id, label, about, on, which) in rows {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().ty(Type::Body).child(label.clone()))
                            .child(quiet(about)),
                    )
                    .child(
                        div()
                            .id(id)
                            .map(|d| ui::labelled(d, gpui::Role::Switch, label))
                            .aria_toggled(ui::toggled(on))
                            .map(ui::focusable)
                            .cursor_pointer()
                            .rounded_full()
                            .child(ui::switch(on))
                            // action: none, a choice in this dialog.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let on = which(&mut this.notifications);
                                *on = !*on;
                                this.notifications.mute = false;
                                cx.notify();
                            })),
                    ),
            );
        }
        col.child(line())
            .child(quiet(t!("bots-notice-off", bot = bot.as_ref())))
            .child(self.render_stale(cx))
    }

    fn render_memory(&self, notes: &Notes, cx: &mut Context<Self>) -> gpui::Div {
        let bot = self.title(cx);
        let empty =
            notes.memory.read(cx).text().is_empty() && notes.soul.read(cx).text().is_empty();
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(labelled(
                t!("bots-form-remembers"),
                rows_field(&notes.memory),
            ))
            .child(labelled(t!("bots-form-works"), rows_field(&notes.soul)))
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(
                        ui::button(
                            "bot-form-folder",
                            t!("bots-open-folder"),
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, shows its folder in the file manager.
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(BotFormEvent::OpenFolder))),
                    )
                    .child(
                        ui::button(
                            "bot-form-forget",
                            t!("bots-form-forget"),
                            ButtonKind::Danger,
                            !empty,
                        )
                        // action: none, empties the fields; Save keeps it.
                        .on_click(cx.listener(|this, _, _, cx| {
                            let fields = this.notes.iter().flat_map(|n| [&n.memory, &n.soul]);
                            for field in fields.cloned().collect::<Vec<_>>() {
                                field.update(cx, |i, cx| i.clear(cx));
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(quiet(t!("bots-form-memory-how", bot = bot.as_ref())))
    }

    fn render_save_template(&self, cx: &mut Context<Self>) -> gpui::Div {
        let title = Self::typed(&self.template_name, cx);
        let bot = match self.name_text(cx) {
            n if n.is_empty() => t!("bots-form-this-bot"),
            n => n.into(),
        };
        let column = |label: SharedString, what: Vec<SharedString>, color: gpui::Hsla| {
            let mut col = div()
                .flex()
                .flex_col()
                .flex_1()
                .gap(ui::sp(4.))
                .child(quiet(label).pb(ui::sp(4.)));
            for w in what {
                col = col.child(div().ty(Type::Body).text_color(color).child(w));
            }
            col
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(labelled(
                t!("bots-tpl-name"),
                ui::field().child(self.template_name.clone()),
            ))
            .when(self.gallery.has_mine(&title), |d| {
                d.child(small(
                    t!("bots-tpl-replaces", template = title.as_str()),
                    theme::attention().into(),
                ))
            })
            .child(labelled(
                t!("bots-tpl-line"),
                ui::field().child(self.template_line.clone()),
            ))
            .child(line())
            .child(
                div()
                    .flex()
                    .gap(ui::sp(24.))
                    .child(column(
                        t!("bots-tpl-goes"),
                        vec![
                            t!("bots-new-for"),
                            t!("bots-tpl-goes-look"),
                            t!("bots-form-permissions"),
                            t!("bots-auto-title"),
                            t!("bots-form-agent"),
                        ],
                        theme::text(),
                    ))
                    .child(column(
                        t!("bots-tpl-stays", bot = bot.as_ref()),
                        vec![
                            t!("bots-form-memory"),
                            t!("bots-tab-queue"),
                            t!("bots-tab-chats"),
                            t!("bots-auto-repos"),
                            t!("bots-form-connections"),
                        ],
                        theme::text_subtle(),
                    )),
            )
    }

    fn render_form(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let narrow = window.viewport_size().width < px(NARROW);
        let page = match (self.page, &self.automation, &self.notes) {
            (Page::SaveTemplate, ..) => self.render_save_template(cx),
            (Page::In(Section::Permissions), ..) => self.render_permissions(cx),
            (Page::In(Section::Repositories), ..) => self.render_repos(cx),
            (Page::In(Section::Connections), ..) if self.connect.adding => {
                self.render_add_service(cx)
            }
            (Page::In(Section::Connections), ..) => self.render_connections(cx),
            (Page::In(Section::Automations), Some(open), _) => self.render_open_row(open, cx),
            (Page::In(Section::Automations), None, _) => self.render_rows(cx),
            (Page::In(Section::Agent), ..) => self.render_agent(cx),
            (Page::In(Section::Notifications), ..) => self.render_notices(cx),
            (Page::In(Section::Memory), _, Some(notes)) => self.render_memory(notes, cx),
            _ => self.render_general(cx),
        };
        let key = match self.page {
            Page::In(s) => s as usize,
            _ => Section::ALL.len(),
        };
        let body = div()
            .flex()
            .size_full()
            .child(self.render_nav(narrow, cx))
            .child(
                // Its own id for each part, so each keeps its own scroll.
                div()
                    .id((
                        "bot-form-body",
                        key + usize::from(self.automation.is_some()) * 10
                            + usize::from(self.connect.adding) * 20,
                    ))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(ui::sp(24.))
                    .py(ui::sp(16.))
                    .child(page),
            );
        let about = match (&self.editing, &self.template) {
            (Some(_), _) => Some(t!("bots-form-settings")),
            (None, Some(t)) => Some(t!("bots-form-from", template = t.as_ref())),
            (None, None) => None,
        };
        let foot = self.render_foot(cx);
        self.frame(self.title(cx), about, body.into_any_element(), foot, cx)
    }
}

impl Focusable for BotForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.first.clone()
    }
}

impl Render for BotForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.connect.focus_key) {
            window.focus(&self.connect.key.focus_handle(cx), cx);
        }
        match self.page {
            Page::Templates => self.render_gallery(cx),
            _ => self.render_form(window, cx),
        }
    }
}

/// Saves what the form says of `bot`, or makes it. Blocking, and quick.
fn save(root: &std::path::Path, bot: Option<&str>, f: &Filled) -> Result<Bot, String> {
    let now = unix_now();
    // Checked before the bot is made, so a wrong automation makes none.
    let mut all = bot.map_or_else(Automations::default, |id| {
        store::automations(root, id).load()
    });
    put_rows(&mut all, f, now)?;
    let id = match bot {
        Some(id) => id.to_string(),
        None => store::create(root, &f.name, &f.identity, now)?.id,
    };
    let saved = store::change(root, &id, |b| {
        b.name.clone_from(&f.name);
        b.identity.clone_from(&f.identity);
        b.picture = f.picture.clone();
        b.autonomy = f.autonomy;
        b.repos.clone_from(&f.repos);
        b.connections.clone_from(&f.connections);
        b.agent = f.agent.clone();
        b.max_runs_a_day = f.max_runs;
        b.stale_after = f.stale_after;
        b.notifications = f.notifications.clone();
    })?;
    store::automations(root, &id)
        .edit(|all| {
            let done = put_rows(all, f, now);
            (done.is_ok(), done)
        })
        .map_err(|e| e.to_string())??;
    for n in f.notes.iter().filter(|n| n.now != n.was) {
        // The bot may have written there while the form was open.
        if read_note(root, &id, n.file) != n.was {
            return Err(t!("bots-form-memory-moved", bot = saved.name.as_str()).to_string());
        }
        let text = match n.now.as_str() {
            "" => String::new(),
            some => format!("{some}\n"),
        };
        crate::durable::write(&store::dir(root, &id).join(n.file), text.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(saved)
}

/// The projects of `list` that are on GitHub. Blocking.
fn on_github(list: Vec<(PathBuf, Known)>) -> Vec<Known> {
    let repo_at = |dir: &std::path::Path| {
        crate::branches::github_repo(dir).or_else(|| {
            let url = crate::git::read(dir, &["remote", "get-url", "origin"]).ok()?;
            let source = crate::clone_source::parse_clone_source(url.trim())?;
            source.on_github.then(|| source.label.to_string())
        })
    };
    list.into_iter()
        .filter_map(|(path, known)| {
            let repo = Repo {
                name: repo_at(&path)?,
                path: Some(path),
            };
            Some(Known { repo, ..known })
        })
        .collect()
}

impl Shell {
    /// Opens New bot, empty or on the templates. Create makes the bot and
    /// starts it: its Home Chat gets its first turn without a message from the
    /// person.
    pub(super) fn open_new_bot(
        &mut self,
        from_templates: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::settings::bots() {
            crate::settings_view::start_on_setting(crate::settings_registry::Id::Bots);
            return self.open_settings(window, cx);
        }
        self.show_bot_form(None, from_templates, window, cx);
    }

    /// Opens the settings of `bot`.
    pub(super) fn open_bot_settings(
        &mut self,
        bot: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_bot_form(Some(bot), false, window, cx);
    }

    /// A click beside the bot form asks what the form asks before it closes.
    /// False when the open dialog is another.
    pub(super) fn leave_bot_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((super::Modal::Session(view), _)) = &self.modal else {
            return false;
        };
        let Ok(form) = view.clone().downcast::<BotForm>() else {
            return false;
        };
        form.update(cx, |f, cx| f.leave(false, window, cx));
        true
    }

    fn show_bot_form(
        &mut self,
        bot: Option<&str>,
        from_templates: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_goes_in = None;
        let editing = match bot {
            None => None,
            Some(id) => match self.bots.iter().find(|l| l.bot.id == id) {
                Some(l) => Some((l.bot.clone(), l.automations.clone())),
                None => return,
            },
        };
        let others = self
            .bots
            .iter()
            .filter(|l| Some(l.bot.id.as_str()) != bot)
            .map(|l| Other {
                name: l.bot.name.clone(),
                picture: l.bot.picture.clone(),
                active: l.bot.active,
                listens: Source::wanted(&l.automations.list, &l.bot.repo_names())
                    .into_iter()
                    .collect(),
            })
            .collect();
        let projects: Vec<(PathBuf, Known)> = self
            .projects
            .iter()
            .filter(|p| !p.is_space() && !crate::model::Remote::is_path(&p.path))
            .map(|p| {
                let known = Known {
                    repo: Repo {
                        name: String::new(),
                        path: None,
                    },
                    name: p.name.clone(),
                    image: p.icon_file().map(std::path::Path::to_path_buf),
                    bits: p.icon,
                    color: p.logo,
                };
                (p.path.clone(), known)
            })
            .collect();
        let here = self
            .projects
            .get(self.active_project)
            .map(|p| p.path.clone());
        let form = cx.new(|cx| BotForm::new(editing, others, here, from_templates, window, cx));
        form.update(cx, |_, cx| {
            cx.spawn(async move |this, cx| {
                let known = cx
                    .background_spawn(async move { on_github(projects) })
                    .await;
                let _ = this.update(cx, |this, cx| this.set_known(known, cx));
            })
            .detach();
        });
        let bot = bot.map(str::to_string);
        let sub = cx.subscribe_in(&form, window, move |this, form, ev, window, cx| match ev {
            BotFormEvent::Save(filled) => match save(&store::root(), bot.as_deref(), filled) {
                Ok(saved) => {
                    let was = this.listed_bot(&saved.id).map(|l| l.bot.agent.clone());
                    this.close_modal(window, cx);
                    this.bots_changed(cx);
                    if bot.is_some() {
                        this.bot_renamed(&saved, cx);
                        if was.is_none_or(|was| was != saved.agent) {
                            this.bot_agent_changed(&saved, cx);
                        }
                    } else {
                        this.put_new(&Entry::Bot(saved.id.clone()), cx);
                        // Empty: it begins with what the person writes.
                        if let Err(e) = this.open_home_chat(&saved, false, "", window, cx) {
                            eprintln!("arakun: {e}");
                        }
                    }
                }
                Err(why) => form.update(cx, |d, cx| d.failed(why, cx)),
            },
            BotFormEvent::Active(on) => {
                let done = bot
                    .as_deref()
                    .map(|id| store::change(&store::root(), id, |b| b.active = *on));
                match done {
                    Some(Err(why)) => form.update(cx, |d, cx| d.failed(why, cx)),
                    _ => {
                        this.close_modal(window, cx);
                        this.bots_changed(cx);
                    }
                }
            }
            BotFormEvent::Delete => {
                this.close_modal(window, cx);
                if let Some(id) = &bot {
                    this.delete_bot(id, window, cx);
                }
            }
            BotFormEvent::OpenFolder => {
                if let Some(id) = &bot {
                    cx.open_with_system(&store::dir(&store::root(), id));
                }
            }
            BotFormEvent::Dismissed => this.close_modal(window, cx),
        });
        self.modal = Some((super::Modal::Session(form.into()), sub));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::event::{Kind, Trigger};

    fn row(name: &str, on: &str) -> Row {
        let mut automation = Automation::new(name, "do it", 1);
        automation.on = vec![Trigger::parse(on).unwrap()];
        Row {
            id: None,
            automation,
            changed: true,
        }
    }

    fn filled(name: &str, rows: Vec<Row>) -> Filled {
        Filled {
            name: name.into(),
            identity: "Looks after PRs".into(),
            picture: Picture::for_name(name, &[]),
            autonomy: Autonomy::of(Preset::OnlyTell),
            repos: vec![Repo {
                name: "a/b".into(),
                path: None,
            }],
            connections: vec![Connection {
                service: "arakun:notion".into(),
                access: crate::bots::service::Access::Read,
            }],
            notifications: Notifications::default(),
            agent: Agent {
                kind: "codex".into(),
                ..Agent::default()
            },
            max_runs: Some(5),
            stale_after: None,
            rows,
            removed: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arakun-bot-form-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn what_the_form_says_is_what_the_bot_is() {
        let root = scratch("says");
        let bot = save(
            &root,
            None,
            &filled("Pip", vec![row("Checks", "ci_failed")]),
        )
        .unwrap();
        assert_eq!((bot.id.as_str(), bot.agent.kind.as_str()), ("pip", "codex"));
        assert_eq!(bot.autonomy.preset(), Some(Preset::OnlyTell));
        assert_eq!((bot.max_runs_a_day, bot.stale_after), (Some(5), None));
        assert_eq!(bot.repo_names(), ["a/b"]);
        assert_eq!(bot.connections, filled("Pip", Vec::new()).connections);
        let all = store::automations(&root, "pip").load();
        assert_eq!(all.list.len(), 1);

        // Renamed, one automation out and another in; the folder stays.
        let mut f = filled("Luna", vec![row("Reviews", "review")]);
        f.removed = vec![all.list[0].id];
        let bot = save(&root, Some("pip"), &f).unwrap();
        assert_eq!((bot.id.as_str(), bot.name.as_str()), ("pip", "Luna"));
        let all = store::automations(&root, "pip").load();
        let names: Vec<_> = all.list.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Reviews"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_the_bot_wrote_meanwhile_is_not_written_over() {
        let root = scratch("memory");
        save(&root, None, &filled("Pip", Vec::new())).unwrap();
        let file = store::dir(&root, "pip").join(store::MEMORY);
        std::fs::write(&file, "- One\r\n- Two\n").unwrap();
        let mut f = filled("Pip", Vec::new());
        f.notes = vec![Note {
            file: store::MEMORY,
            was: read_note(&root, "pip", store::MEMORY),
            now: "- One".into(),
        }];
        save(&root, Some("pip"), &f).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "- One\n");
        std::fs::write(&file, "- One\n- Three\n").unwrap();
        f.notes[0].was = "- One".into();
        f.notes[0].now = String::new();
        assert!(save(&root, Some("pip"), &f).is_err());
        assert_eq!(read_note(&root, "pip", store::MEMORY), "- One\n- Three");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finding_where_a_repository_is_changes_nothing() {
        let was = filled("Pip", Vec::new());
        let mut now = was.clone();
        now.repos[0].path = Some("/code/b".into());
        assert!(now.says(&was));
        now.repos.clear();
        assert!(!now.says(&was));
    }

    #[test]
    fn a_wrong_automation_makes_no_bot() {
        let root = scratch("wrong");
        let f = filled("Pip", vec![row("Same", "ci_failed"), row("same", "review")]);
        assert!(save(&root, None, &f).is_err());
        assert!(store::list(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_the_person_did_not_touch_stays_as_the_bot_left_it() {
        let mut all = Automations::default();
        let id = all.add(row("Checks", "ci_failed").automation, 1).unwrap();
        let mut old = Row {
            id: Some(id),
            automation: all.get(id).unwrap().clone(),
            changed: false,
        };
        all.update(id, 2, |a| a.prompt = "the bot's new words".into())
            .unwrap();
        put_rows(&mut all, &filled("Pip", vec![old.clone()]), 3).unwrap();
        assert_eq!(all.get(id).unwrap().prompt, "the bot's new words");
        // Turned off in the form, it is off; one gone meanwhile is not
        // brought back.
        old.changed = true;
        old.automation.enabled = false;
        put_rows(&mut all, &filled("Pip", vec![old.clone()]), 4).unwrap();
        assert!(!all.get(id).unwrap().enabled);
        all.remove(id);
        put_rows(&mut all, &filled("Pip", vec![old]), 5).unwrap();
        assert!(all.list.is_empty());
    }

    #[test]
    fn two_bots_on_one_repository_are_told_apart_from_two_bots() {
        let other = |active| Other {
            name: "Pip".into(),
            picture: Picture::default(),
            active,
            listens: vec![Source::Repo("a/b".into())],
        };
        let rows = [row("Checks", Kind::CiFailed.word())];
        assert_eq!(also_there(&[other(true)], &rows, "A/b"), ["Pip"]);
        assert!(also_there(&[other(false)], &rows, "a/b").is_empty());
        assert!(also_there(&[other(true)], &rows, "a/c").is_empty());
        // Nothing here listens, so there is nothing to clash.
        assert!(also_there(&[other(true)], &[], "a/b").is_empty());
    }

    #[test]
    fn every_agent_offered_can_be_held() {
        let list = agents("claude");
        assert!(list.contains(&AgentKind::Claude) && list.contains(&AgentKind::Codex));
        assert!(!list.contains(&AgentKind::WorkersAi));
    }
}
