//! Settings › Keychain: the secrets agents can use on every computer and in
//! cloud environments, the devices that can open them, and the way in for a
//! device that cannot yet. A value is typed or replaced here, never shown.

mod projects;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, ClipboardItem, ClipboardKind, Context, Entity,
    EventEmitter, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};

use super::{group, row, row_frame, titled};
use crate::agent::saved_secret::{self, Saved};
use crate::input::{InputEvent, TextInput};
use crate::keychain::{
    self as core, Asking, Change, Cloud, Contents, Draft, Entry, Known, Open, Outside, Problem,
    RecoveryCode, Refused, State, device_name,
};
use crate::keychain_store::{Environment, Handle, KeychainStore};
use crate::secret::Secret;
use crate::t;
use crate::theme;
use crate::ui::motion::{self, FoldAt};
use crate::ui::{self, ButtonKind, Type, Typography as _};
use crate::usage_view::short_date;

pub use projects::KeyProject;

/// A search field shows from this many secrets on.
const SEARCH_FROM: usize = 10;
/// Nothing shows for a read this short (docs/design.md, Loading).
const QUIET: Duration = Duration::from_millis(400);
/// How often an open page asks whether another device let this one in, or
/// wants in.
const ASK_AGAIN: Duration = Duration::from_secs(5);
/// A line cut at about this many characters has a tooltip with all of it.
const LONG: usize = 56;
/// Between the groups of the first page.
const GAP: f32 = 24.;
/// Between the parts of the form.
const FORM_GAP: f32 = 16.;

pub enum KeychainEvent {
    SignIn,
    /// Escape on its first page.
    Close,
    /// A project's saved secret is in the keychain now.
    Moved {
        project: PathBuf,
        saved: Saved,
    },
    /// This project's agents may not use the keychain any more.
    Stop(PathBuf),
}

/// The project secret a form was opened for.
#[derive(Clone)]
struct From {
    project: PathBuf,
    saved: Saved,
}

/// The form a secret is added or changed in, next to its text fields.
struct Form {
    id: String,
    /// The name and [`Entry::changed`] of the secret it opened with.
    was: Option<(String, u64)>,
    computers: bool,
    every: bool,
    labels: Vec<String>,
    /// The person chose where it works, so a known key does not.
    placed: bool,
    /// What a known key filled in, so another one may replace it.
    filled: Option<&'static Known>,
    from: Option<From>,
}

impl Form {
    /// Only a cloud environment is held to the hosts and has the variable.
    fn in_cloud(&self) -> bool {
        self.every || !self.labels.is_empty()
    }

    /// The variable and the hosts to save. Without a cloud environment they
    /// are out of sight: they are kept for when one is on again, but one that
    /// cannot be saved must not stop the save.
    fn held(&self, variable: String, hosts: &str) -> (String, Vec<String>) {
        let hosts = core::hosts_typed(hosts);
        if self.in_cloud() {
            return (variable, hosts);
        }
        let (variable, hosts) = core::suggested(&variable, &hosts);
        (variable.unwrap_or_default(), hosts)
    }
}

enum Mode {
    /// The keychain as it is, or how to get in.
    Main,
    Form(Form),
    DeleteSecret {
        id: String,
        name: String,
    },
    Compare(Asking),
    RemoveDevice {
        id: String,
        name: String,
    },
    NewCode,
    /// The code, shown once. `kept` once it was copied, saved or ticked.
    Code {
        code: RecoveryCode,
        kept: bool,
        /// The device it was made for removing.
        removed: Option<String>,
    },
    Recover,
    Delete,
}

impl Mode {
    /// The page's name for its transition.
    fn key(&self) -> &'static str {
        match self {
            Mode::Main => "main",
            Mode::Form(_) => "form",
            Mode::DeleteSecret { .. } => "delete-secret",
            Mode::Compare(_) => "compare",
            Mode::RemoveDevice { .. } => "remove-device",
            Mode::NewCode => "new-code",
            Mode::Code { .. } => "code",
            Mode::Recover => "recover",
            Mode::Delete => "delete",
        }
    }
}

pub struct KeychainPage {
    store: Entity<KeychainStore>,
    mode: Mode,
    /// What a call did, or why it failed (`true`).
    note: Option<(SharedString, bool)>,
    /// A call is under way: the buttons wait for it.
    busy: bool,
    since: Instant,
    /// Has the focus where no field has it, so Escape is heard.
    focus: FocusHandle,
    refocus: bool,
    /// The pane's scroll. A page opens at its top, and the first one where
    /// it was left.
    scroll: ScrollHandle,
    left_at: Point<Pixels>,
    search: Entity<TextInput>,
    name: Entity<TextInput>,
    value: Entity<TextInput>,
    hosts: Entity<TextInput>,
    variable: Entity<TextInput>,
    code: Entity<TextInput>,
    projects: projects::Projects,
    folds: RefCell<motion::Folds>,
    /// Where the hosts and the variable were drawn last.
    cloud_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// They unfold now, and the scroll goes along.
    following: Cell<bool>,
    /// Reads it again while the page shows.
    poll: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<KeychainEvent> for KeychainPage {}

/// Where a secret works, in one line.
fn works_in(e: &Entry, environments: &[Environment]) -> SharedString {
    let named = |labels: &[String]| -> Vec<String> {
        let name = |l: &String| match environments.iter().find(|e| e.label == *l) {
            Some(e) => e.name.to_string(),
            None => t!("keychain-works-unknown").to_string(),
        };
        labels.iter().map(name).collect()
    };
    let names = match &e.cloud {
        Cloud::Every => {
            let names = named(&e.except).join(", ");
            return match (names.is_empty(), e.computers) {
                (true, true) => t!("keychain-works-every-and-computers"),
                (true, false) => t!("keychain-works-every"),
                (false, true) => t!("keychain-works-except-and-computers", names = names),
                (false, false) => t!("keychain-works-except", names = names),
            };
        }
        Cloud::Only(labels) => named(labels),
    };
    match (names.is_empty(), e.computers) {
        (true, true) => t!("keychain-works-computers"),
        (true, false) => t!("keychain-works-nowhere"),
        (false, true) => t!(
            "keychain-works-some-and-computers",
            names = names.join(", ")
        ),
        (false, false) => names.join(", ").into(),
    }
}

/// The secrets a search leaves: by name, host or variable.
fn found<'a>(contents: &'a Contents, query: &str) -> Vec<&'a Entry> {
    let query = query.trim().to_lowercase();
    let mut list: Vec<&Entry> = contents
        .secrets
        .iter()
        .filter(|e| {
            e.name.to_lowercase().contains(&query)
                || e.variable.to_lowercase().contains(&query)
                || e.hosts.iter().any(|h| h.contains(&query))
        })
        .collect();
    list.sort_by_key(|e| e.name.to_lowercase());
    list
}

impl KeychainPage {
    pub fn new(
        store: Entity<KeychainStore>,
        scroll: ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::subnav::forget("keychain");
        let search = cx.new(|cx| TextInput::new(t!("keychain-search"), cx));
        let name = cx.new(|cx| TextInput::new(t!("keychain-name-example"), cx).tab_stop());
        let value = cx.new(|cx| {
            TextInput::new(t!("keychain-value-placeholder"), cx)
                .secret()
                .tab_stop()
        });
        // l10n: examples of a host and a variable, the same in every language.
        let hosts = cx.new(|cx| TextInput::new("api.stripe.com", cx).mono().tab_stop());
        let variable = cx.new(|cx| TextInput::new("STRIPE_API_KEY", cx).mono().tab_stop());
        let code = cx.new(|cx| TextInput::new(t!("keychain-code-placeholder"), cx).mono());
        let mut subs = vec![
            cx.observe(&store, |this, _, cx| this.follow(cx)),
            cx.subscribe_in(&search, window, |this, _, ev, _, cx| match ev {
                InputEvent::Cancel => this.search.update(cx, |i, cx| i.clear(cx)),
                InputEvent::Changed => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&code, window, |this, _, ev, _, cx| match ev {
                InputEvent::Submit => this.recover(cx),
                InputEvent::Cancel => this.back(cx),
                InputEvent::Changed => this.edited(cx),
                _ => {}
            }),
        ];
        for field in [&name, &value, &hosts, &variable] {
            subs.push(
                cx.subscribe_in(field, window, |this, field, ev, window, cx| match ev {
                    InputEvent::Submit => this.save(cx),
                    InputEvent::Cancel => this.back(cx),
                    InputEvent::Complete => window.focus_next(cx),
                    InputEvent::Changed => {
                        if field == &this.value {
                            this.fill_known(cx);
                        }
                        this.edited(cx);
                    }
                    _ => {}
                }),
            );
        }
        Self {
            store,
            mode: Mode::Main,
            note: None,
            busy: false,
            focus: cx.focus_handle(),
            refocus: false,
            scroll,
            left_at: Point::default(),
            since: Instant::now(),
            search,
            name,
            value,
            hosts,
            variable,
            code,
            projects: projects::Projects::default(),
            folds: RefCell::default(),
            cloud_at: Rc::default(),
            following: Cell::new(false),
            poll: None,
            _subs: subs,
        }
    }

    /// Whether the page draws a title of its own instead of the section's.
    pub fn has_title(&self) -> bool {
        !matches!(self.mode, Mode::Main)
    }

    /// Reads the keychain now and again while the page is on screen.
    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown == self.poll.is_some() {
            return;
        }
        if !shown {
            self.poll = None;
            self.projects.forget_said();
            return;
        }
        self.since = Instant::now();
        self.poll = Some(cx.spawn(async move |this, cx| {
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                if !this.busy {
                    this.store.update(cx, |s, cx| s.refresh(cx));
                }
            };
            if this.update(cx, ask).is_err() {
                return;
            }
            // Comes back for the loading row.
            cx.background_executor().timer(QUIET).await;
            let _ = this.update(cx, |_, cx| cx.notify());
            loop {
                cx.background_executor().timer(ASK_AGAIN).await;
                if this.update(cx, ask).is_err() {
                    return;
                }
            }
        }));
    }

    /// Leaves a page whose subject is gone: another device approved the one
    /// being compared, or this device was let in or removed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let open = store.open();
        let stale = match &self.mode {
            Mode::Compare(a) => !open.is_some_and(|o| o.waiting.contains(a)),
            Mode::Recover => open.is_some(),
            Mode::Form(_) | Mode::DeleteSecret { .. } | Mode::RemoveDevice { .. } => open.is_none(),
            _ => false,
        };
        if stale && !self.busy && store.state().is_some() {
            self.go(Mode::Main, cx);
            self.clear_value(cx);
        }
        cx.notify();
    }

    fn clear_value(&mut self, cx: &mut Context<Self>) {
        self.value.update(cx, |i, cx| i.clear(cx));
        self.code.update(cx, |i, cx| i.clear(cx));
    }

    fn go(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if matches!(self.mode, Mode::Main) {
            self.left_at = self.scroll.offset();
        }
        self.scroll.set_offset(match mode {
            Mode::Main => self.left_at,
            _ => Point::default(),
        });
        self.mode = mode;
        self.note = None;
        self.projects.forget_said();
        self.following.set(false);
        // What was focused went with the page before.
        self.refocus = true;
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.clear_value(cx);
            self.go(Mode::Main, cx);
        }
    }

    /// Escape goes back a page, and closes Settings from the first. A recovery
    /// code shows once, so its page stays until its button is pressed.
    fn escape(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            Mode::Main => cx.emit(KeychainEvent::Close),
            Mode::Code { .. } => {}
            _ => self.back(cx),
        }
    }

    /// An error stays until the person changes what was wrong.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        cx.notify();
    }

    /// Runs `act`, then `done` with what it gave. A failure shows as a note.
    fn call<T: Send + 'static>(
        &mut self,
        act: impl FnOnce(&Handle) -> Result<T, Problem> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.note = None;
        self.projects.forget_said();
        let run = self.store.update(cx, |s, cx| s.run(act, cx));
        cx.spawn(async move |this, cx| {
            let got = run.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match got {
                    Ok(got) => done(this, got, cx),
                    Err(e) => this.note = Some((e.to_string().into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn show_code(
        &mut self,
        code: RecoveryCode,
        removed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.go(
            Mode::Code {
                code,
                kept: false,
                removed,
            },
            cx,
        );
    }

    fn recover(&mut self, cx: &mut Context<Self>) {
        let Some(code) = RecoveryCode::parse(self.code.read(cx).text()) else {
            self.note = Some((Problem::WrongCode.to_string().into(), true));
            cx.notify();
            return;
        };
        self.call(
            move |k| k.recover(&code, &device_name()),
            |this, (), cx| {
                this.clear_value(cx);
                this.go(Mode::Main, cx);
            },
            cx,
        );
    }

    fn fill(&self, name: &str, hosts: &str, variable: &str, cx: &mut Context<Self>) {
        for (field, text) in [
            (&self.name, name),
            (&self.hosts, hosts),
            (&self.variable, variable),
        ] {
            field.update(cx, |i, cx| i.set_text(text.to_string(), cx));
        }
    }

    fn open_form(
        &mut self,
        entry: Option<&Entry>,
        from: Option<From>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_value(cx);
        let form = match entry {
            Some(e) => {
                self.fill(&e.name, &e.hosts.join(", "), &e.variable, cx);
                let (every, labels) = match &e.cloud {
                    Cloud::Every => (true, Vec::new()),
                    Cloud::Only(labels) => (false, labels.clone()),
                };
                Form {
                    id: e.id.clone(),
                    was: Some((e.name.clone(), e.changed)),
                    computers: e.computers,
                    every,
                    labels,
                    placed: true,
                    filled: None,
                    from,
                }
            }
            None => {
                self.fill("", "", "", cx);
                Form {
                    id: core::new_id(),
                    was: None,
                    computers: true,
                    every: false,
                    labels: Vec::new(),
                    placed: false,
                    filled: None,
                    from,
                }
            }
        };
        self.go(Mode::Form(form), cx);
        self.refocus = false;
        window.focus(&self.name.focus_handle(cx), cx);
    }

    /// Opens the form for a new secret, if this computer can save one.
    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.read(cx).editable().is_some() {
            self.open_form(None, None, window, cx);
        }
    }

    /// [`Self::open_move`] from another section, whose scroll is not this
    /// page's to come back to.
    pub fn move_here(
        &mut self,
        project: PathBuf,
        saved: Saved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_move(project, saved, window, cx);
        self.left_at = Point::default();
    }

    /// Opens the form with a project's saved secret in it. It leaves the
    /// project once it is saved here.
    fn open_move(
        &mut self,
        project: PathBuf,
        saved: Saved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, variable) = (saved.name.clone(), saved.env.clone().unwrap_or_default());
        let read = saved.clone();
        self.open_form(None, Some(From { project, saved }), window, cx);
        let Mode::Form(form) = &self.mode else {
            return;
        };
        let id = form.id.clone();
        self.fill(&name, "", &variable, cx);
        cx.spawn(async move |this, cx| {
            let value = cx
                .background_spawn(crate::guard::task(
                    async move { saved_secret::value(&read) },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                if !matches!(&this.mode, Mode::Form(f) if f.id == id) {
                    return;
                }
                match value {
                    Ok(v) => this
                        .value
                        .update(cx, |i, cx| i.set_text(v.expose().to_string(), cx)),
                    Err(_) => this.note = Some((t!("keychain-move-unread"), true)),
                }
                this.fill_known(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Fills in the rest for a key that is known by how it starts, and lets
    /// every cloud environment have a new one. What the person typed or
    /// chose stays.
    fn fill_known(&mut self, cx: &mut Context<Self>) {
        if let Some(known) = core::known(self.value.read(cx).text()) {
            self.fill_from(known, cx);
        }
    }

    fn fill_from(&mut self, known: &'static Known, cx: &mut Context<Self>) {
        let Mode::Form(form) = &mut self.mode else {
            return;
        };
        if form.filled == Some(known) {
            return;
        }
        let before = form.filled.replace(known);
        let opens = !form.placed && !form.in_cloud();
        if opens {
            form.every = true;
            self.unfold();
        }
        let parts = |k: &Known| [k.name.to_string(), k.hosts.join(", "), k.variable.into()];
        let (new, old) = (parts(known), before.map(parts));
        for (i, field) in [&self.name, &self.hosts, &self.variable]
            .into_iter()
            .enumerate()
        {
            let text = field.read(cx).text().to_string();
            if text.is_empty() || old.as_ref().is_some_and(|old| old[i] == text) {
                field.update(cx, |f, cx| f.set_text(new[i].clone(), cx));
            }
        }
    }

    /// The form as a secret to save.
    fn draft(&self, cx: &Context<Self>) -> Option<Draft> {
        let Mode::Form(form) = &self.mode else {
            return None;
        };
        let text = |f: &Entity<TextInput>| f.read(cx).text().to_string();
        let value = Secret::new(text(&self.value));
        let (variable, hosts) = form.held(text(&self.variable), &text(&self.hosts));
        Some(Draft {
            id: form.id.clone(),
            name: text(&self.name),
            variable,
            hosts,
            // Empty keeps the value it has.
            value: (!value.is_empty() || form.was.is_none()).then_some(value),
            cloud: if form.every {
                Cloud::Every
            } else {
                Cloud::Only(form.labels.clone())
            },
            computers: form.computers,
            was: form.was.as_ref().map(|(_, at)| *at),
        })
    }

    /// Why the form cannot be saved, by the rules every device has.
    fn refused(&self, cx: &Context<Self>) -> Option<Refused> {
        let draft = self.draft(cx)?;
        let mut contents = self.store.read(cx).editable()?.clone();
        contents
            .apply(&Change::Save(draft), crate::model::unix_now())
            .err()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft(cx) else {
            return;
        };
        if let Some(why) = self.refused(cx) {
            self.note = Some((why.to_string().into(), true));
            cx.notify();
            return;
        }
        let name = draft.name.trim().to_string();
        self.call(
            move |k| k.change(&Change::Save(draft)),
            move |this, clash, cx| {
                let from = match &mut this.mode {
                    Mode::Form(form) => form.from.take(),
                    _ => None,
                };
                if let Some(from) = from {
                    cx.emit(KeychainEvent::Moved {
                        project: from.project,
                        saved: from.saved,
                    });
                }
                this.clear_value(cx);
                this.go(Mode::Main, cx);
                if clash {
                    this.note = Some((t!("keychain-clash", name = name), false));
                }
            },
            cx,
        );
    }

    fn save_code(&mut self, cx: &mut Context<Self>) {
        let Mode::Code { code, .. } = &self.mode else {
            return;
        };
        let text = Secret::new(format!(
            "{}\n\n{}\n",
            t!("keychain-code-file"),
            code.expose()
        ));
        let to = cx.prompt_for_new_path(
            &crate::platform::home(),
            // l10n: a file name.
            Some("arakun-recovery-code.txt"),
        );
        cx.spawn(async move |this, cx| {
            let Some(path) = to.await.ok().and_then(|r| r.ok()).flatten() else {
                return;
            };
            let wrote = cx
                .background_spawn(async move {
                    crate::durable::write_private(&path, text.expose().as_bytes())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match (wrote, &mut this.mode) {
                    (Ok(()), Mode::Code { kept, .. }) => *kept = true,
                    (Ok(()), _) => {}
                    (Err(e), _) => {
                        this.note =
                            Some((t!("keychain-code-not-saved", error = e.to_string()), true))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- drawing -------------------------------------------------------------

    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: SharedString,
        kind: ButtonKind,
        on: bool,
        cx: &mut Context<Self>,
        click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let on = on && !self.busy;
        ui::button(id, label, kind, on).when(on, |b| {
            // action: none, it acts inside the keychain page.
            b.on_click(cx.listener(move |this, _, window, cx| click(this, window, cx)))
        })
    }

    fn cancel(&self, cx: &mut Context<Self>) -> AnyElement {
        self.button(
            "keychain-cancel",
            t!("keychain-cancel"),
            ButtonKind::Ghost,
            true,
            cx,
            |this, _, cx| this.back(cx),
        )
        .into_any_element()
    }

    /// One thing to read and decide: a title, a few lines, then its buttons.
    fn ask(
        &self,
        title: SharedString,
        lines: impl IntoIterator<Item = SharedString>,
        middle: Option<AnyElement>,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .child(div().ty(Type::Heading).child(title))
            .children(lines.into_iter().map(paragraph))
            .children(middle)
            .children(self.note.as_ref().map(note))
            .child(buttons(actions))
            .into_any_element()
    }

    fn render_main(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        if !store.signed_in() {
            return self.ask(
                t!("keychain-signed-out"),
                [t!("keychain-signed-out-hint")],
                None,
                vec![
                    self.button(
                        "keychain-sign-in",
                        t!("keychain-sign-in"),
                        ButtonKind::Primary,
                        true,
                        cx,
                        |_, _, cx| cx.emit(KeychainEvent::SignIn),
                    )
                    .into_any_element(),
                ],
            );
        }
        let (state, error) = (store.state().cloned(), store.error().cloned());
        let main = match state {
            Some(State::None { deleted }) => self.render_none(deleted, cx),
            Some(State::Outside(why)) => self.render_outside(why, cx),
            Some(State::Open(open)) => self.render_open(&open, cx),
            None if error.is_some() => div().into_any_element(),
            None if self.since.elapsed() < QUIET => div().into_any_element(),
            None => ui::loading(t!("keychain-reading")).into_any_element(),
        };
        let failed = error.map(|e| {
            group(vec![
                row(
                    t!("keychain-read-failed"),
                    e,
                    self.button(
                        "keychain-again",
                        t!("keychain-try-again"),
                        ButtonKind::Outline,
                        true,
                        cx,
                        |this, _, cx| this.store.update(cx, |s, cx| s.refresh(cx)),
                    )
                    .into_any_element(),
                )
                .into_any_element(),
            ])
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .children(failed)
            .child(main)
            .into_any_element()
    }

    fn render_none(&self, deleted: bool, cx: &mut Context<Self>) -> AnyElement {
        let lines = if deleted {
            vec![t!("keychain-deleted"), t!("keychain-none-sealed")]
        } else {
            vec![t!("keychain-none-hint"), t!("keychain-none-sealed")]
        };
        let make = self.button(
            "keychain-make",
            if self.busy {
                t!("keychain-making")
            } else {
                t!("keychain-make")
            },
            ButtonKind::Primary,
            true,
            cx,
            |this, _, cx| {
                this.call(
                    |k| k.make(&device_name()),
                    |this, code, cx| this.show_code(code, None, cx),
                    cx,
                )
            },
        );
        self.ask(
            t!("keychain-none"),
            lines,
            None,
            vec![make.into_any_element()],
        )
    }

    /// There is a keychain, and this computer is not one of its devices.
    fn render_outside(&self, why: Outside, cx: &mut Context<Self>) -> AnyElement {
        let use_code = self
            .button(
                "keychain-use-code",
                t!("keychain-use-code"),
                ButtonKind::Outline,
                true,
                cx,
                |this, window, cx| {
                    this.go(Mode::Recover, cx);
                    this.refocus = false;
                    window.focus(&this.code.focus_handle(cx), cx);
                },
            )
            .into_any_element();
        let Outside::Waiting { numbers, matched } = why else {
            let line = match why {
                Outside::Removed => t!("keychain-outside-removed"),
                Outside::Replaced => t!("keychain-outside-replaced"),
                Outside::Unknown => t!("keychain-outside-unknown"),
                _ => t!("keychain-outside-new"),
            };
            let ask = self.button(
                "keychain-ask",
                t!("keychain-ask"),
                ButtonKind::Primary,
                true,
                cx,
                |this, _, cx| {
                    this.call(|k| k.ask_to_join(&device_name()), |_, (), _| {}, cx);
                },
            );
            return div()
                .flex()
                .flex_col()
                .gap(ui::sp(24.))
                .child(self.ask(
                    t!("keychain-outside"),
                    [line],
                    None,
                    vec![use_code, ask.into_any_element()],
                ))
                .child(self.start_over(cx))
                .into_any_element();
        };
        let shown = numbers.clone();
        let mut actions = vec![use_code];
        if !matched {
            actions.push(
                self.button(
                    "keychain-match",
                    t!("keychain-match"),
                    ButtonKind::Primary,
                    true,
                    cx,
                    move |this, _, cx| {
                        let shown = shown.clone();
                        this.call(move |k| k.numbers_match(&shown), |_, (), _| {}, cx);
                    },
                )
                .into_any_element(),
            );
        }
        let lines = if matched {
            vec![t!("keychain-waiting-matched")]
        } else {
            vec![t!("keychain-waiting"), t!("keychain-waiting-differ")]
        };
        self.ask(
            t!("keychain-waiting-title"),
            lines,
            Some(six(&numbers)),
            actions,
        )
    }

    fn start_over(&self, cx: &mut Context<Self>) -> AnyElement {
        group(vec![
            row(
                t!("keychain-lost"),
                t!("keychain-lost-hint"),
                self.button(
                    "keychain-start-over",
                    t!("keychain-delete-open"),
                    ButtonKind::Danger,
                    true,
                    cx,
                    |this, _, cx| this.go(Mode::Delete, cx),
                )
                .into_any_element(),
            )
            .into_any_element(),
        ])
    }

    fn render_open(&self, open: &Open, cx: &mut Context<Self>) -> AnyElement {
        let can = !open.offline;
        let mut parts: Vec<AnyElement> = Vec::new();
        if open.offline {
            parts.push(group(vec![
                row(
                    t!("keychain-offline"),
                    t!("keychain-offline-hint"),
                    div().into_any_element(),
                )
                .into_any_element(),
            ]));
        }
        parts.extend(self.note.as_ref().map(note));
        if !open.waiting.is_empty() {
            let rows = open.waiting.iter().enumerate().map(|(i, a)| {
                let asking = a.clone();
                line(
                    ("keychain-asking", i),
                    a.name.clone().into(),
                    t!("keychain-asks"),
                    self.button(
                        ("keychain-compare", i),
                        t!("keychain-compare"),
                        ButtonKind::Primary,
                        !open.offline,
                        cx,
                        move |this, _, cx| this.go(Mode::Compare(asking.clone()), cx),
                    )
                    .into_any_element(),
                )
            });
            parts.push(titled(&t!("keychain-asking"), rows.collect()));
        }
        parts.push(self.render_secrets(open, cx));
        parts.extend(self.render_projects(open, cx));
        parts.push(self.render_devices(open, cx));
        let made = open.contents.code_made;
        parts.push(titled(
            &t!("keychain-recovery"),
            vec![
                row(
                    t!("keychain-code"),
                    if made == 0 {
                        t!("keychain-code-hint")
                    } else {
                        t!("keychain-code-made", date = short_date(made))
                    },
                    self.button(
                        "keychain-new-code",
                        t!("keychain-new-code"),
                        ButtonKind::Outline,
                        can,
                        cx,
                        |this, _, cx| this.go(Mode::NewCode, cx),
                    )
                    .into_any_element(),
                )
                .into_any_element(),
                row(
                    t!("keychain-delete"),
                    t!("keychain-delete-hint"),
                    self.button(
                        "keychain-delete",
                        t!("keychain-delete-open"),
                        ButtonKind::Danger,
                        can,
                        cx,
                        |this, _, cx| this.go(Mode::Delete, cx),
                    )
                    .into_any_element(),
                )
                .into_any_element(),
            ],
        ));
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(GAP))
            .children(parts)
            .into_any_element()
    }

    fn render_secrets(&self, open: &Open, cx: &mut Context<Self>) -> AnyElement {
        let contents = &open.contents;
        let many = contents.secrets.len() >= SEARCH_FROM;
        let query = if many {
            self.search.read(cx).text().to_string()
        } else {
            String::new()
        };
        let environments = self.store.read(cx).environments().to_vec();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, e) in found(contents, &query).into_iter().enumerate() {
            let entry = e.clone();
            rows.push(line(
                ("keychain-secret", i),
                e.name.clone().into(),
                match works_in(e, &environments) {
                    place if e.hosts.is_empty() => place,
                    place => t!(
                        "keychain-secret-hint",
                        hosts = e.hosts.join(", "),
                        place = place.to_string()
                    ),
                },
                self.button(
                    ("keychain-edit", i),
                    t!("keychain-edit"),
                    ButtonKind::Ghost,
                    !open.offline,
                    cx,
                    move |this, window, cx| this.open_form(Some(&entry), None, window, cx),
                )
                .aria_label(t!("keychain-edit-named", name = &e.name))
                .into_any_element(),
            ));
        }
        if rows.is_empty() {
            let (title, hint) = if contents.secrets.is_empty() {
                (t!("keychain-empty"), t!("keychain-empty-hint"))
            } else {
                (t!("keychain-no-match", query = &query), "".into())
            };
            rows.push(row(title, hint, div().into_any_element()).into_any_element());
        }
        let add = self.button(
            "keychain-add",
            t!("keychain-add"),
            // A device that waits has the one main button.
            if open.waiting.is_empty() {
                ButtonKind::Primary
            } else {
                ButtonKind::Outline
            },
            !open.offline,
            cx,
            |this, window, cx| this.open_form(None, None, window, cx),
        );
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .children(many.then(|| ui::field().child(self.search.clone())))
            .child(titled(&t!("keychain-secrets"), rows))
            .child(div().flex().child(add))
            .into_any_element()
    }

    fn render_devices(&self, open: &Open, cx: &mut Context<Self>) -> AnyElement {
        let rows = open.contents.devices.iter().enumerate().map(|(i, d)| {
            let mine = d.id == open.me;
            let (id, name) = (d.id.clone(), d.name.clone());
            let control = if mine {
                div().into_any_element()
            } else {
                self.button(
                    ("keychain-remove-device", i),
                    t!("keychain-remove"),
                    ButtonKind::Ghost,
                    !open.offline,
                    cx,
                    move |this, _, cx| {
                        this.go(
                            Mode::RemoveDevice {
                                id: id.clone(),
                                name: name.clone(),
                            },
                            cx,
                        )
                    },
                )
                .aria_label(t!("keychain-remove-named", name = &d.name))
                .into_any_element()
            };
            line(
                ("keychain-device", i),
                d.name.clone().into(),
                if mine {
                    t!("keychain-this-device")
                } else {
                    t!("keychain-approved", date = short_date(d.since))
                },
                control,
            )
        });
        titled(&t!("keychain-devices"), rows.collect())
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        // Said at once, before the rest is filled in.
        let plan = core::plan_sign_in(self.value.read(cx).text());
        let typed = |f: &Entity<TextInput>| !f.read(cx).text().trim().is_empty();
        let ready = typed(&self.name)
            && (!form.in_cloud() || typed(&self.hosts) && typed(&self.variable))
            && (form.was.is_some() || typed(&self.value))
            && !plan;
        let title = match (&form.was, &form.from) {
            (Some((name, _)), _) => t!("keychain-form-edit", name = name),
            (None, Some(from)) => t!("keychain-form-move", name = &from.saved.name),
            (None, None) => t!("keychain-form-add"),
        };
        let value_hint = match form.was {
            Some(_) => t!("keychain-value-keep"),
            None => t!("keychain-value-hint"),
        };
        let fields = div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .child(labelled(t!("keychain-name"), &self.name, None))
            .child(labelled(
                t!("keychain-value"),
                &self.value,
                (!plan).then_some(value_hint),
            ))
            .children(plan.then(|| note(&(Refused::PlanSignIn.to_string().into(), true))));

        let mut places = vec![
            self.switch(
                "keychain-computers".into(),
                t!("keychain-place-computers"),
                t!("keychain-place-computers-hint"),
                form.computers,
                cx,
                |form| form.computers = !form.computers,
            ),
            self.switch(
                "keychain-every".into(),
                t!("keychain-place-every"),
                if form.every {
                    t!("keychain-place-every-hint")
                } else {
                    t!("keychain-place-every-needs")
                },
                form.every,
                cx,
                |form| form.every = !form.every,
            ),
        ];
        let each = (self.store.read(cx).environments().to_vec().into_iter())
            .enumerate()
            .map(|(i, e)| {
                let label = e.label.clone();
                let row = self.switch(
                    format!("keychain-place-{}", e.label).into(),
                    e.name.clone(),
                    t!("keychain-place-cloud"),
                    form.labels.contains(&e.label),
                    cx,
                    move |form| {
                        if form.labels.contains(&label) {
                            form.labels.retain(|l| *l != label);
                        } else {
                            form.labels.push(label.clone());
                        }
                    },
                );
                div()
                    .when(i > 0, |d| {
                        d.border_t_1().border_color(theme::border_subtle())
                    })
                    .child(row)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let (each_at, cloud_at) = {
            let mut folds = self.folds.borrow_mut();
            (
                folds.track("each-environment", !form.every && !each.is_empty()),
                folds.track("cloud-fields", form.in_cloud()),
            )
        };
        // One row of the card, so its lines go with them.
        places.extend(each_at.rows(0., vec![div().children(each).into_any_element()]));
        self.follow_fold(&cloud_at);

        let save = self.button(
            "keychain-save",
            if self.busy {
                t!("keychain-saving")
            } else {
                t!("keychain-save")
            },
            ButtonKind::Primary,
            ready,
            cx,
            |this, _, cx| this.save(cx),
        );
        let mut actions = Vec::new();
        if let Some((name, _)) = &form.was {
            let (id, name) = (form.id.clone(), name.clone());
            actions.push(
                self.button(
                    "keychain-delete-secret",
                    t!("keychain-delete-secret"),
                    ButtonKind::Danger,
                    true,
                    cx,
                    move |this, _, cx| {
                        this.clear_value(cx);
                        this.go(
                            Mode::DeleteSecret {
                                id: id.clone(),
                                name: name.clone(),
                            },
                            cx,
                        )
                    },
                )
                .into_any_element(),
            );
            actions.push(div().flex_1().into_any_element());
        }
        actions.push(self.cancel(cx));
        actions.push(save.into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(FORM_GAP))
            .child(div().ty(Type::Heading).child(title))
            .children((form.was.is_none() && form.from.is_none()).then(|| self.presets(cx)))
            .child(fields)
            .child(titled(&t!("keychain-places"), places))
            .children(cloud_at.rows(FORM_GAP, vec![self.cloud_fields()]))
            .children(self.note.as_ref().map(note))
            .child(buttons(actions))
            .into_any_element()
    }

    /// What only a cloud environment needs to know.
    fn cloud_fields(&self) -> AnyElement {
        let at = self.cloud_at.clone();
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .child(labelled(
                t!("keychain-hosts"),
                &self.hosts,
                Some(t!("keychain-hosts-hint")),
            ))
            .child(labelled(
                t!("keychain-variable-label"),
                &self.variable,
                Some(t!("keychain-variable-hint")),
            ))
            .child(paragraph(t!("keychain-few-permissions")))
            .child(
                gpui::canvas(move |bounds, _, _| at.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .into_any_element()
    }

    /// The hosts and the variable are about to unfold.
    fn unfold(&self) {
        self.cloud_at.set(None);
        self.following.set(true);
    }

    /// Scrolls down as the fields unfold, as far as they are open.
    fn follow_fold(&self, at: &FoldAt) {
        if !self.following.get() {
            return;
        }
        let Some(fields) = self.cloud_at.get() else {
            return;
        };
        let end = fields.top() + fields.size.height * at.t + ui::sp(FORM_GAP);
        let below = end - self.scroll.bounds().bottom();
        if below > px(0.) {
            let mut offset = self.scroll.offset();
            offset.y -= below;
            self.scroll.set_offset(offset);
        }
        if at.t >= 1. {
            self.following.set(false);
        }
    }

    /// The agents' own keys, which fill in all but the value.
    fn presets(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, known: &'static Known, cx: &mut Context<Self>| {
            // l10n: the names services give their keys.
            self.button(
                id,
                known.name.into(),
                ButtonKind::Outline,
                true,
                cx,
                move |this, window, cx| {
                    this.fill_from(known, cx);
                    window.focus(&this.value.focus_handle(cx), cx);
                    cx.notify();
                },
            )
        };
        div()
            .flex()
            .flex_wrap()
            .gap(ui::sp(8.))
            .child(button("keychain-preset-anthropic", &core::ANTHROPIC, cx))
            .child(button("keychain-preset-openai", &core::OPENAI, cx))
            .into_any_element()
    }

    fn switch(
        &self,
        id: SharedString,
        title: SharedString,
        hint: SharedString,
        on: bool,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Form) + 'static,
    ) -> AnyElement {
        super::toggle_row(id, title, hint, on)
            .map(ui::focusable)
            // action: none, it acts inside the keychain page.
            .on_click(cx.listener(move |this, _, window, cx| {
                let Mode::Form(form) = &mut this.mode else {
                    return;
                };
                if this.busy {
                    return;
                }
                let was = form.in_cloud();
                flip(form);
                form.placed = true;
                match (was, form.in_cloud()) {
                    (false, true) => this.unfold(),
                    (true, false) => {
                        this.following.set(false);
                        // A field that folds away cannot hear Escape.
                        let typing = [&this.hosts, &this.variable]
                            .iter()
                            .any(|f| f.focus_handle(cx).is_focused(window));
                        if typing {
                            window.focus(&this.focus, cx);
                        }
                    }
                    _ => {}
                }
                this.edited(cx);
            }))
            .into_any_element()
    }

    fn render_code(
        &self,
        code: &RecoveryCode,
        kept: bool,
        removed: Option<&String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let groups: Vec<&str> = code.expose().split(' ').collect();
        let lines: Vec<String> = groups.chunks(4).map(|c| c.join(" ")).collect();
        let mut text = vec![t!("keychain-code-why")];
        if let Some(name) = removed {
            text.insert(0, t!("keychain-code-removed", name = name));
        }
        let copy = self.button(
            "keychain-code-copy",
            t!("keychain-code-copy"),
            ButtonKind::Outline,
            true,
            cx,
            |this, _, cx| {
                if let Mode::Code { code, kept, .. } = &mut this.mode {
                    cx.write_clipboard(
                        ClipboardKind::Standard,
                        ClipboardItem::new_string(code.expose().to_string()),
                    );
                    *kept = true;
                    this.note = Some((t!("keychain-code-copied"), false));
                    cx.notify();
                }
            },
        );
        let file = self.button(
            "keychain-code-save",
            t!("keychain-code-save"),
            ButtonKind::Outline,
            true,
            cx,
            |this, _, cx| this.save_code(cx),
        );
        let tick = div()
            .id("keychain-code-tick")
            .role(Role::CheckBox)
            .aria_label(t!("keychain-code-tick"))
            .aria_toggled(ui::toggled(kept))
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .cursor_pointer()
            .map(ui::focusable)
            .child(ui::check_box(kept))
            .child(
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .child(t!("keychain-code-tick")),
            )
            // action: none, it acts inside the keychain page.
            .on_click(cx.listener(|this, _, _, cx| {
                if let Mode::Code { kept, .. } = &mut this.mode {
                    *kept = !*kept;
                    cx.notify();
                }
            }));
        let done = self.button(
            "keychain-code-done",
            t!("keychain-code-done"),
            ButtonKind::Primary,
            kept,
            cx,
            |this, _, cx| this.go(Mode::Main, cx),
        );
        self.ask(
            t!("keychain-code-title"),
            text,
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(12.))
                    .child(big(lines))
                    .child(tick)
                    .into_any_element(),
            ),
            vec![
                copy.into_any_element(),
                file.into_any_element(),
                div().flex_1().into_any_element(),
                done.into_any_element(),
            ],
        )
    }

    fn render_mode(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.mode {
            Mode::Main => self.render_main(cx),
            Mode::Form(form) => self.render_form(form, cx),
            Mode::Code {
                code,
                kept,
                removed,
            } => self.render_code(code, *kept, removed.as_ref(), cx),
            Mode::DeleteSecret { id, name } => {
                let id = id.clone();
                let act = self.button(
                    "keychain-delete-yes",
                    t!("keychain-delete-secret-yes"),
                    ButtonKind::Danger,
                    true,
                    cx,
                    move |this, _, cx| {
                        let id = id.clone();
                        this.call(
                            move |k| k.change(&Change::Delete(id)),
                            |this, _, cx| this.go(Mode::Main, cx),
                            cx,
                        )
                    },
                );
                self.ask(
                    t!("keychain-delete-secret-title", name = name),
                    [t!("keychain-delete-secret-hint")],
                    None,
                    vec![self.cancel(cx), act.into_any_element()],
                )
            }
            Mode::Compare(asking) => {
                let (yes, no) = (asking.id.clone(), asking.id.clone());
                let back = |this: &mut Self, (), cx: &mut Context<Self>| this.go(Mode::Main, cx);
                let decline = self.button(
                    "keychain-decline",
                    t!("keychain-decline"),
                    ButtonKind::Ghost,
                    true,
                    cx,
                    move |this, _, cx| {
                        let id = no.clone();
                        this.call(move |k| k.decline(&id), back, cx)
                    },
                );
                let approve = self.button(
                    "keychain-approve",
                    t!("keychain-match"),
                    ButtonKind::Primary,
                    true,
                    cx,
                    move |this, _, cx| {
                        let id = yes.clone();
                        this.call(move |k| k.approve(&id), back, cx)
                    },
                );
                self.ask(
                    t!("keychain-compare-title", name = &asking.name),
                    [
                        t!("keychain-compare-hint", name = &asking.name),
                        t!("keychain-compare-differ"),
                    ],
                    Some(six(&asking.numbers)),
                    vec![
                        self.cancel(cx),
                        div().flex_1().into_any_element(),
                        decline.into_any_element(),
                        approve.into_any_element(),
                    ],
                )
            }
            Mode::RemoveDevice { id, name } => {
                let (id, name_of) = (id.clone(), name.clone());
                let act = self.button(
                    "keychain-remove-yes",
                    t!("keychain-remove"),
                    ButtonKind::Danger,
                    true,
                    cx,
                    move |this, _, cx| {
                        let (id, name) = (id.clone(), name_of.clone());
                        this.call(
                            move |k| k.remove_device(&id),
                            |this, code, cx| this.show_code(code, Some(name), cx),
                            cx,
                        )
                    },
                );
                self.ask(
                    t!("keychain-remove-title", name = name),
                    [t!("keychain-remove-hint"), t!("keychain-remove-code")],
                    None,
                    vec![self.cancel(cx), act.into_any_element()],
                )
            }
            Mode::NewCode => {
                let act = self.button(
                    "keychain-new-code-yes",
                    t!("keychain-new-code"),
                    ButtonKind::Primary,
                    true,
                    cx,
                    |this, _, cx| {
                        this.call(
                            |k| k.new_recovery_code(),
                            |this, code, cx| this.show_code(code, None, cx),
                            cx,
                        )
                    },
                );
                self.ask(
                    t!("keychain-new-code-title"),
                    [t!("keychain-new-code-hint")],
                    None,
                    vec![self.cancel(cx), act.into_any_element()],
                )
            }
            Mode::Recover => {
                let ready = !self.code.read(cx).text().trim().is_empty();
                let act = self.button(
                    "keychain-recover",
                    t!("keychain-recover"),
                    ButtonKind::Primary,
                    ready,
                    cx,
                    |this, _, cx| this.recover(cx),
                );
                self.ask(
                    t!("keychain-use-code"),
                    [t!("keychain-recover-hint")],
                    Some(ui::field().child(self.code.clone()).into_any_element()),
                    vec![self.cancel(cx), act.into_any_element()],
                )
            }
            Mode::Delete => {
                let act = self.button(
                    "keychain-delete-all-yes",
                    t!("keychain-delete"),
                    ButtonKind::Danger,
                    true,
                    cx,
                    |this, _, cx| {
                        let lock = this.store.read(cx).lock_every_environment();
                        this.call(
                            move |k| {
                                lock()?;
                                k.delete()
                            },
                            |this, (), cx| this.go(Mode::Main, cx),
                            cx,
                        )
                    },
                );
                self.ask(
                    t!("keychain-delete-title"),
                    [t!("keychain-delete-all-hint")],
                    None,
                    vec![self.cancel(cx), act.into_any_element()],
                )
            }
        }
    }
}

fn paragraph(text: SharedString) -> gpui::Div {
    div()
        .ty(Type::Body)
        .text_color(theme::text_muted())
        .child(text)
}

fn note((text, failed): &(SharedString, bool)) -> AnyElement {
    div()
        .ty(Type::Body)
        .text_color(if *failed {
            theme::danger().into()
        } else {
            theme::text_muted()
        })
        .child(text.clone())
        .into_any_element()
}

fn buttons(actions: Vec<AnyElement>) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui::sp(8.))
        .children(actions)
}

/// The six numbers, in the two lines both devices show them in.
fn six(numbers: &[String; 6]) -> AnyElement {
    big(numbers.chunks(3).map(|three| three.join("  ")).collect()).into_any_element()
}

/// Something to read off the screen, group by group.
fn big(lines: Vec<String>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(ui::sp(4.))
        .py(ui::sp(16.))
        .rounded(ui::rad(ui::RADIUS))
        .bg(theme::fill_raised())
        .border_1()
        .border_color(theme::border_subtle())
        .children(lines.into_iter().map(|l| {
            div()
                .ty(Type::Title)
                .font_family(theme::FONT_MONO)
                .text_color(theme::text())
                .child(l)
        }))
}

/// A field under its name, with a hint under it.
fn labelled(
    name: SharedString,
    input: &Entity<TextInput>,
    hint: Option<SharedString>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(6.))
        .child(
            div()
                .ty(Type::Label)
                .text_color(theme::text_muted())
                .child(name),
        )
        .child(ui::field().child(input.clone()))
        .children(hint.map(|h| {
            div()
                .ty(Type::Caption)
                .line_height(px(16.))
                .text_color(theme::text_subtle())
                .child(h)
        }))
}

/// `row` for text of any length: each line is cut, and the tooltip has all.
fn line(
    id: impl Into<gpui::ElementId>,
    title: SharedString,
    hint: SharedString,
    control: AnyElement,
) -> AnyElement {
    let long = title.chars().count() > LONG || hint.chars().count() > LONG;
    let all: SharedString = format!("{title}\n{hint}").into();
    row_frame()
        .id(id)
        .when(long, |d| d.tooltip(ui::tip_text(all)))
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
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .ty(Type::Caption)
                        .line_height(px(16.))
                        .text_color(theme::text_subtle())
                        .truncate()
                        .child(hint),
                ),
        )
        .child(control)
        .into_any_element()
}

impl Render for KeychainPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) {
            window.focus(&self.focus, cx);
        }
        let body = div()
            .w_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.escape(cx);
                }
            }))
            .child(self.render_mode(cx))
            .child(self.projects.announcer());
        self.folds.borrow_mut().drawn(window);
        self.projects.drawn(window);
        if self.following.get() {
            // The first draw says where the fields are, the next one scrolls.
            window.request_animation_frame();
        }
        crate::subnav::page(
            body,
            "keychain",
            self.mode.key(),
            usize::from(self.has_title()),
            crate::subnav::Run::Across,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(cloud: Cloud, computers: bool) -> Entry {
        let mut contents = Contents::default();
        contents
            .apply(
                &Change::Save(Draft {
                    id: "a".into(),
                    name: "Stripe".into(),
                    variable: "STRIPE_API_KEY".into(),
                    hosts: vec!["api.stripe.com".into()],
                    value: Some("made-up".into()),
                    cloud,
                    computers,
                    was: None,
                }),
                1,
            )
            .unwrap();
        contents.secrets.remove(0)
    }

    #[test]
    fn a_secret_says_where_it_works() {
        let known = [Environment {
            label: "aaaa".into(),
            name: "lumen".into(),
        }];
        let says = |cloud, computers| works_in(&entry(cloud, computers), &known).to_string();
        let some = |l: &[&str]| Cloud::Only(l.iter().map(|l| l.to_string()).collect());
        assert_eq!(says(some(&["aaaa"]), true), "lumen and your computers");
        assert_eq!(
            says(some(&["aaaa", "gone"]), false),
            "lumen, a cloud environment"
        );
        assert_eq!(says(some(&[]), true), "your computers only");
        assert_eq!(says(some(&[]), false), "nowhere");
        assert_eq!(says(Cloud::Every, false), "every cloud environment");
    }

    #[test]
    fn hosts_and_a_variable_are_held_to_the_rules_only_for_a_cloud_environment() {
        let mut form = Form {
            id: "a".into(),
            was: None,
            computers: true,
            every: false,
            labels: Vec::new(),
            placed: false,
            filled: None,
            from: None,
        };
        let typed = |form: &Form| form.held("not one".into(), "api.x.ai localhost");
        assert!(!form.in_cloud());
        assert_eq!(typed(&form), (String::new(), vec!["api.x.ai".into()]));
        let good = form.held("STRIPE_API_KEY".into(), "api.stripe.com");
        assert_eq!(
            good,
            ("STRIPE_API_KEY".into(), vec!["api.stripe.com".into()])
        );

        form.labels.push("lumen".into());
        assert!(form.in_cloud());
        assert_eq!(typed(&form).0, "not one");
        assert_eq!(typed(&form).1, ["api.x.ai", "localhost"]);
        form.labels.clear();
        form.every = true;
        assert!(form.in_cloud());
    }

    #[test]
    fn hosts_are_split_as_people_type_them() {
        assert_eq!(
            core::hosts_typed(" sentry.io, *.sentry.io  api.x.ai,"),
            ["sentry.io", "*.sentry.io", "api.x.ai"]
        );
    }

    #[test]
    fn a_search_reads_names_hosts_and_variables() {
        let mut c = Contents::default();
        c.secrets.push(entry(Cloud::Every, true));
        for hit in ["stri", "API.stripe".to_lowercase().as_str(), "api_key", ""] {
            assert_eq!(found(&c, hit).len(), 1, "{hit}");
        }
        assert!(found(&c, "sentry").is_empty());
    }
}
