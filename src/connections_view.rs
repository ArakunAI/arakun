//! Settings › Connections: every connection, how it stands, and the one thing
//! that fixes it. [`Connections`] keeps the answers and the sign-ins being
//! waited for, and lives with the shell, so a terminal sign-in that closes
//! Settings is still waited for. [`Page`] draws them.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, Focusable, FontWeight, Render, Role, SharedString,
    Subscription, Window, div, px,
};

use crate::agent::auth::How;
use crate::connection::agents::key_form;
use crate::connection::{
    Connection, Form, Group, Install, Registry, SignIn, SignOut, Status, WAIT, Watch,
};
use crate::input::{InputEvent, TextInput};
use crate::settings_view::AccountAction;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Tone, Type, Typography as _};

/// How long the checks of every connection may take together.
pub const CHECK_LIMIT: Duration = Duration::from_secs(5);

/// How long a first check runs before its rows say "Checking": most finish
/// sooner, and a flash of it reads as a glitch.
const SLOW: Duration = Duration::from_millis(400);

/// The groups, in the order the page lists them.
pub const GROUPS: [Group; 3] = [Group::Agents, Group::Code, Group::Services];

pub fn group_title(group: Group) -> SharedString {
    match group {
        Group::Agents => t!("connections-group-agents"),
        Group::Code => t!("connections-group-code"),
        Group::Services => t!("connections-group-services"),
    }
}

/// The mark beside a row's status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Nothing for the person to do from here.
    Quiet,
    Ready,
    /// The person has something to do.
    Needs,
    Waiting,
    Failed,
}

/// What a row's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SignIn,
    SetUp,
    Install,
    /// Checks again.
    Check,
    /// Starts the sign-in again.
    Retry,
    SignOut,
    /// Stops waiting for a sign-in.
    Cancel,
}

impl Action {
    pub fn label(self) -> SharedString {
        match self {
            Action::SignIn => t!("connections-sign-in"),
            Action::SetUp => t!("connections-set-up"),
            Action::Install => t!("connections-install"),
            Action::Check | Action::Retry => t!("connections-try-again"),
            Action::SignOut => t!("connections-sign-out"),
            Action::Cancel => t!("connections-cancel"),
        }
    }

    /// Whether it starts the connection's sign-in.
    fn signs_in(self) -> bool {
        matches!(self, Action::SignIn | Action::SetUp | Action::Retry)
    }
}

/// What a connection can do, read off the UI thread with its check: an
/// agent's `sign_in` may look for its program or read the keyring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offers {
    pub sign_in: bool,
    pub sign_out: bool,
}

/// How a row reads: its mark and status line, its action, and a quiet one
/// beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub mark: Mark,
    pub line: SharedString,
    pub action: Option<Action>,
    pub quiet: Option<Action>,
}

/// The row for a connection that stands at `status` (`None` before its first
/// check), with a sign-in maybe being waited for. `slow`: the first check
/// has taken long enough to say so.
pub fn row(status: Option<&Status>, watch: Option<&Watch>, offers: Offers, slow: bool) -> Row {
    let ready = status.is_some_and(Status::is_ready);
    if let Some(w) = watch {
        if w.waiting() {
            return Row {
                mark: Mark::Waiting,
                line: t!("connections-waiting"),
                action: None,
                quiet: Some(Action::Cancel),
            };
        }
        if w.state() == crate::connection::Waited::TimedOut && !w.outdated(ready) {
            return Row {
                mark: Mark::Failed,
                line: t!(
                    "connections-timed-out",
                    minutes = (WAIT.as_secs() / 60) as i64
                ),
                action: offers.sign_in.then_some(Action::Retry),
                quiet: None,
            };
        }
    }
    let sign_in = |a: Action| offers.sign_in.then_some(a);
    let sign_out = offers.sign_out.then_some(Action::SignOut);
    let (mark, line, action, quiet) = match status {
        None => (
            Mark::Quiet,
            if slow {
                t!("connections-checking")
            } else {
                SharedString::default()
            },
            None,
            None,
        ),
        Some(Status::Ready { who }) => (
            Mark::Ready,
            match who {
                Some(who) => t!("connections-signed-in-as", who = who.clone()),
                None => t!("connections-ready"),
            },
            None,
            sign_out,
        ),
        Some(Status::NeedsSignIn) => (
            Mark::Needs,
            t!("connections-not-signed-in"),
            sign_in(Action::SignIn),
            None,
        ),
        Some(Status::Expired) => (
            Mark::Needs,
            t!("connections-expired"),
            sign_in(Action::SignIn),
            None,
        ),
        Some(Status::Missing { .. }) => (
            Mark::Needs,
            t!("connections-missing"),
            Some(Action::Install),
            None,
        ),
        Some(Status::NeedsSetup { what }) => {
            (Mark::Needs, what.clone(), sign_in(Action::SetUp), None)
        }
        Some(Status::Offline) => (
            Mark::Quiet,
            t!("connections-offline"),
            Some(Action::Check),
            None,
        ),
        Some(Status::Unknown { why }) => {
            (Mark::Quiet, why.clone(), sign_in(Action::SignIn), sign_out)
        }
        Some(Status::Off) => (
            Mark::Quiet,
            t!("connections-off"),
            sign_in(Action::SetUp),
            None,
        ),
    };
    Row {
        mark,
        line,
        action,
        quiet,
    }
}

/// Whether a sign-in started from `status` is waited for. A connection that
/// can't tell (Unknown) would never turn Ready, so the wait would only run
/// out: its row is checked again when the window comes back instead.
pub fn waits(status: Option<&Status>) -> bool {
    !matches!(status, Some(Status::Unknown { .. }))
}

/// Whether a row folds away: the connection is not used, or Arakun can't
/// tell how it stands and the row offers nothing to do. The ACP registry's
/// agents are the second kind, dozens of them, until they can sign in.
pub fn folds(status: Option<&Status>, row: &Row) -> bool {
    match status {
        Some(Status::Off) => true,
        Some(Status::Unknown { .. }) => row.action.is_none() && row.quiet.is_none(),
        _ => false,
    }
}

/// The page's rows: each group with the ids it lists, empty groups left
/// out, and the connections not used, which fold away.
#[derive(Debug, Default, PartialEq)]
pub struct Arranged {
    pub groups: Vec<(Group, Vec<String>)>,
    pub off: Vec<String>,
}

/// Arranges `(id, group, off)` in the order given, keeping those `shown`
/// leaves (the search).
pub fn arrange<'a>(
    all: impl IntoIterator<Item = (&'a str, Group, bool)>,
    shown: impl Fn(&str) -> bool,
) -> Arranged {
    let mut out = Arranged::default();
    let all: Vec<_> = all.into_iter().filter(|(id, _, _)| shown(id)).collect();
    for group in GROUPS {
        let ids: Vec<String> = all
            .iter()
            .filter(|(_, g, off)| *g == group && !off)
            .map(|(id, _, _)| id.to_string())
            .collect();
        if !ids.is_empty() {
            out.groups.push((group, ids));
        }
    }
    for group in GROUPS {
        out.off.extend(
            all.iter()
                .filter(|(_, g, off)| *g == group && *off)
                .map(|(id, _, _)| id.to_string()),
        );
    }
    out
}

/// Whether a search for `query` (lower case) names a connection by its label.
pub fn label_matches(label: &str, query: &str) -> bool {
    let label = label.to_lowercase();
    query.split_whitespace().all(|w| label.contains(w))
}

/// Every connection's last answer and the sign-ins being waited for.
pub struct Connections {
    registry: Registry,
    statuses: HashMap<String, Status>,
    offers: HashMap<String, Offers>,
    watches: HashMap<String, Watch>,
    /// When the running check of every connection started.
    checking: Option<Instant>,
    /// Another check was asked for while one ran.
    again: bool,
    /// The loop that checks waiting sign-ins runs.
    polling: bool,
}

impl Connections {
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            statuses: HashMap::new(),
            offers: HashMap::new(),
            watches: HashMap::new(),
            checking: None,
            again: false,
            polling: false,
        }
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn status(&self, id: &str) -> Option<&Status> {
        self.statuses.get(id)
    }

    /// Every connection in page order: a group's own, group by group.
    pub fn all(&self) -> impl Iterator<Item = &Arc<dyn Connection>> {
        GROUPS.into_iter().flat_map(|g| self.registry.in_group(g))
    }

    /// How the row of `id` reads now.
    pub fn row(&self, id: &str) -> Row {
        let slow = self.checking.is_some_and(|t| t.elapsed() >= SLOW);
        row(
            self.statuses.get(id),
            self.watches.get(id),
            self.offers.get(id).copied().unwrap_or_default(),
            slow,
        )
    }

    /// Checks every connection off the UI thread, within [`CHECK_LIMIT`].
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.checking.is_some() {
            self.again = true;
            return;
        }
        self.checking = Some(Instant::now());
        self.check(self.registry.clone(), true, cx);
        // Rows with no answer by then say they are being checked.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLOW).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Checks `id` again on its own.
    pub fn check_one(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.registry.get(id) {
            let mut one = Registry::default();
            one.register(Arc::clone(c));
            self.check(one, false, cx);
        }
    }

    /// Checks `registry`; `every` when it is the whole list.
    fn check(&mut self, registry: Registry, every: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task_or_default(
                    async move { checked(&registry) },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.take(found, Instant::now());
                if every {
                    this.checking = None;
                    if std::mem::take(&mut this.again) {
                        this.refresh(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes what checks said, ending the waits they answer.
    fn take(&mut self, found: Vec<(String, Status, Offers)>, now: Instant) {
        for (id, status, offers) in found {
            let ready = status.is_ready();
            if let Some(w) = self.watches.get_mut(&id) {
                w.update(ready, now);
                if w.state() == crate::connection::Waited::Done || w.outdated(ready) {
                    self.watches.remove(&id);
                }
            }
            self.statuses.insert(id.clone(), status);
            self.offers.insert(id, offers);
        }
    }

    /// Waits for `id` to sign in: checks it every `POLL` until it is Ready or
    /// `WAIT` runs out.
    pub fn wait_for(&mut self, id: &str, cx: &mut Context<Self>) {
        self.watches
            .insert(id.to_string(), Watch::new(Instant::now(), WAIT));
        cx.notify();
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(crate::connection::POLL)
                    .await;
                let Ok(Some(waiting)) = this.update(cx, |this, _| this.waiting()) else {
                    break;
                };
                let found = cx
                    .background_spawn(crate::guard::task_or_default(
                        async move { checked(&waiting) },
                    ))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.take(found, Instant::now());
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// The connections waited for, or `None` when nothing is, which ends the
    /// loop.
    fn waiting(&mut self) -> Option<Registry> {
        let mut r = Registry::default();
        let mut any = false;
        for (id, w) in &self.watches {
            if let (true, Some(c)) = (w.waiting(), self.registry.get(id)) {
                r.register(Arc::clone(c));
                any = true;
            }
        }
        if !any {
            self.polling = false;
        }
        any.then_some(r)
    }

    pub fn cancel(&mut self, id: &str, cx: &mut Context<Self>) {
        self.watches.remove(id);
        cx.notify();
    }

    /// Drops what Arakun keeps for `id` ([`SignOut::Forget`]), then checks it.
    pub fn forget(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(c) = self.registry.get(id).cloned() else {
            return;
        };
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(crate::guard::task(async move { c.forget() }))
                .await;
            let _ = this.update(cx, |this, cx| this.check_one(&id, cx));
        })
        .detach();
    }
}

/// Checks `registry` and reads what each connection offers. Blocking.
fn checked(registry: &Registry) -> Vec<(String, Status, Offers)> {
    let found = registry.check_all(CHECK_LIMIT);
    found
        .into_iter()
        .map(|(id, status)| {
            let offers = registry.get(&id).map_or_else(Offers::default, |c| Offers {
                sign_in: c.sign_in().is_some(),
                sign_out: c.sign_out().is_some(),
            });
            (id, status, offers)
        })
        .collect()
}

/// What the page asks the shell to do: run a sign-in, a sign-out or an
/// install in a terminal.
pub enum PageEvent {
    Account(String, AccountAction),
}

/// The form of one connection, open under its row.
struct OpenForm {
    id: String,
    fields: Vec<(&'static str, SharedString, Entity<TextInput>)>,
    error: Option<SharedString>,
    saving: bool,
    _subs: Vec<Subscription>,
}

/// The Connections page: the rows, grouped, with their forms.
pub struct Page {
    connections: Entity<Connections>,
    /// The search, lower case and trimmed.
    query: String,
    /// The search names the section itself, so every row shows.
    whole: bool,
    show_off: bool,
    form: Option<OpenForm>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PageEvent> for Page {}

impl Page {
    pub fn new(
        connections: Entity<Connections>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&connections, |_, _, cx| cx.notify());
        // Back at the window: a sign-in may have finished in the browser or
        // in a terminal of its own.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.connections.update(cx, |c, cx| c.refresh(cx));
            }
        });
        connections.update(cx, |c, cx| c.refresh(cx));
        Self {
            connections,
            query: String::new(),
            whole: true,
            show_off: false,
            form: None,
            _subs: vec![observe, activation],
        }
    }

    /// The Settings search: `whole` when it names the section itself.
    pub fn set_query(&mut self, query: &str, whole: bool, cx: &mut Context<Self>) {
        self.query = query.to_string();
        self.whole = whole;
        cx.notify();
    }

    fn act(&mut self, id: &str, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.connections.read(cx).registry().get(id).cloned() else {
            return;
        };
        let id = id.to_string();
        match action {
            a if a.signs_in() => self.start_sign_in(c, window, cx),
            Action::Install => match self.connections.read(cx).status(&id) {
                Some(Status::Missing {
                    install: Install::Page(url),
                }) => cx.open_url(url),
                Some(Status::Missing {
                    install: Install::Command { .. },
                }) => cx.emit(PageEvent::Account(id, AccountAction::Install)),
                _ => {}
            },
            Action::Check => self.connections.update(cx, |c, cx| c.check_one(&id, cx)),
            Action::Cancel => self.connections.update(cx, |c, cx| c.cancel(&id, cx)),
            Action::SignOut => {
                cx.spawn_in(window, async move |this, cx| {
                    let how = cx
                        .background_spawn(crate::guard::task(async move { c.sign_out() }))
                        .await;
                    let _ = this.update(cx, |this, cx| match how {
                        Some(SignOut::Terminal { .. }) => {
                            cx.emit(PageEvent::Account(id, AccountAction::SignOut))
                        }
                        Some(SignOut::Forget) => {
                            this.connections.update(cx, |c, cx| c.forget(&id, cx))
                        }
                        None => {}
                    });
                })
                .detach();
            }
            _ => {}
        }
    }

    /// Asks the connection how it signs in, off the UI thread, then starts it.
    fn start_sign_in(
        &mut self,
        c: Arc<dyn Connection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let id = c.id().to_string();
            let how = cx
                .background_spawn(crate::guard::task(async move { c.sign_in() }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let waits = waits(this.connections.read(cx).status(&id));
                let wait = |this: &mut Self, cx: &mut Context<Self>| {
                    if waits {
                        this.connections.update(cx, |c, cx| c.wait_for(&id, cx));
                    }
                };
                match how {
                    // The shell runs both: a terminal, or the account's dialog.
                    Some(SignIn::Terminal { .. } | SignIn::DeviceCode) => {
                        wait(this, cx);
                        cx.emit(PageEvent::Account(id.clone(), AccountAction::SignIn));
                    }
                    Some(SignIn::Browser { url }) => {
                        cx.open_url(&url);
                        wait(this, cx);
                    }
                    Some(SignIn::Form(form)) => this.open_form(&id, form, window, cx),
                    // This page has no picker for a registry agent's methods
                    // yet; it takes a key here, and the chat footer offers the rest.
                    Some(SignIn::Acp { methods }) => {
                        let key = methods.iter().find_map(|m| match &m.how {
                            How::Key { vars } => Some(key_form(vars)),
                            _ => None,
                        });
                        if let Some(form) = key {
                            this.open_form(&id, form, window, cx);
                        }
                    }
                    None => {}
                }
            });
        })
        .detach();
    }

    fn open_form(&mut self, id: &str, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        let mut subs = Vec::new();
        let fields = form
            .fields
            .into_iter()
            .map(|f| {
                let input = cx.new(|cx| {
                    let i = TextInput::new(f.label.clone(), cx);
                    let mut i = if f.secret { i.secret() } else { i };
                    i.set_text(f.value.clone(), cx);
                    i
                });
                subs.push(cx.subscribe_in(
                    &input,
                    window,
                    |this, input, ev: &InputEvent, window, cx| match ev {
                        InputEvent::Submit => this.save(cx),
                        InputEvent::Cancel => this.close_form(cx),
                        // Tab goes to the next field, as in any form.
                        InputEvent::Complete => this.focus_next(input, window, cx),
                        _ => {}
                    },
                ));
                (f.key, f.label, input)
            })
            .collect::<Vec<_>>();
        if let Some((_, _, first)) = fields.first() {
            window.focus(&first.focus_handle(cx), cx);
        }
        self.form = Some(OpenForm {
            id: id.to_string(),
            fields,
            error: None,
            saving: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn focus_next(&self, from: &Entity<TextInput>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        let at = form.fields.iter().position(|(_, _, i)| i == from);
        if let Some((_, _, next)) = at.and_then(|at| form.fields.get((at + 1) % form.fields.len()))
        {
            window.focus(&next.focus_handle(cx), cx);
        }
    }

    fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    /// Keeps what the form holds through the connection's `submit`.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|f| !f.saving) else {
            return;
        };
        let Some(c) = self.connections.read(cx).registry().get(&form.id).cloned() else {
            return;
        };
        let values: Vec<(&'static str, String)> = form
            .fields
            .iter()
            .map(|(key, _, input)| (*key, input.read(cx).text().to_string()))
            .collect();
        form.saving = true;
        form.error = None;
        let id = form.id.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        let pairs: Vec<(&str, &str)> =
                            values.iter().map(|(k, v)| (*k, v.as_str())).collect();
                        c.submit(&pairs)
                    },
                    |_| Err(t!("connections-save-failed")),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                match saved {
                    Ok(()) => {
                        this.form = None;
                        this.connections.update(cx, |c, cx| c.check_one(&id, cx));
                    }
                    Err(why) => {
                        if let Some(f) = this.form.as_mut().filter(|f| f.id == id) {
                            f.saving = false;
                            f.error = Some(why);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_row(&self, c: &Arc<dyn Connection>, cx: &mut Context<Self>) -> AnyElement {
        let id = c.id().to_string();
        let label = c.label();
        let row = self.connections.read(cx).row(&id);
        let button = |action: Action, kind: ButtonKind, cx: &mut Context<Self>| {
            let id = id.clone();
            ui::button(
                SharedString::from(format!("connection-{id}-{action:?}")),
                action.label(),
                kind,
                true,
            )
            .aria_label(t!(
                "connections-action-name",
                action = action.label().to_string(),
                connection = label.to_string()
            ))
            // action: none, it acts on one row of this page.
            .on_click(cx.listener(move |this, _, window, cx| this.act(&id, action, window, cx)))
        };
        let tone = match row.mark {
            Mark::Quiet => Tone::Neutral,
            Mark::Ready => Tone::Success,
            Mark::Needs => Tone::Warning,
            Mark::Waiting => Tone::Info,
            Mark::Failed => Tone::Danger,
        };
        let line: AnyElement = match row.mark {
            _ if row.line.is_empty() => div().into_any_element(),
            Mark::Waiting => div()
                .flex()
                .items_center()
                .gap(ui::sp(6.))
                .child(ui::spinner(12., theme::link().into()))
                .child(
                    div()
                        .id("waiting")
                        .role(Role::Label)
                        .aria_label(row.line.clone())
                        .ty(Type::Label)
                        .text_color(theme::text_muted())
                        .child(row.line.clone()),
                )
                .into_any_element(),
            // `ui::status_dot` keeps to one line; a why or a what can be long.
            _ => div()
                .id("status")
                .role(Role::Label)
                .aria_label(row.line.clone())
                .flex()
                .items_start()
                .gap(ui::sp(6.))
                .child(
                    div()
                        .flex_none()
                        .mt(px(5.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(tone.color()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ty(Type::Label)
                        .text_color(theme::text_muted())
                        .child(row.line.clone()),
                )
                .into_any_element(),
        };
        let lead = crate::connection::agents::kind(&id).map(|k| k.icon(16.));
        let open = self.form.as_ref().filter(|f| f.id == id);
        let mut actions = div().flex().flex_none().items_center().gap(ui::sp(6.));
        if let Some(q) = row.quiet {
            actions = actions.child(button(q, ButtonKind::Ghost, cx));
        }
        if let (Some(a), None) = (row.action, open) {
            actions = actions.child(button(a, ButtonKind::Outline, cx));
        }
        div()
            .id(SharedString::from(format!("connection-{id}")))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .px(ui::sp(12.))
                    .py(ui::sp(12.))
                    .children(lead)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ui::sp(4.))
                            .child(
                                div()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child(label.clone()),
                            )
                            .child(line),
                    )
                    .child(actions),
            )
            .when_some(open, |d, form| d.child(self.render_form(form, cx)))
            .into_any_element()
    }

    fn render_form(&self, form: &OpenForm, cx: &mut Context<Self>) -> AnyElement {
        let fields = form.fields.iter().map(|(key, label, input)| {
            div()
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .child(
                    div()
                        .w(px(120.))
                        .flex_none()
                        .ty(Type::Label)
                        .text_color(theme::text_muted())
                        .child(label.clone()),
                )
                .child(
                    ui::field()
                        .id(SharedString::from(format!("connection-field-{key}")))
                        .flex_1()
                        .child(input.clone()),
                )
        });
        let saving = form.saving;
        let body = div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .px(ui::sp(12.))
            .pb(ui::sp(12.))
            .children(fields)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Label)
                            .text_color(theme::error())
                            .children(form.error.clone()),
                    )
                    .child(
                        ui::button(
                            "connection-form-cancel",
                            t!("connections-cancel"),
                            ButtonKind::Ghost,
                            true,
                        )
                        // action: none, it closes the row's fields.
                        .on_click(cx.listener(|this, _, _, cx| this.close_form(cx))),
                    )
                    .child(
                        ui::button(
                            "connection-form-save",
                            t!("connections-save"),
                            ButtonKind::Primary,
                            !saving,
                        )
                        // action: none, it keeps what the row's fields hold.
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            );
        ui::motion::enter(
            body,
            SharedString::from(format!("connection-form-{}", form.id)),
            ui::motion::From::Above,
            4.,
            ui::motion::FAST,
        )
        .into_any_element()
    }

    fn render_fold(&self, count: usize, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = t!("connections-not-used", count = count as i64);
        ui::labelled(
            div().id("connections-not-used"),
            Role::Button,
            label.clone(),
        )
        .aria_expanded(open)
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .px(ui::sp(4.))
        .ty(Type::Label)
        .text_color(theme::text_subtle())
        .cursor_pointer()
        .hover(|s| s.text_color(theme::text()))
        .map(ui::focusable)
        .child(
            ui::icon(
                if open {
                    "arrow-down01"
                } else {
                    "arrow-right01"
                },
                12.,
            )
            .text_color(theme::text_subtle()),
        )
        .child(label)
        // action: none, it opens a fold of this page.
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_off = !this.show_off;
            cx.notify();
        }))
        .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connections = self.connections.read(cx);
        let all: Vec<Arc<dyn Connection>> = connections.all().cloned().collect();
        let searching = !self.query.is_empty() && !self.whole;
        let labels: HashMap<String, SharedString> = all
            .iter()
            .map(|c| (c.id().to_string(), c.search_text()))
            .collect();
        let off: Vec<bool> = all
            .iter()
            .map(|c| folds(connections.status(c.id()), &connections.row(c.id())))
            .collect();
        let arranged = arrange(
            all.iter()
                .zip(&off)
                .map(|(c, off)| (c.id(), c.group(), *off)),
            |id| {
                !searching
                    || labels
                        .get(id)
                        .is_some_and(|l| label_matches(l, &self.query))
            },
        );
        let by_id = |id: &str| all.iter().find(|c| c.id() == id).cloned();
        let mut parts: Vec<AnyElement> = Vec::new();
        for (group, ids) in &arranged.groups {
            let rows = ids
                .iter()
                .filter_map(|id| by_id(id))
                .map(|c| self.render_row(&c, cx))
                .collect();
            parts.push(crate::settings_view::titled(&group_title(*group), rows));
        }
        if !arranged.off.is_empty() {
            let open = self.show_off || searching;
            parts.push(self.render_fold(arranged.off.len(), open, cx));
            if open {
                let rows = arranged
                    .off
                    .iter()
                    .filter_map(|id| by_id(id))
                    .map(|c| self.render_row(&c, cx))
                    .collect();
                parts.push(crate::settings_view::group(rows));
            }
        }
        div().flex().flex_col().gap(ui::sp(24.)).children(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{POLL, Waited};

    const ALL: Offers = Offers {
        sign_in: true,
        sign_out: true,
    };

    fn of(status: Status) -> Row {
        row(Some(&status), None, ALL, false)
    }

    #[test]
    fn each_status_has_its_row() {
        let ready = of(Status::Ready { who: None });
        assert_eq!((ready.mark, ready.action), (Mark::Ready, None));
        assert_eq!(ready.quiet, Some(Action::SignOut));
        assert_eq!(ready.line, "Ready");

        let who = of(Status::Ready {
            who: Some("sam".into()),
        });
        assert_eq!(who.line, "Signed in as sam");

        for status in [Status::NeedsSignIn, Status::Expired] {
            let r = of(status);
            assert_eq!((r.mark, r.action), (Mark::Needs, Some(Action::SignIn)));
        }

        let missing = of(Status::Missing {
            install: Install::Page("https://example.com".into()),
        });
        assert_eq!(
            (missing.mark, missing.action),
            (Mark::Needs, Some(Action::Install))
        );

        let setup = of(Status::NeedsSetup {
            what: "Needs a token".into(),
        });
        assert_eq!(setup.action, Some(Action::SetUp));
        assert_eq!(setup.line, "Needs a token");

        let offline = of(Status::Offline);
        assert_eq!(
            (offline.mark, offline.action),
            (Mark::Quiet, Some(Action::Check))
        );

        let unknown = of(Status::Unknown {
            why: "Can't tell".into(),
        });
        assert_eq!(unknown.mark, Mark::Quiet);
        assert_eq!(unknown.line, "Can't tell");
        assert_eq!(unknown.action, Some(Action::SignIn));
        assert_eq!(unknown.quiet, Some(Action::SignOut));

        let off = of(Status::Off);
        assert_eq!((off.mark, off.action), (Mark::Quiet, Some(Action::SetUp)));
    }

    #[test]
    fn a_row_offers_only_what_its_connection_does() {
        let none = Offers::default();
        let r = row(Some(&Status::NeedsSignIn), None, none, false);
        assert_eq!((r.action, r.quiet), (None, None));
        let r = row(Some(&Status::Ready { who: None }), None, none, false);
        assert_eq!(r.quiet, None);
        // Installing needs no sign-in.
        let missing = Status::Missing {
            install: Install::Page("https://example.com".into()),
        };
        assert_eq!(
            row(Some(&missing), None, none, false).action,
            Some(Action::Install)
        );
    }

    #[test]
    fn a_first_check_says_so_only_when_slow() {
        assert_eq!(row(None, None, ALL, false).line, "");
        assert_eq!(row(None, None, ALL, true).line, "Checking…");
        assert_eq!(row(None, None, ALL, true).action, None);
    }

    #[test]
    fn a_watch_drives_the_row() {
        let now = Instant::now();
        let mut w = Watch::new(now, WAIT);
        let signed_out = Status::NeedsSignIn;
        let waiting = row(Some(&signed_out), Some(&w), ALL, false);
        assert_eq!(waiting.mark, Mark::Waiting);
        assert_eq!(waiting.quiet, Some(Action::Cancel));
        assert_eq!(waiting.action, None);

        w.update(false, now + WAIT);
        assert_eq!(w.state(), Waited::TimedOut);
        let failed = row(Some(&signed_out), Some(&w), ALL, false);
        assert_eq!(
            (failed.mark, failed.action),
            (Mark::Failed, Some(Action::Retry))
        );
        assert!(failed.line.contains('5'));

        // It signed in after all: the row says so, not the old wait.
        let ready = Status::Ready { who: None };
        assert_eq!(row(Some(&ready), Some(&w), ALL, false).mark, Mark::Ready);
    }

    /// A connections list for the tests: the model only, no checks run.
    fn connections() -> Connections {
        Connections::new(crate::connections::registry())
    }

    #[test]
    fn checks_end_the_waits_they_answer() {
        let mut c = connections();
        let id = "agent:claude".to_string();
        let now = Instant::now();
        c.watches.insert(id.clone(), Watch::new(now, WAIT));
        c.take(vec![(id.clone(), Status::NeedsSignIn, ALL)], now + POLL);
        assert_eq!(c.row(&id).mark, Mark::Waiting);
        assert!(c.waiting().is_some());

        c.take(
            vec![(id.clone(), Status::Ready { who: None }, ALL)],
            now + POLL * 2,
        );
        assert_eq!(c.row(&id).mark, Mark::Ready);
        assert!(c.watches.is_empty());
        assert!(c.waiting().is_none());
        assert!(!c.polling);

        c.watches.insert(id.clone(), Watch::new(now, WAIT));
        c.take(vec![(id.clone(), Status::NeedsSignIn, ALL)], now + WAIT);
        assert_eq!(c.row(&id).mark, Mark::Failed);
        assert!(c.waiting().is_none());
    }

    #[test]
    fn an_unknown_sign_in_is_not_waited_for() {
        assert!(waits(None));
        assert!(waits(Some(&Status::NeedsSignIn)));
        assert!(!waits(Some(&Status::Unknown { why: "".into() })));
    }

    #[test]
    fn rows_with_nothing_to_do_fold() {
        let off = Status::Off;
        assert!(folds(Some(&off), &of(off.clone())));
        let unknown = Status::Unknown { why: "".into() };
        let bare = row(Some(&unknown), None, Offers::default(), false);
        assert!(folds(Some(&unknown), &bare));
        // One that can sign in stays in its group.
        assert!(!folds(Some(&unknown), &of(unknown.clone())));
        assert!(!folds(Some(&Status::NeedsSignIn), &of(Status::NeedsSignIn)));
        assert!(!folds(None, &row(None, None, ALL, false)));
    }

    #[test]
    fn rows_group_and_off_folds() {
        let all = [
            ("agent:claude", Group::Agents, false),
            ("linear", Group::Services, true),
            ("git", Group::Code, false),
            ("agent:codex", Group::Agents, true),
            ("agent:devin", Group::Agents, false),
        ];
        let a = arrange(all, |_| true);
        assert_eq!(
            a.groups,
            [
                (
                    Group::Agents,
                    vec!["agent:claude".to_string(), "agent:devin".to_string()]
                ),
                (Group::Code, vec!["git".to_string()]),
            ]
        );
        // Services has only an Off row: the group is left out, the row folds.
        assert_eq!(a.off, ["agent:codex", "linear"]);

        let a = arrange(all, |id| id == "git");
        assert_eq!(a.groups, [(Group::Code, vec!["git".to_string()])]);
        assert!(a.off.is_empty());
        assert_eq!(arrange([], |_| true), Arranged::default());
    }

    #[test]
    fn search_names_a_row_by_its_label() {
        assert!(label_matches("Claude Code", "claude"));
        assert!(label_matches("GitHub CLI", "github cli"));
        assert!(!label_matches("Codex", "claude"));
    }
}
