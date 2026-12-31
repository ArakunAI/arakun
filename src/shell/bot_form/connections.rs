//! What a bot may use: the services the person signed in to in Arakun and,
//! for a bot on Claude Code, those they have there. Signing in and out counts
//! at once and for every bot; what this bot may do with each waits for Save,
//! as the rest of the form.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};

use super::*;
use crate::bots::autonomy::Level;
use crate::bots::own_tools;
use crate::bots::remote::{self, KNOWN, NotAdded, Site, Sites};
use crate::bots::service::{self, Access, Account, Connection, LINEAR, Service, Services, State};
use crate::logos;
use crate::secret::Secret;

/// Tools named in a row before the rest are counted.
const NAMED: usize = 4;
/// In `Connect::looking`, for all of those in Claude Code.
const CLAUDE: &str = "claude";

/// A sign-in that is waited for. Gone, it stops.
struct Signing {
    url: String,
    /// The page it opened in the browser.
    page: Option<String>,
    /// That page's link was copied.
    copied: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for Signing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The part of the form with the services.
pub(super) struct Connect {
    known: Services,
    sites: Sites,
    /// There is a Linear key in Arakun.
    linear: bool,
    /// The service whose tools are shown.
    pub open: Option<String>,
    /// The list of services to add is open.
    pub adding: bool,
    pub query: Entity<TextInput>,
    pub key: Entity<TextInput>,
    /// The address that asked for a key.
    wants_key: Option<String>,
    /// The field for it was just added, and gets the focus.
    pub focus_key: bool,
    signing: Vec<Signing>,
    /// Why an address was not added.
    failed: Vec<(String, SharedString)>,
    /// The services being asked for their tools.
    looking: HashSet<String>,
    /// Why Claude Code did not say its services.
    not_looked: Option<String>,
}

impl Connect {
    pub(super) fn new(cx: &mut Context<BotForm>) -> Self {
        let root = store::root();
        let field = |hint: SharedString, secret: bool, cx: &mut Context<BotForm>| {
            cx.new(|cx| {
                let i = TextInput::new(hint, cx).tab_stop();
                if secret { i.secret() } else { i }
            })
        };
        Connect {
            known: store::services(&root).load(),
            sites: store::sites(&root).load(),
            linear: !crate::linear::sessions().is_empty(),
            open: None,
            adding: false,
            query: field(t!("bots-connect-search"), false, cx),
            key: field(t!("bots-connect-key"), true, cx),
            wants_key: None,
            focus_key: false,
            signing: Vec::new(),
            failed: Vec::new(),
            looking: HashSet::new(),
            not_looked: None,
        }
    }

    fn read(&mut self) {
        let root = store::root();
        self.known = store::services(&root).load();
        self.sites = store::sites(&root).load();
    }

    /// The name of the service that is open.
    pub(super) fn open_name(&self) -> SharedString {
        let open = self.open.as_deref().unwrap_or_default();
        self.known.label(open).to_string().into()
    }

    fn site_at(&self, url: &str) -> Option<&Site> {
        self.sites.sites.iter().find(|s| s.url == url)
    }

    fn why(&self, url: &str) -> Option<&SharedString> {
        let of = self.failed.iter().find(|(u, _)| u == url);
        of.map(|(_, why)| why)
    }
}

/// One service the list offers to add.
#[derive(Clone, Debug, PartialEq)]
enum Offer {
    Known(&'static remote::Known),
    /// What is typed is the address of one.
    Address(String),
}

impl Offer {
    fn url(&self) -> &str {
        match self {
            Offer::Known(k) => k.url,
            Offer::Address(url) => url,
        }
    }
}

/// What a service Arakun knows is for.
fn about(id: &str) -> SharedString {
    match id {
        "notion" => t!("bots-connect-about-notion"),
        "atlassian" => t!("bots-connect-about-atlassian"),
        "sentry" => t!("bots-connect-about-sentry"),
        "vercel" => t!("bots-connect-about-vercel"),
        "supabase" => t!("bots-connect-about-supabase"),
        "figma" => t!("bots-connect-about-figma"),
        "todoist" => t!("bots-connect-about-todoist"),
        "clickup" => t!("bots-connect-about-clickup"),
        "airtable" => t!("bots-connect-about-airtable"),
        "gitlab" => t!("bots-connect-about-gitlab"),
        "posthog" => t!("bots-connect-about-posthog"),
        "cloudflare" => t!("bots-connect-about-cloudflare"),
        "neon" => t!("bots-connect-about-neon"),
        "netlify" => t!("bots-connect-about-netlify"),
        "intercom" => t!("bots-connect-about-intercom"),
        "granola" => t!("bots-connect-about-granola"),
        "zapier" => t!("bots-connect-about-zapier"),
        "context7" => t!("bots-connect-about-context7"),
        _ => SharedString::default(),
    }
}

/// What the list offers for what is typed.
fn offers(query: &str) -> Vec<Offer> {
    if let Some(url) = remote::address(query) {
        let same = |k: &&remote::Known| k.url.trim_end_matches('/') == url.trim_end_matches('/');
        return vec![match KNOWN.iter().find(same) {
            Some(k) => Offer::Known(k),
            None => Offer::Address(url),
        }];
    }
    let want = query.trim().to_lowercase();
    KNOWN
        .iter()
        .filter(|k| {
            k.name.to_lowercase().contains(&want) || about(k.id).to_lowercase().contains(&want)
        })
        .map(Offer::Known)
        .collect()
}

/// `notion-search` and `searchPages`, of the service `Notion`, as people say
/// them: `Search`, `Search pages`.
fn spoken(tool: &str, service: &str) -> String {
    let mut words: Vec<String> = vec![String::new()];
    let mut before = ' ';
    for c in tool.chars() {
        if !c.is_alphanumeric() {
            words.push(String::new());
        } else {
            if c.is_uppercase() && before.is_lowercase() {
                words.push(String::new());
            }
            if let Some(w) = words.last_mut() {
                w.extend(c.to_lowercase());
            }
        }
        before = c;
    }
    words.retain(|w| !w.is_empty());
    if words.len() > 1 && words[0] == service.to_lowercase() {
        words.remove(0);
    }
    let said = words.join(" ");
    let mut chars = said.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => tool.to_string(),
    }
}

/// The first of `names`, and how many more there are.
fn some_of(names: &[String]) -> SharedString {
    // One more is as short as its count.
    if names.len() <= NAMED + 1 {
        return names.join(", ").into();
    }
    t!(
        "bots-connect-more",
        names = names[..NAMED].join(", "),
        count = names.len() - NAMED
    )
}

/// The square in front of a service: its logo on its color.
fn logo(name: &str, url: &str) -> gpui::Div {
    logos::tile(logos::mark(name, url), 32.)
}

/// A row of the list: the square, the name over a line, and what is at the
/// right.
fn row(tile: gpui::Div, words: impl IntoElement, right: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(12.))
        .py(ui::sp(12.))
        .child(tile)
        .child(words)
        .child(right)
}

fn words(name: SharedString, said: gpui::Div) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .ty(Type::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(said)
}

/// A framed note in place of a list, with the one thing to do about it.
fn note(title: SharedString, says: SharedString, button: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(ui::sp(8.))
        .my(ui::sp(12.))
        .p(ui::sp(16.))
        .rounded(ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .ty(Type::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(quiet(says))
        .child(button)
}

impl BotForm {
    pub(super) fn agent_kind(&self) -> AgentKind {
        AgentKind::from_id(&self.agent.kind)
    }

    /// The bot by name, for a sentence.
    fn called(&self, cx: &App) -> SharedString {
        match self.name_text(cx) {
            n if n.is_empty() => t!("bots-form-this-bot"),
            n => n.into(),
        }
    }

    pub(super) fn has_linear(&self) -> bool {
        self.connections.iter().any(|c| c.service == LINEAR)
    }

    /// The services the bot can use with the agent it has.
    pub(super) fn connected(&self) -> usize {
        let kind = self.agent_kind();
        let usable = |c: &&Connection| match c.service.as_str() {
            LINEAR => true,
            s if s.starts_with(service::OWN_PREFIX) => own_tools::can_hold(kind),
            _ => kind == AgentKind::Claude,
        };
        self.connections.iter().filter(usable).count()
    }

    fn access(&self, service: &str) -> Option<Access> {
        let of = self.connections.iter().find(|c| c.service == service);
        of.map(|c| c.access)
    }

    fn set_access(&mut self, service: &str, access: Option<Access>, cx: &mut Context<Self>) {
        let at = self.connections.iter().position(|c| c.service == service);
        match (at, access) {
            (Some(i), Some(access)) => self.connections[i].access = access,
            (Some(i), None) => {
                self.connections.remove(i);
            }
            (None, Some(access)) => self.connections.push(Connection {
                service: service.to_string(),
                access,
            }),
            (None, None) => {}
        }
        cx.notify();
    }

    // ---- signing in and out ----

    /// Signs in to the service at `url`: in the browser, or with a `key`.
    fn sign_in(&mut self, url: &str, key: Option<Secret>, cx: &mut Context<Self>) {
        if self.connect.signing.iter().any(|s| s.url == url) {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.connect.failed.retain(|(u, _)| u != url);
        self.connect.signing.push(Signing {
            url: url.to_string(),
            page: None,
            copied: false,
            stop: stop.clone(),
        });
        cx.notify();
        let (page, mut pages) = mpsc::unbounded::<String>();
        let (done, ended) = oneshot::channel();
        let at = url.to_string();
        let mine = stop.clone();
        // A thread of its own: it waits minutes for the person.
        std::thread::spawn(move || {
            let canceled = || stop.load(Ordering::Relaxed);
            let open = move |url: &str| {
                let _ = page.unbounded_send(url.to_string());
            };
            let _ = done.send(remote::add(&store::root(), &at, key, &canceled, open));
        });
        let url = url.to_string();
        cx.spawn(async move |this, cx| {
            if let Some(page) = pages.next().await {
                let _ = this.update(cx, |this, cx| {
                    let mut all = this.connect.signing.iter_mut();
                    if let Some(s) = all.find(|s| Arc::ptr_eq(&s.stop, &mine)) {
                        cx.open_url(&page);
                        s.page = Some(page);
                        cx.notify();
                    }
                });
            }
            let added = ended.await.unwrap_or(Err(NotAdded::Canceled));
            let _ = this.update(cx, |this, cx| this.signed_in(&url, &mine, added, cx));
        })
        .detach();
    }

    /// The sign-in at `url` that `stop` stops ended.
    fn signed_in(
        &mut self,
        url: &str,
        stop: &Arc<AtomicBool>,
        added: Result<Service, NotAdded>,
        cx: &mut Context<Self>,
    ) {
        let before = self.connect.signing.len();
        self.connect.signing.retain(|s| !Arc::ptr_eq(&s.stop, stop));
        // The person canceled it, and may have started another since: how it
        // failed is not news, but one that got through is there.
        if self.connect.signing.len() == before && added.is_err() {
            return;
        }
        let mut failed = |why| self.connect.failed.push((url.to_string(), why));
        match added {
            Ok(_) => {
                if self.connect.wants_key.as_deref() == Some(url) {
                    self.connect.wants_key = None;
                    self.connect.key.update(cx, |i, cx| i.clear(cx));
                }
                self.connect.read();
            }
            Err(NotAdded::Canceled) => {}
            Err(NotAdded::NeedsKey) => {
                // A key typed for another service must not go to this one.
                if self.connect.wants_key.replace(url.to_string()).as_deref() != Some(url) {
                    self.connect.key.update(cx, |i, cx| i.clear(cx));
                }
                self.connect.focus_key = true;
            }
            Err(NotAdded::WrongKey) => failed(t!("bots-connect-key-wrong")),
            Err(NotAdded::Failed(why)) => failed(why.into()),
        }
        cx.notify();
    }

    fn stop_signing_in(&mut self, url: &str, cx: &mut Context<Self>) {
        self.connect.signing.retain(|s| s.url != url);
        if self.connect.wants_key.as_deref() == Some(url) {
            self.connect.wants_key = None;
            self.connect.key.update(cx, |i, cx| i.clear(cx));
        }
        cx.notify();
    }

    fn give_key(&mut self, cx: &mut Context<Self>) {
        let key = Self::typed(&self.connect.key, cx);
        if let Some(url) = self.connect.wants_key.clone()
            && !key.is_empty()
        {
            self.sign_in(&url, Some(key.into()), cx);
        }
    }

    /// Signs out of the service that is open, for every bot.
    pub(super) fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask = None;
        window.focus(&self.first, cx);
        let Some(service) = self.connect.open.take() else {
            return cx.notify();
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = service.clone();
            let done = cx
                .background_spawn(async move { remote::remove(&store::root(), &name) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.connect.read();
                match done {
                    Ok(()) => {
                        this.connections.retain(|c| c.service != service);
                        // Done already: nothing for Save to do or lose.
                        if let Some(was) = &mut this.opened {
                            was.connections.retain(|c| c.service != service);
                        }
                    }
                    Err(why) => this.error = Some(t!("bots-connect-not-out", why = why)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks `service` for its tools again; [`CLAUDE`], Claude Code for all of
    /// its services.
    fn look_again(&mut self, service: &str, cx: &mut Context<Self>) {
        if !self.connect.looking.insert(service.to_string()) {
            return;
        }
        cx.notify();
        let service = service.to_string();
        let (done, ended) = oneshot::channel();
        let which = service.clone();
        std::thread::spawn(move || {
            let root = store::root();
            let _ = done.send(match which.as_str() {
                CLAUDE => service::look(&root).map(|_| ()),
                own => remote::look(&root, own).map(|_| ()),
            });
        });
        cx.spawn(async move |this, cx| {
            let said = ended.await.unwrap_or(Ok(()));
            let _ = this.update(cx, |this, cx| {
                this.connect.looking.remove(&service);
                // What went wrong with one is in what is known of it.
                if service == CLAUDE {
                    this.connect.not_looked = said.err();
                }
                this.connect.read();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn on_connect_input(
        &mut self,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Submit | InputEvent::SubmitAlt if *input == self.connect.key => {
                self.give_key(cx);
            }
            InputEvent::Submit | InputEvent::SubmitAlt => {
                let typed = Self::typed(&self.connect.query, cx);
                let first = offers(&typed).into_iter().next();
                let new = first.filter(|o| !typed.is_empty() && !self.is_signed_in(o.url()));
                if let Some(offer) = new {
                    self.sign_in(offer.url(), None, cx);
                }
            }
            InputEvent::Cancel => self.step_back(window, cx),
            InputEvent::Complete => window.focus_next(cx),
            InputEvent::Changed => cx.notify(),
            _ => {}
        }
    }

    fn open_add_service(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connect.adding = true;
        self.connect.query.update(cx, |i, cx| i.clear(cx));
        window.focus(&self.connect.query.focus_handle(cx), cx);
        cx.notify();
    }

    // ---- what it shows ----

    fn is_signed_in(&self, url: &str) -> bool {
        self.connect.site_at(url).is_some_and(|s| {
            let known = self.connect.known.get(&s.service());
            known.is_some_and(|k| k.state != State::NeedsSignIn)
        })
    }

    /// Off, Read only or Ask me first, for `service`.
    fn render_access(
        &self,
        service: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let now = self.access(service);
        let choices = [
            (None, t!("bots-connect-off")),
            (Some(Access::Read), t!("bots-connect-read")),
            (Some(Access::Ask), t!("bots-connect-ask")),
        ];
        let mut track = ui::segmented();
        for (i, (access, label)) in choices.into_iter().enumerate() {
            let to = service.to_string();
            track = track.child(
                ui::segment(("bot-form-use", i), None, label.clone(), now == access)
                    .aria_label(format!("{name}: {label}"))
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_access(&to, access, cx);
                    })),
            );
        }
        div()
            .id(SharedString::from(format!("bot-form-access-{service}")))
            .flex_none()
            .child(track)
    }

    fn sign_in_button(
        &self,
        url: &str,
        name: &str,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let to = url.to_string();
        let said = format!("{label}, {name}");
        ui::button(
            SharedString::from(format!("bot-form-sign-in-{url}")),
            label,
            ButtonKind::Outline,
            true,
        )
        .aria_label(said)
        // action: none, the same as `arakun bot services add`.
        .on_click(cx.listener(move |this, _, _, cx| this.sign_in(&to, None, cx)))
    }

    /// The row of a service that is being signed in to, or that asked for a
    /// key.
    fn render_signing(
        &self,
        url: &str,
        name: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let signing = self.connect.signing.iter().find(|s| s.url == url);
        let wants_key = self.connect.wants_key.as_deref() == Some(url);
        if signing.is_none() && !wants_key {
            return None;
        }
        let says = match (signing, wants_key) {
            (Some(s), _) if s.page.is_some() => t!("bots-connect-in-browser"),
            (Some(_), _) => t!("bots-connect-connecting"),
            (None, _) => t!("bots-connect-wants-key"),
        };
        let (stop, label) = (url.to_string(), t!("dialog-cancel"));
        let said = format!("{label}, {name}");
        let cancel = ui::button(
            SharedString::from(format!("bot-form-stop-{url}")),
            label,
            ButtonKind::Outline,
            true,
        )
        .aria_label(said)
        // action: none, stops what this dialog started.
        .on_click(cx.listener(move |this, _, _, cx| this.stop_signing_in(&stop, cx)));
        // For the browser where the person is signed in to the service, when
        // the usual one is another.
        let copy = signing.filter(|s| s.page.is_some()).map(|s| {
            let label = if s.copied {
                t!("bots-connect-copied")
            } else {
                t!("bots-connect-copy")
            };
            let of = url.to_string();
            ui::button(
                SharedString::from(format!("bot-form-copy-{url}")),
                label.clone(),
                ButtonKind::Ghost,
                true,
            )
            .aria_label(format!("{label}, {name}"))
            .tooltip(ui::tip_text(t!("bots-connect-copy-tip")))
            // action: none, copies a link that only works once.
            .on_click(cx.listener(move |this, _, _, cx| {
                let mut all = this.connect.signing.iter_mut();
                let Some(s) = all.find(|s| s.url == of) else {
                    return;
                };
                if let Some(page) = s.page.clone() {
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        gpui::ClipboardItem::new_string(page),
                    );
                    s.copied = true;
                    cx.notify();
                }
            }))
        });
        let right = div()
            .flex()
            .flex_none()
            .gap(ui::sp(4.))
            .children(copy)
            .child(cancel);
        let why = self.connect.why(url).filter(|_| signing.is_none());
        let says = match why {
            Some(why) => small(why.clone(), theme::error().into()),
            None => quiet(says),
        };
        let ready = signing.is_none() && !self.connect.key.read(cx).text().trim().is_empty();
        Some(
            div()
                .flex()
                .flex_col()
                .child(row(logo(name, url), words(name.clone(), says), right))
                .when(wants_key, |d| {
                    d.child(
                        div()
                            .flex()
                            .gap(ui::sp(12.))
                            .pb(ui::sp(12.))
                            // Under the name, as wide as the square.
                            .child(div().flex_none().w(px(32.)))
                            .child(
                                ui::field()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.connect.key.clone()),
                            )
                            .child(
                                ui::button(
                                    "bot-form-key-add",
                                    t!("bots-connect-key-add"),
                                    ButtonKind::Outline,
                                    ready,
                                )
                                // action: none, the same as
                                // `arakun bot services add`.
                                .on_click(cx.listener(|this, _, _, cx| this.give_key(cx))),
                            ),
                    )
                }),
        )
    }

    /// What a service lets the bot do, under its row.
    fn render_tools(
        &self,
        s: &Service,
        site: Option<&Site>,
        choice: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let asks = self.access(&s.name) != Some(Access::Read);
        let of = |f: fn(&service::Tool) -> bool| -> Vec<String> {
            let tools = s.tools.iter().filter(|t| f(t));
            tools.map(|t| spoken(&t.name, s.label())).collect()
        };
        let groups = [
            (
                t!("bots-connect-reads"),
                of(service::Tool::only_reads),
                theme::text_subtle(),
            ),
            (
                match asks {
                    true => t!("bots-connect-asks"),
                    false => t!("bots-connect-refused"),
                },
                of(|t| !t.reads && !t.deletes),
                theme::attention().into(),
            ),
            (
                match asks {
                    true => t!("bots-connect-deletes"),
                    false => t!("bots-connect-deletes-refused"),
                },
                of(|t| t.deletes),
                theme::error().into(),
            ),
        ];
        let mut card = div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .ml(px(44.))
            .mb(ui::sp(12.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border())
            .when_some(choice, |d, choice| {
                d.child(div().flex().child(choice)).child(line())
            });
        for (title, names, color) in groups {
            if names.is_empty() {
                continue;
            }
            card = card.child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .flex_none()
                            .mt(px(7.))
                            .size(px(7.))
                            .rounded_full()
                            .bg(color),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().ty(Type::Body).child(title))
                            .child(quiet(some_of(&names))),
                    ),
            );
        }
        let from = match (site, s.account) {
            (Some(site), _) => site.host().to_string().into(),
            (None, Account::Claude) => t!("bots-connect-from-account"),
            (None, _) => t!("bots-connect-from-computer"),
        };
        card.child(line()).child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .child(quiet(from).flex_1().min_w_0().truncate())
                .when(site.is_some(), |d| {
                    d.child(
                        ui::button(
                            "bot-form-sign-out",
                            t!("bots-connect-sign-out"),
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, asks over this dialog.
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.ask = Some(Ask::SignOut);
                            window.focus(&this.first, cx);
                            cx.notify();
                        })),
                    )
                }),
        )
    }

    fn render_service(&self, s: &Service, cx: &mut Context<Self>) -> gpui::Div {
        let name: SharedString = s.label().to_string().into();
        let site = self.connect.sites.of(&s.name);
        if let Some(row) = site.and_then(|site| self.render_signing(&site.url, &name, cx)) {
            return row;
        }
        let looking = self.connect.looking.contains(&s.name);
        let why = site.and_then(|site| self.connect.why(&site.url));
        let own = site.is_some();
        let says = match s.state {
            _ if looking => quiet(t!("bots-connect-connecting")),
            _ if why.is_some() => small(why.cloned().unwrap_or_default(), theme::error().into()),
            State::NeedsSignIn if own => {
                small(t!("bots-service-sign-in-again"), theme::attention().into())
            }
            State::NeedsSignIn => {
                small(t!("bots-connect-sign-in-claude"), theme::attention().into())
            }
            State::Failed => small(t!("bots-connect-no-answer"), theme::error().into()),
            State::Connecting => quiet(t!("bots-connect-still")),
            State::Connected => quiet(t!(
                "bots-connect-tools",
                tools = s.tools.len(),
                reads = s.tools.iter().filter(|t| t.only_reads()).count()
            )),
        };
        let button = match (s.state, site) {
            (State::NeedsSignIn, Some(site)) => {
                Some(self.sign_in_button(&site.url, &name, t!("bots-connect-sign-in"), cx))
            }
            (State::Failed, Some(_)) => {
                let again = s.name.clone();
                Some(
                    ui::button(
                        SharedString::from(format!("bot-form-again-{}", s.name)),
                        t!("bots-connect-try-again"),
                        ButtonKind::Outline,
                        !looking,
                    )
                    // action: none, the same as `arakun bot services --refresh`.
                    .on_click(cx.listener(move |this, _, _, cx| this.look_again(&again, cx))),
                )
            }
            _ => None,
        };
        let choice = self.render_access(&s.name, &name, cx).into_any_element();
        // A button takes the place of the choice, which goes under the row.
        let (right, choice) = match button {
            Some(b) => (b.into_any_element(), Some(choice)),
            None => (choice, None),
        };
        let open = self.connect.open.as_deref() == Some(s.name.as_str());
        let to = s.name.clone();
        let arrow = if open {
            "arrow-down01"
        } else {
            "arrow-right01"
        };
        let words = div()
            .id(SharedString::from(format!("bot-form-service-{}", s.name)))
            .map(|d| ui::labelled(d, gpui::Role::Button, name.clone()))
            .aria_expanded(open)
            .map(ui::focusable)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .hover(|d| d.text_color(theme::content()))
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
                            .child(name.clone()),
                    )
                    .child(icon(arrow, 10.).text_color(theme::text_subtle())),
            )
            .child(says)
            // action: none, shows its tools in this dialog.
            .on_click(cx.listener(move |this, _, _, cx| {
                let shown = this.connect.open.take();
                this.connect.open = (shown.as_ref() != Some(&to)).then(|| to.clone());
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .child(row(logo(&name, ""), words, right))
            .when(open, |d| d.child(self.render_tools(s, site, choice, cx)))
    }

    /// A service the bot has that nobody knows any more.
    fn render_gone(&self, service: &str, cx: &mut Context<Self>) -> gpui::Div {
        let name: SharedString = service::label(service).to_string().into();
        let right = self.render_access(service, &name, cx);
        let says = quiet(t!("bots-connect-gone"));
        row(logo(&name, ""), words(name, says), right)
    }

    /// The rows of the services of one kind: those seen, and those the bot
    /// has that were not.
    fn render_services(&self, own: bool, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let all = self.connect.known.services.iter();
        let mut all: Vec<_> = all
            .filter(|s| (s.account == Account::Arakun) == own)
            .collect();
        // A Claude account lists many that nobody ever signed in to.
        // By what the bot had when the form opened: a choice moves no row.
        let had = |s: &Service| {
            let was = self.opened.iter().flat_map(|f| &f.connections);
            was.into_iter().any(|c| c.service == s.name)
        };
        all.sort_by_key(|s| s.state == State::NeedsSignIn && !own && !had(s));
        let mut rows: Vec<_> = all
            .into_iter()
            .map(|s| self.render_service(s, cx))
            .collect();
        for c in &self.connections {
            let is_own = c.service.starts_with(service::OWN_PREFIX);
            let known = c.service == LINEAR || self.connect.known.get(&c.service).is_some();
            if is_own == own && !known {
                rows.push(self.render_gone(&c.service, cx));
            }
        }
        rows
    }

    pub(super) fn render_connections(&self, cx: &mut Context<Self>) -> gpui::Div {
        let bot = self.called(cx);
        let kind = self.agent_kind();
        let held = own_tools::can_hold(kind);
        let wakes = || {
            ui::tag(
                t!("bots-connect-wakes", bot = bot.as_ref()),
                ui::Tone::Neutral,
            )
        };
        let builtin = |tile: gpui::Div,
                       id: &'static str,
                       name: SharedString,
                       says: gpui::Div,
                       right: AnyElement| {
            let words = div()
                .id(id)
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .child(
                            div()
                                .ty(Type::Body)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        )
                        .child(wakes()),
                )
                .child(says);
            row(tile, words, right)
        };
        let add = |id: &'static str, cx: &mut Context<Self>| {
            ui::button_with(
                id,
                Some("add01"),
                t!("bots-connect-add"),
                ButtonKind::Outline,
                true,
            )
            // action: none, lists them in this dialog.
            .on_click(cx.listener(|this, _, window, cx| this.open_add_service(window, cx)))
        };
        let linear_says = match self.connect.linear {
            true => quiet(t!("bots-connect-linear-line")),
            false => small(t!("bots-connect-linear-none"), theme::attention().into()),
        };
        let linear = self.render_access(LINEAR, "Linear", cx).into_any_element();
        let mut col = div()
            .flex()
            .flex_col()
            .child(self.list_head(
                t!("bots-connect-head", bot = bot.as_ref()),
                t!("bots-connect-line"),
                div().children(held.then(|| add("bot-form-service-add", cx))),
            ))
            .child(line())
            .child(builtin(
                logo("GitHub", ""),
                "bot-form-github",
                "GitHub".into(),
                quiet(t!("bots-connect-github-line")),
                quiet(t!("bots-connect-always")).into_any_element(),
            ))
            .child(line())
            .child(builtin(
                logo("Linear", ""),
                "bot-form-linear",
                "Linear".into(),
                linear_says,
                linear,
            ))
            .child(line());
        if !held {
            let agent = kind.label();
            return col.child(note(
                t!("bots-connect-agent", bot = bot.as_ref(), agent = agent),
                t!("bots-connect-agent-line", agent = agent),
                ui::button(
                    "bot-form-change-agent",
                    t!("bots-connect-agent-change"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, another part of this dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.go_in(Section::Agent, window, cx);
                })),
            ));
        }
        let own = self.render_services(true, cx);
        if own.is_empty() {
            col = col.child(note(
                t!("bots-connect-none"),
                t!("bots-connect-none-line"),
                add("bot-form-service-first", cx),
            ));
        }
        for row in own {
            col = col.child(row).child(line());
        }
        if kind == AgentKind::Claude {
            col = col.child(self.render_from_claude(cx));
        }
        let asks = self.connections.iter().any(|c| c.access == Access::Ask);
        col.when(asks && self.autonomy.comment == Level::Never, |d| {
            d.child(quiet(t!("bots-connect-never", bot = bot.as_ref())).pt(ui::sp(12.)))
        })
    }

    fn render_from_claude(&self, cx: &mut Context<Self>) -> gpui::Div {
        let looking = self.connect.looking.contains(CLAUDE);
        let looked = self.connect.known.looked > 0;
        let label = match (looking, looked) {
            (true, _) => t!("bots-connect-looking"),
            (false, true) => t!("bots-connect-look-again"),
            (false, false) => t!("bots-connect-look"),
        };
        let look = ui::button("bot-form-look", label, ButtonKind::Outline, !looking)
            // action: none, the same as `arakun bot services --refresh`.
            .on_click(cx.listener(|this, _, _, cx| this.look_again(CLAUDE, cx)));
        let rows = self.render_services(false, cx);
        let says = match (&self.connect.not_looked, looked) {
            (Some(why), _) => Some(
                small(
                    t!("bots-connect-look-failed", why = why.as_str()),
                    theme::error().into(),
                )
                .line_clamp(3),
            ),
            (None, false) => Some(quiet(t!("bots-connect-not-looked"))),
            (None, true) if rows.is_empty() => Some(quiet(t!("bots-connect-claude-none"))),
            _ => None,
        };
        let mut col = div()
            .flex()
            .flex_col()
            .pt(ui::sp(16.))
            .child(self.list_head(
                t!("bots-connect-claude"),
                t!("bots-connect-claude-line"),
                look,
            ));
        for row in rows {
            col = col.child(line()).child(row);
        }
        col.child(line()).children(says.map(|s| s.pt(ui::sp(12.))))
    }

    pub(super) fn render_add_service(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut col = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(4.))
                    .ml(px(-8.))
                    .child(
                        ui::icon_button(
                            "bot-form-add-back",
                            "arrow-left01",
                            14.,
                            t!("bots-connect-back"),
                        )
                        // action: none, back to the services in this dialog.
                        .on_click(cx.listener(|this, _, window, cx| this.step_back(window, cx))),
                    )
                    .child(
                        div()
                            .ty(Type::Body)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t!("bots-connect-add")),
                    ),
            )
            .child(
                ui::field()
                    .my(ui::sp(12.))
                    .child(icon("search01", 14.).text_color(theme::text_subtle()))
                    .child(div().flex_1().min_w_0().child(self.connect.query.clone())),
            );
        let offers = offers(self.connect.query.read(cx).text());
        for offer in &offers {
            col = col.child(line()).child(self.render_offer(offer, cx));
        }
        col.child(line()).when(offers.is_empty(), |d| {
            d.child(quiet(t!("bots-connect-no-match")).pt(ui::sp(12.)))
        })
    }

    fn render_offer(&self, offer: &Offer, cx: &mut Context<Self>) -> gpui::Div {
        let url = offer.url();
        let site = self.connect.site_at(url);
        let (name, about, label): (SharedString, _, _) = match (offer, site) {
            (Offer::Known(k), _) => (k.name.into(), about(k.id), t!("bots-connect-sign-in")),
            (Offer::Address(_), Some(s)) => (
                s.name.clone().into(),
                s.host().to_string().into(),
                t!("bots-connect-sign-in"),
            ),
            (Offer::Address(_), None) => {
                let host = url.split_once("://").map_or(url, |(_, rest)| rest);
                let host = host.trim_end_matches('/').to_string();
                (
                    host.into(),
                    t!("bots-connect-address"),
                    t!("bots-connect-key-add"),
                )
            }
        };
        if let Some(row) = self.render_signing(url, &name, cx) {
            return row;
        }
        let says = match self.connect.why(url) {
            Some(why) => small(why.clone(), theme::error().into()),
            None => quiet(about),
        };
        let right = match site.filter(|_| self.is_signed_in(url)) {
            Some(site) => self.render_access(&site.service(), &name, cx),
            None => self.sign_in_button(url, &name, label, cx),
        };
        row(logo(&name, url), words(name, says), right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_found_by_its_name_what_it_is_for_or_its_address() {
        let names = |typed: &str| -> Vec<String> {
            offers(typed).iter().map(|o| o.url().to_string()).collect()
        };
        assert_eq!(offers("").len(), KNOWN.len());
        assert_eq!(names(" notion "), ["https://mcp.notion.com/mcp"]);
        assert_eq!(names("jira"), ["https://mcp.atlassian.com/v2/mcp"]);
        assert!(offers("nothing like it").is_empty());
        let vercel = offers("mcp.vercel.com");
        assert!(matches!(vercel.as_slice(), [Offer::Known(k)] if k.id == "vercel"));
        let other = Offer::Address("https://mcp.acme.dev/mcp".into());
        assert_eq!(offers("mcp.acme.dev/mcp"), [other]);
    }

    #[test]
    fn every_known_service_says_what_it_is_for() {
        for k in KNOWN {
            assert!(!about(k.id).is_empty(), "{}", k.id);
        }
    }

    #[test]
    fn tools_read_as_words() {
        for (tool, said) in [
            ("notion-search", "Search"),
            ("get_issue_comments", "Get issue comments"),
            ("searchPages", "Search pages"),
            ("listURLs", "List urls"),
            ("notion", "Notion"),
            ("--", "--"),
        ] {
            assert_eq!(spoken(tool, "Notion"), said);
        }
        let names: Vec<String> = ["A", "B", "C", "D", "E", "F"].map(String::from).into();
        assert_eq!(some_of(&names[..5]), "A, B, C, D, E");
        assert_eq!(some_of(&names), "A, B, C, D and 2 more");
    }
}
