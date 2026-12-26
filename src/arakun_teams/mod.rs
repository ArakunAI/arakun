//! Arakun Teams, the pilot: sign in with GitHub or a code mailed to an
//! address, and the flags the Teams
//! server sets per account. The Teams tab shows only to accounts with the
//! `teams` flag. Named apart from the private `team` hub, which is something else.
//!
//! The app opens GitHub in the browser and gets a code back (`browser`), or
//! runs GitHub's device flow where that can't work. It hands what GitHub gave to
//! the server once and keeps only the session the server answers with, in the
//! system keyring.
//! By email, the server mails a code, and the code typed in is traded for the
//! session the same way.

pub mod api;
pub mod bot;
pub mod bot_guard;
mod browser;
pub mod connection;
mod coord;
pub mod crypto;
pub mod decisions;
pub mod hub;
mod log;
pub mod methods;
pub mod request;
pub mod sign_in;
pub mod socket;
pub mod store;
pub mod view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, AsyncApp, Context, SharedString, Task, WeakEntity};

use crate::cloud::{self, GitHubProof, Poll};
use crate::platform::keyring;
use crate::t;
use api::{ApiError, Me};

/// The keyring entry of the session. A server other than the default keeps
/// its own: a `wrangler dev` server answers 401 to the real session, and that
/// 401 would clear it while the real server still holds it.
fn keyring_account() -> String {
    keyring_account_for(std::env::var(api::URL_ENV).ok().as_deref())
}

/// Keyed by the address as given, not as checked, so a session stored for a
/// server whose address is now wrong can still be found and cleared. The
/// default server under either of its names keeps the one entry.
fn keyring_account_for(url: Option<&str>) -> String {
    let url = url.map_or("", |u| u.trim().trim_end_matches('/'));
    let canonical = cloud::canonical_origin;
    if url.is_empty() || canonical(url) == canonical(api::DEFAULT_URL) {
        "teams-session".into()
    } else {
        format!("teams-session@{url}")
    }
}

/// The session's keyring account (see `store::account`).
fn session_account() -> String {
    store::account(&keyring_account())
}

/// The account as the app names it: `@login` for a GitHub login, and the
/// address as it is for an account made by email, whose login is its address.
/// Hidden while names are redacted.
pub fn account_name(login: &str) -> String {
    if login.contains('@') {
        crate::redact::value(login)
    } else {
        format!("@{}", crate::redact::value(login))
    }
}

/// How the account signs in, for a line under its name.
pub fn signed_in_with(login: &str) -> SharedString {
    if login.contains('@') {
        t!("teams-account-signed-in-email")
    } else {
        t!("teams-account-signed-in-github")
    }
}

/// The account as the rest of the app reaches the Arakun service with it:
/// the relay, the account's servers and its signed-in devices. No `Debug`:
/// the session opens the account, so it must never end up in a log.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// The service's address.
    pub base: String,
    pub session: String,
    pub github_id: u64,
    pub login: String,
}

/// Where the sign-in stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// Asking the server how to sign in, or GitHub for a code.
    Starting,
    /// GitHub's page is open in the browser at `url`; waiting for the browser
    /// to come back.
    Browser {
        url: SharedString,
    },
    /// Waiting for the user to enter `user_code` at `verification_uri`
    /// before `expires_at`.
    Waiting {
        user_code: SharedString,
        verification_uri: SharedString,
        expires_at: Instant,
    },
    /// GitHub said yes; trading its token for a session.
    Finishing,
    /// The code ran out before GitHub heard back, or the browser did not come
    /// back in time. Nothing was signed in. A sign-in in the browser has no
    /// code.
    Expired {
        user_code: Option<SharedString>,
    },
    /// The request was turned down on GitHub.
    Denied {
        user_code: Option<SharedString>,
    },
    /// Asking the server to mail a code to `email`.
    Mailing {
        email: SharedString,
    },
    /// A code went to `email`; waiting for it to be typed.
    CodeSent {
        email: SharedString,
    },
    /// Trading the code typed for a session.
    Checking {
        email: SharedString,
    },
}

impl Phase {
    /// Nothing under way: a sign-in can start.
    pub fn at_rest(&self) -> bool {
        matches!(
            self,
            Phase::Idle | Phase::Expired { .. } | Phase::Denied { .. } | Phase::CodeSent { .. }
        )
    }

    /// The code GitHub gave, while it means something to show.
    pub fn user_code(&self) -> Option<&SharedString> {
        match self {
            Phase::Waiting { user_code, .. } => Some(user_code),
            Phase::Expired { user_code } | Phase::Denied { user_code } => user_code.as_ref(),
            _ => None,
        }
    }
}

/// A GitHub profile picture of someone Teams shows.
enum Picture {
    /// Downloading; the old file shows meanwhile, if any.
    Pending(Option<PathBuf>),
    Ready(PathBuf),
    /// The download failed at this time; asked for again after `PICTURE_RETRY`.
    Failed(Instant),
}

/// How long a failed picture waits before a later request tries it again.
/// Not at once: each failure notifies, and the views ask again on every
/// notification, so going offline would download in a loop.
const PICTURE_RETRY: Duration = Duration::from_secs(5 * 60);

/// Whether a request for a picture in state `p` should download it.
fn wants_download(p: Option<&Picture>, now: Instant) -> bool {
    match p {
        None => true,
        Some(Picture::Failed(at)) => now.duration_since(*at) >= PICTURE_RETRY,
        Some(Picture::Ready(_) | Picture::Pending(_)) => false,
    }
}

/// The account's request for Teams, for an account without it: where it
/// stands, and the call on its way.
#[derive(Clone, Default)]
pub struct TeamsRequest {
    /// Where it stands, once the server answered.
    pub access: Option<cloud::CloudAccess>,
    /// Asking, or reading where it stands after asking.
    pub busy: bool,
    pub error: Option<SharedString>,
}

pub struct Teams {
    base: Result<String, String>,
    session: Option<String>,
    /// Who the session belongs to; `None` until the server answered.
    me: Option<Me>,
    /// The keyring has been read.
    loaded: bool,
    phase: Phase,
    error: Option<SharedString>,
    /// Pictures by lower-case login, kept with the GitHub tab's in
    /// `github/avatars/`.
    pictures: HashMap<String, Picture>,
    pictures_busy: bool,
    _task: Option<Task<()>>,
    /// A `/me` request is on its way, so a second one would only double it.
    asking: bool,
    /// When `/me` was last asked, to ask again once the answer is old.
    asked: Option<Instant>,
    /// Asks `/me` again after it failed for a reason other than a 401, such as
    /// starting offline, so the Teams tab can still show in this run.
    retry: Option<Task<()>>,
    retry_after: Duration,
    request: TeamsRequest,
    _request_task: Option<Task<()>>,
    /// Redraws when a declined account may ask again, so the button comes
    /// back without anything else happening.
    _cooldown: Option<Task<()>>,
    /// Sign-ins finished in this run. A session restored from the keyring at
    /// launch is not one, so the app can tell someone signing in now apart
    /// from a start.
    sign_ins: u64,
}

/// The first wait before asking `/me` again; it doubles up to `LAST_RETRY`.
const FIRST_RETRY: Duration = Duration::from_secs(15);
const LAST_RETRY: Duration = Duration::from_secs(10 * 60);

fn next_retry(after: Duration) -> Duration {
    (after * 2).min(LAST_RETRY)
}

/// A request is on its way, or a retry waits for its turn (`retry` stays set
/// from the first failure until an answer). Asking now as well would send a
/// second request, and a second failure would double the wait again.
fn already_asking(asking: bool, retry: bool) -> bool {
    asking || retry
}

/// How old the server's answer may get before opening Settings asks again.
const STALE: Duration = Duration::from_secs(5 * 60);

fn stale(asked: Option<Instant>, now: Instant) -> bool {
    asked.is_none_or(|at| now.duration_since(at) >= STALE)
}

impl Teams {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let base = api::base_url();
        let this = Self {
            base: base.clone(),
            session: None,
            me: None,
            loaded: false,
            phase: Phase::Idle,
            error: base.err().map(Into::into),
            pictures: HashMap::new(),
            pictures_busy: false,
            _task: None,
            asking: false,
            asked: None,
            retry: None,
            retry_after: FIRST_RETRY,
            request: TeamsRequest::default(),
            _request_task: None,
            _cooldown: None,
            sign_ins: 0,
        };
        // The keyring is read even when the server's address is wrong, so a
        // stored session still shows and Sign out can clear it.
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { load_session() }).await;
            let _ = this.update(cx, |this, cx| {
                // Signed in is known from here on; the server's answer comes later.
                this.loaded = true;
                if this.session.is_none() {
                    this.session = found;
                }
                this.ask_me(cx);
                cx.notify();
            });
        })
        .detach();
        this
    }

    /// The keyring has been read, so "signed out" is an answer, not a guess.
    pub fn ready(&self) -> bool {
        self.loaded
    }

    pub fn signed_in(&self) -> bool {
        self.session.is_some()
    }

    /// How many sign-ins finished in this run; it goes up with each.
    pub fn sign_ins(&self) -> u64 {
        self.sign_ins
    }

    pub fn me(&self) -> Option<&Me> {
        self.me.as_ref()
    }

    /// The server and the session to call it with, once signed in to an
    /// account that has Teams.
    pub fn signed(&self) -> Option<(String, String, Me)> {
        let me = self.me.clone().filter(|m| m.has(api::TEAMS_FLAG))?;
        Some((self.base.clone().ok()?, self.session.clone()?, me))
    }

    /// The signed-in account, once the server has said who it is.
    pub fn account(&self) -> Option<Account> {
        let me = self.me.as_ref()?;
        Some(Account {
            base: self.base.clone().ok()?,
            session: self.session.clone()?,
            github_id: me.github_id,
            login: me.login.clone(),
        })
    }

    /// The service and the session to call it with, as soon as there is a
    /// session, before the server has said who it is.
    pub fn session(&self) -> Option<(String, String)> {
        Some((self.base.clone().ok()?, self.session.clone()?))
    }

    /// The operator's messages to this account not read yet.
    pub fn notices(&self) -> &[cloud::Notice] {
        self.me.as_ref().map_or(&[], |m| m.notices.as_slice())
    }

    /// Marks the operator's message `id` read, here and on the server, so
    /// `/me` stops listing it.
    pub fn read_notice(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(me) = &mut self.me {
            me.notices.retain(|n| n.id != id);
        }
        let Some((base, session)) = self.session() else {
            return;
        };
        if fixture().is_some() {
            return;
        }
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move { cloud::read_notice(&base, &session, &id) })
                .await;
            if read == Err(cloud::Error::SignedOut) {
                let _ = this.update(cx, |this, cx| this.session_ended(cx));
            }
        })
        .detach();
    }

    /// The Teams server's host, as the encryption panel names it.
    pub fn server_host(&self) -> Option<String> {
        let base = self.base.as_ref().ok()?;
        let rest = base.split_once("://").map_or(base.as_str(), |(_, r)| r);
        Some(rest.split('/').next().unwrap_or(rest).to_string())
    }

    /// Every picture on disk, by lower-case login: a copy to draw from.
    pub fn pictures(&self) -> HashMap<String, PathBuf> {
        self.pictures
            .iter()
            .filter_map(|(k, p)| match p {
                Picture::Ready(p) | Picture::Pending(Some(p)) => Some((k.clone(), p.clone())),
                _ => None,
            })
            .collect()
    }

    /// The server ended the session in the middle of Teams' work: forget it,
    /// as a 401 to `/me` would.
    pub fn session_ended(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() {
            self.apply_me(Err(ApiError::Unauthorized), cx);
            cx.notify();
        }
    }

    /// Whether the Teams tab shows: the server set the `teams` flag on this account.
    pub fn enabled(&self) -> bool {
        self.me.as_ref().is_some_and(|m| m.has(api::TEAMS_FLAG))
    }

    /// Whether Linear may start sessions here: the server set the `linear`
    /// flag on this account.
    pub fn linear_enabled(&self) -> bool {
        self.me.as_ref().is_some_and(|m| m.has(api::LINEAR_FLAG))
    }

    /// What the Teams tab can say about this account.
    pub fn access(&self) -> Access {
        access(
            self.signed_in(),
            self.me.as_ref().map(|m| m.has(api::TEAMS_FLAG)),
        )
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /// Asks the server again who is signed in, when it could not say before.
    pub fn refresh_if_unknown(&mut self, cx: &mut Context<Self>) {
        if self.me.is_some() || !self.phase.at_rest() || fixture().is_some() {
            return;
        }
        if already_asking(self.asking, self.retry.is_some()) {
            return;
        }
        self.ask_me(cx);
    }

    /// Asks the server again who is signed in, because something else said
    /// the session ended (the relay turned it down). A 401 forgets it; any
    /// other answer leaves things as they are.
    pub fn recheck(&mut self, cx: &mut Context<Self>) {
        if self.session.is_none() || !self.phase.at_rest() || fixture().is_some() || self.asking {
            return;
        }
        self.ask_me(cx);
    }

    /// Asks the server again once its answer is old, so a flag it turned on
    /// or off since shows without a restart.
    pub fn refresh_if_stale(&mut self, cx: &mut Context<Self>) {
        if self.me.is_none() || !self.phase.at_rest() || fixture().is_some() {
            return;
        }
        if self.asking || !stale(self.asked, Instant::now()) {
            return;
        }
        self.ask_me(cx);
    }

    /// Asks the server who the session belongs to. Does nothing signed out, or
    /// when the server's address is wrong.
    fn ask_me(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Ok(base)) = (self.session.clone(), self.base.clone()) else {
            return;
        };
        self.asking = true;
        self.asked = Some(Instant::now());
        self._task = Some(cx.spawn(async move |this, cx| {
            let me = cx
                .background_spawn(async move {
                    match fixture() {
                        Some(path) => read_fixture(&path),
                        None => api::me(&base, &session),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.asking = false;
                this.apply_me(me, cx);
                cx.notify();
            });
        }));
    }

    fn apply_me(&mut self, me: Result<Me, ApiError>, cx: &mut Context<Self>) {
        match me {
            Ok(me) => {
                let without = !me.has(api::TEAMS_FLAG);
                self.me = Some(me);
                self.error = None;
                self.stop_retrying();
                if without {
                    self.read_request(cx);
                } else {
                    self.forget_request();
                }
            }
            // The server ended the session (it expired, or was signed out
            // elsewhere): forget it here too.
            Err(ApiError::Unauthorized) => {
                self.session = None;
                self.me = None;
                self.forget_request();
                self.error = Some(t!("teams-account-session-ended"));
                self.stop_retrying();
                cx.background_spawn(async move { forget_stored_session() })
                    .detach();
            }
            // Asking again failed: what the server said before still stands.
            Err(_) if self.me.is_some() => {}
            Err(e) => {
                self.error = Some(format!("Teams: {e}").into());
                self.retry_later(cx);
            }
        }
    }

    /// The account's request for Teams, for an account without it.
    pub fn request(&self) -> &TeamsRequest {
        &self.request
    }

    fn forget_request(&mut self) {
        self.request = TeamsRequest::default();
        self._request_task = None;
        self._cooldown = None;
    }

    /// Reads where the account's request stands. The fixture's account never
    /// asked.
    fn read_request(&mut self, cx: &mut Context<Self>) {
        if self.request.busy {
            return;
        }
        self.request_call(false, cx);
    }

    /// Asks the operator to turn Teams on for this account.
    pub fn ask_for_teams(&mut self, cx: &mut Context<Self>) {
        if self.request.busy {
            return;
        }
        self.request.busy = true;
        self.request.error = None;
        cx.notify();
        self.request_call(true, cx);
    }

    /// GET or, with `ask`, POST /teams/access, then shows the answer. A
    /// refused ask (already pending, or a team took the account in since)
    /// reads where it stands instead, so the line is never stale.
    fn request_call(&mut self, ask: bool, cx: &mut Context<Self>) {
        let Some((base, session)) = self.session() else {
            return;
        };
        self._request_task = Some(cx.spawn(async move |this, cx| {
            let answer = cx
                .background_spawn(async move {
                    if fixture().is_some() {
                        return Ok(fixture_request(ask));
                    }
                    let asked = if ask {
                        cloud::ask_teams_access(&base, &session, "")
                    } else {
                        cloud::teams_access(&base, &session)
                    };
                    match asked {
                        Err(cloud::Error::Refused(why)) if ask => {
                            cloud::teams_access(&base, &session)
                                .map_err(|_| cloud::Error::Refused(why))
                        }
                        other => other,
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.request.busy = false;
                match answer {
                    Ok(access) => {
                        let granted = access.status == "granted";
                        this._cooldown = cooldown_ends(&access, cx);
                        this.request.access = Some(access);
                        this.request.error = None;
                        // Granted since: `/me` turns the Team row on.
                        if granted {
                            this.ask_me(cx);
                        }
                    }
                    Err(cloud::Error::SignedOut) => {
                        this.session_ended(cx);
                        return;
                    }
                    // Only an ask the user made says what went wrong.
                    Err(e) if ask => this.request.error = Some(e.to_string().into()),
                    Err(_) => {}
                }
                cx.notify();
            });
        }));
    }

    fn retry_later(&mut self, cx: &mut Context<Self>) {
        let wait = self.retry_after;
        self.retry_after = next_retry(wait);
        self.retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // Not `refresh_if_unknown`: that one waits for this very retry.
            let _ = this.update(cx, |this, cx| this.ask_me(cx));
        }));
    }

    fn stop_retrying(&mut self) {
        self.retry = None;
        self.retry_after = FIRST_RETRY;
    }

    /// Opens GitHub in the browser and waits for it to come back. On a server
    /// or a computer that can't do that, it is [`Teams::sign_in_with_github_code`].
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        self.start_github(GitHubWay::Browser, cx);
    }

    /// Starts GitHub's device flow: shows a code, opens GitHub's page for it,
    /// and waits for the user to approve there. For a browser on another
    /// computer, which can't come back to this one.
    pub fn sign_in_with_github_code(&mut self, cx: &mut Context<Self>) {
        self.start_github(GitHubWay::Code, cx);
    }

    fn start_github(&mut self, way: GitHubWay, cx: &mut Context<Self>) {
        if self.session.is_some() || !self.phase.at_rest() {
            return;
        }
        let base = match &self.base {
            Ok(b) => b.clone(),
            Err(e) => {
                self.error = Some(e.clone().into());
                cx.notify();
                return;
            }
        };
        self.phase = Phase::Starting;
        self.error = None;
        cx.notify();
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = match fixture_sign_in() {
                Some(outcome) => fixture_flow(&this, way, outcome, cx).await,
                None => github_flow(&this, way, base, cx).await,
            };
            let _ = this.update(cx, |this, cx| {
                let code = this.phase.user_code().cloned();
                this.phase = Phase::Idle;
                match result {
                    Ok((signed, saved)) => this.signed_in_as(signed, saved, cx),
                    Err(Ended::Expired) => {
                        this.error = Some(expired().into());
                        this.phase = Phase::Expired { user_code: code };
                    }
                    Err(Ended::Unanswered) => {
                        this.error = Some(unanswered().into());
                        this.phase = Phase::Expired { user_code: None };
                    }
                    Err(Ended::Denied) => {
                        this.error = Some(t!("teams-account-github-denied"));
                        this.phase = Phase::Denied { user_code: code };
                    }
                    Err(Ended::Failed(e)) => this.error = Some(e.into()),
                }
                cx.notify();
            });
        }));
    }

    /// Asks the server to mail a sign-in code to `email`, the first time or
    /// again. The code is then typed in the dialog: [`Teams::sign_in_with_code`].
    pub fn send_email_code(&mut self, email: String, cx: &mut Context<Self>) {
        if self.session.is_some() || !self.phase.at_rest() {
            return;
        }
        let base = match &self.base {
            Ok(b) => b.clone(),
            Err(e) => {
                self.error = Some(e.clone().into());
                cx.notify();
                return;
            }
        };
        let email: SharedString = email.trim().to_string().into();
        // Asking again keeps the code screen if the new mail fails.
        let before = match &self.phase {
            Phase::CodeSent { .. } => self.phase.clone(),
            _ => Phase::Idle,
        };
        self.phase = Phase::Mailing {
            email: email.clone(),
        };
        self.error = None;
        cx.notify();
        let address = email.to_string();
        self._task = Some(cx.spawn(async move |this, cx| {
            let sent = if fixture().is_some() {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                Ok(())
            } else {
                cx.background_spawn(async move { cloud::send_email_code(&base, &address) })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.phase = Phase::CodeSent { email },
                    Err(e) => {
                        this.phase = before;
                        this.error = Some(email_error(&e).into());
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Signs in with the code mailed to the address of [`Phase::CodeSent`].
    /// A wrong code leaves the code screen up, with what the server said.
    pub fn sign_in_with_code(&mut self, code: String, cx: &mut Context<Self>) {
        let Phase::CodeSent { email } = self.phase.clone() else {
            return;
        };
        if self.session.is_some() {
            return;
        }
        let Ok(base) = self.base.clone() else {
            return;
        };
        self.phase = Phase::Checking {
            email: email.clone(),
        };
        self.error = None;
        cx.notify();
        let address = email.to_string();
        self._task = Some(cx.spawn(async move |this, cx| {
            let result: Result<(api::SignedIn, Result<(), String>), String> = match fixture() {
                Some(path) => {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    // In the fixture, 000000 is the wrong code.
                    if code.trim() == "000000" {
                        Err(email_error(&cloud::Error::Refused(
                            // l10n: the fixture stands in for the server's words.
                            "the code is wrong or has run out; ask for a new one".into(),
                        )))
                    } else {
                        read_fixture(&path)
                            .map(|me| {
                                (
                                    api::SignedIn {
                                        session: "fixture-session-0000000000".into(),
                                        me,
                                    },
                                    Ok(()),
                                )
                            })
                            .map_err(|e| e.to_string())
                    }
                }
                None => {
                    cx.background_spawn(async move {
                        let name = hub::device_name();
                        let signed = cloud::sign_in_with_code(&base, &address, &code, &name, "app")
                            .map(api::SignedIn::from)
                            .map_err(|e| email_error(&e))?;
                        let saved = keep_session(&signed);
                        Ok((signed, saved))
                    })
                    .await
                }
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((signed, saved)) => {
                        this.phase = Phase::Idle;
                        this.signed_in_as(signed, saved, cx);
                    }
                    Err(e) => {
                        this.phase = Phase::CodeSent { email };
                        this.error = Some(e.into());
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Takes a session a sign-in got, and says so if the keyring did not keep it.
    fn signed_in_as(
        &mut self,
        signed: api::SignedIn,
        saved: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.session = Some(signed.session.expose().to_string());
        self.sign_ins += 1;
        let without = !signed.me.has(api::TEAMS_FLAG);
        self.me = Some(signed.me);
        // A request made before, from another device say, shows at once.
        self.forget_request();
        if without {
            self.read_request(cx);
        }
        self.asked = Some(Instant::now());
        self.error = saved
            .err()
            .map(|e| t!("teams-account-keyring-failed", error = e));
    }

    /// Stops a sign-in that is waiting on GitHub, or puts away one that
    /// ended without a session.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !can_cancel(&self.phase) {
            return;
        }
        self._task = None;
        self.phase = Phase::Idle;
        cx.notify();
    }

    /// Ends the session on the server and forgets it here, even when the
    /// server can't be reached.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.take() else {
            return;
        };
        self.me = None;
        self.forget_request();
        self.error = None;
        self.phase = Phase::Idle;
        self._task = None;
        self.asking = false;
        self.stop_retrying();
        cx.notify();
        if fixture().is_some() {
            return;
        }
        let base = self.base.clone().ok();
        cx.background_spawn(async move {
            end_session(
                &session,
                base.as_deref(),
                forget_stored_session,
                api::logout,
            );
        })
        .detach();
    }
}

/// A task that redraws when a declined account may ask again, or none when
/// it may ask now or was not declined.
fn cooldown_ends(access: &cloud::CloudAccess, cx: &mut Context<Teams>) -> Option<Task<()>> {
    let wait = cooldown_left(access, crate::model::unix_now())?;
    Some(cx.spawn(async move |this, cx| {
        cx.background_executor().timer(wait).await;
        let _ = this.update(cx, |_, cx| cx.notify());
    }))
}

/// How long until a declined account may ask again.
fn cooldown_left(access: &cloud::CloudAccess, now: u64) -> Option<Duration> {
    let at = access.retry_at.filter(|_| access.status == "declined")?;
    // A second over, so the redraw lands after the time, not on it.
    (at > now).then(|| Duration::from_secs(at - now + 1))
}

/// The fixture's request: none yet, and pending once asked.
fn fixture_request(asked: bool) -> cloud::CloudAccess {
    cloud::CloudAccess {
        status: if asked { "pending" } else { "none" }.into(),
        github: true,
        ..Default::default()
    }
}

/// Whether the account may use Teams. Signed out, not answered yet and turned
/// off are told apart, so a signed-in account is never told to sign in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    SignedOut,
    /// Signed in, but the server has not said who it is.
    Unknown,
    /// Signed in, and the server has not turned Teams on for the account.
    Off,
    On,
}

/// `flag` is the account's `teams` flag, once the server answered.
fn access(signed_in: bool, flag: Option<bool>) -> Access {
    match (signed_in, flag) {
        (false, _) => Access::SignedOut,
        (true, None) => Access::Unknown,
        (true, Some(false)) => Access::Off,
        (true, Some(true)) => Access::On,
    }
}

/// Once GitHub said yes, the last step can't be stopped: dropping its task
/// would not keep it from making the session and storing it, and the UI would
/// say signed out with a session in the keyring. So it runs to its end.
fn can_cancel(phase: &Phase) -> bool {
    !matches!(
        phase,
        Phase::Idle | Phase::Finishing | Phase::Checking { .. }
    )
}

impl Teams {
    /// The GitHub picture of `login` on disk, while there is one. Ask for it
    /// with [`Teams::want_pictures`].
    pub fn picture(&self, login: &str) -> Option<&Path> {
        match self.pictures.get(&login.to_ascii_lowercase())? {
            Picture::Ready(p) | Picture::Pending(Some(p)) => Some(p),
            _ => None,
        }
    }

    /// Downloads the pictures of `logins` not on disk yet or older than a
    /// week, a batch at a time, as the GitHub tab does. What is on disk
    /// shows meanwhile.
    pub fn want_pictures(
        &mut self,
        logins: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        use crate::github::avatars;
        let dir = avatars::dir();
        let mut want: Vec<String> = Vec::new();
        let mut found = false;
        let now = Instant::now();
        for login in logins {
            let key = login.to_ascii_lowercase();
            // An account made by email has its address for a login, and no
            // GitHub picture to fetch.
            if key.is_empty()
                || key.contains('@')
                || !wants_download(self.pictures.get(&key), now)
                || want.contains(&key)
            {
                continue;
            }
            match avatars::cached(&dir, &key) {
                Some((path, false)) => {
                    self.pictures.insert(key, Picture::Ready(path));
                    found = true;
                }
                Some((path, true)) => {
                    self.pictures
                        .insert(key.clone(), Picture::Pending(Some(path)));
                    want.push(key);
                    found = true;
                }
                None => {
                    self.pictures.insert(key.clone(), Picture::Pending(None));
                    want.push(key);
                }
            }
        }
        if found {
            cx.notify();
        }
        if want.is_empty() || self.pictures_busy {
            return;
        }
        self.pictures_busy = true;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(async move {
                    want.iter()
                        .map(|l| (l.clone(), avatars::download(&dir, l).ok()))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pictures_busy = false;
                for (login, path) in got {
                    let state = match (path, this.pictures.remove(&login)) {
                        (Some(p), _) => Picture::Ready(p),
                        // A failed refresh keeps the old picture.
                        (None, Some(Picture::Pending(Some(old)))) => Picture::Ready(old),
                        (None, _) => Picture::Failed(Instant::now()),
                    };
                    this.pictures.insert(login, state);
                }
                // People asked for while this batch ran.
                let waiting: Vec<String> = this
                    .pictures
                    .iter()
                    .filter(|(_, p)| matches!(p, Picture::Pending(_)))
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in &waiting {
                    this.pictures.remove(k);
                }
                cx.notify();
                if !waiting.is_empty() {
                    this.want_pictures(waiting, cx);
                }
            });
        })
        .detach();
    }
}

/// Forgets the session here before asking the server to end it. The server
/// call can take up to 20 s: quitting during it must not leave the session
/// stored, and a sign-in right after must not be cleared by it.
fn end_session(
    session: &str,
    base: Option<&str>,
    clear: impl FnOnce(),
    logout: impl FnOnce(&str, &str) -> Result<(), ApiError>,
) {
    clear();
    if let Some(base) = base
        && let Err(e) = logout(base, session)
        && e != ApiError::Unauthorized
    {
        eprintln!("arakun: Teams sign-out: {e}");
    }
}

/// How to sign in with GitHub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitHubWay {
    Browser,
    Code,
}

/// A GitHub sign-in from the first request to a saved session. What GitHub
/// gave lives only inside it, and is dropped once the server has it.
async fn github_flow(
    this: &WeakEntity<Teams>,
    way: GitHubWay,
    base: String,
    cx: &mut AsyncApp,
) -> Result<(api::SignedIn, Result<(), String>), Ended> {
    let in_browser = match way {
        GitHubWay::Browser => browser_flow(this, &base, cx).await?,
        GitHubWay::Code => None,
    };
    let proof = match in_browser {
        Some(proof) => proof,
        None => device_flow(this, &base, cx).await?,
    };
    this.update(cx, |this, cx| {
        this.phase = Phase::Finishing;
        cx.notify();
    })
    .map_err(|e| Ended::Failed(e.to_string()))?;
    cx.background_spawn(async move {
        let signed =
            api::sign_in(&base, &proof).map_err(|e| Ended::Failed(format!("Teams: {e}")))?;
        let saved = keep_session(&signed);
        Ok((signed, saved))
    })
    .await
}

/// The sign-in in the browser, up to what it came back with. `None` when it
/// can't be done here.
async fn browser_flow(
    this: &WeakEntity<Teams>,
    base: &str,
    cx: &mut AsyncApp,
) -> Result<Option<GitHubProof>, Ended> {
    let asked = base.to_string();
    let attempt = cx
        .background_spawn(async move { browser::Attempt::new(&asked) })
        .await
        .map_err(|e| Ended::Failed(format!("Sign-in: {e}")))?;
    let Some(attempt) = attempt else {
        return Ok(None);
    };
    this.update(cx, |this, cx| {
        this.phase = Phase::Browser {
            url: attempt.url.clone().into(),
        };
        cx.open_url(&attempt.url);
        cx.notify();
    })
    .map_err(|e| Ended::Failed(e.to_string()))?;
    let back = attempt.wait(cx).await;
    // The browser is in front: whatever it came back with is shown here.
    cx.update(|cx| cx.activate(true));
    back.map(Some)
}

/// The device flow, up to GitHub's token.
async fn device_flow(
    this: &WeakEntity<Teams>,
    base: &str,
    cx: &mut AsyncApp,
) -> Result<GitHubProof, Ended> {
    // A server of one's own checks tokens against an OAuth App of its own.
    // Arakun's own for the default server, which is not asked.
    let asked = base.to_string();
    let client_id: String = cx
        .background_spawn(async move { cloud::github_client_id(&asked) })
        .await
        .map_err(|e| Ended::Failed(format!("Sign-in: {e}")))?;
    let id = client_id.clone();
    let code = cx
        .background_spawn(async move { cloud::start_device_flow(&id) })
        .await
        .map_err(|e| Ended::Failed(format!("GitHub: {e}")))?;
    let deadline = Instant::now() + code.expires_in;
    let uri = code.verification_uri.clone();
    this.update(cx, |this, cx| {
        this.phase = Phase::Waiting {
            user_code: code.user_code.clone().into(),
            verification_uri: uri.clone().into(),
            expires_at: deadline,
        };
        cx.open_url(&uri);
        cx.notify();
    })
    .map_err(|e| Ended::Failed(e.to_string()))?;

    let mut interval = code.interval;
    let mut dropped = 0;
    loop {
        cx.background_executor().timer(interval).await;
        if Instant::now() >= deadline {
            return Err(Ended::Expired);
        }
        let device = code.device_code.clone();
        let id = client_id.clone();
        let answer = match cx
            .background_spawn(async move { cloud::poll_once(&id, device.expose(), interval) })
            .await
        {
            Ok(answer) => {
                dropped = 0;
                answer
            }
            Err(e) if poll_again(&e, dropped) => {
                dropped += 1;
                continue;
            }
            Err(e) => return Err(Ended::Failed(format!("GitHub: {e}"))),
        };
        match answer {
            Poll::Wait(pace) => interval = pace,
            Poll::Token(token) => return Ok(GitHubProof::Token(token)),
            Poll::Expired => return Err(Ended::Expired),
            Poll::Denied => return Err(Ended::Denied),
            Poll::Failed(e) => return Err(Ended::Failed(format!("GitHub: {e}"))),
        }
    }
}

/// Stores a new session in the keyring, for the next start.
fn keep_session(signed: &api::SignedIn) -> Result<(), String> {
    keyring::store(
        &session_account(),
        // l10n: the keyring entry's name, the same in every language.
        "arakun: Teams session",
        signed.session.expose(),
    )
    .map_err(String::from)?;
    forget_canvas_copy();
    Ok(())
}

/// Forgets the stored session, and the copy `arakun canvas` keeps of it.
fn forget_stored_session() {
    keyring::clear(&session_account());
    forget_canvas_copy();
}

/// `arakun canvas` keeps the session for ten minutes in a private file so its runs need
/// not each open the keyring. Without this, a run would still act with a session the app
/// signed out of, or replaced, until that copy expired.
fn forget_canvas_copy() {
    #[cfg(feature = "canvas")]
    arakun_canvas::session::Store::user().forget();
}

/// What went wrong with an email sign-in, as a sentence: the server's own
/// words when it gave some, such as a wrong code or a throwaway address.
fn email_error(e: &cloud::Error) -> String {
    match e {
        cloud::Error::Refused(said) if !said.is_empty() && !said.starts_with("HTTP ") => {
            let mut chars = said.trim_end_matches('.').chars();
            match chars.next() {
                Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
                None => e.to_string(),
            }
        }
        _ => e.to_string(),
    }
}

/// How a GitHub sign-in ended without a session.
#[derive(Debug)]
enum Ended {
    /// The device flow's code ran out.
    Expired,
    /// The browser did not come back.
    Unanswered,
    Denied,
    Failed(String),
}

/// The code GitHub gave ran out before it was entered.
fn expired() -> String {
    t!("teams-account-github-expired").to_string()
}

/// Nobody approved in the browser.
fn unanswered() -> String {
    t!("teams-account-github-unanswered").to_string()
}

/// Polls in a row that may get no answer before the sign-in gives up.
const POLL_DROPS: u32 = 3;

/// The user may be halfway through approving on GitHub, so a poll that got no
/// answer is tried again at the next interval, a few times in a row at most.
/// A 5xx from GitHub is not an error here: `cloud::poll_once` waits through it
/// until the code expires.
fn poll_again(e: &cloud::Error, dropped: u32) -> bool {
    matches!(e, cloud::Error::Unreachable(_)) && dropped < POLL_DROPS
}

/// The server's sessions are 32 random bytes in base64url.
fn session_ok(s: &str) -> bool {
    (16..=256).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The server and the session the app signed in with, for commands that run
/// without the window, such as `arakun artifact share`.
pub fn stored_session() -> Result<(String, String), String> {
    if fixture().is_some() {
        // l10n: for `arakun artifact share` in a dev build, printed in the terminal.
        return Err("the Teams fixture has no real session".into());
    }
    let base = api::base_url()?;
    // Read, not looked up: a locked or missing keyring is not "signed out",
    // and signing in again would not help.
    let stored = keyring::read(&session_account())
        // l10n: for commands without the window, printed in the terminal.
        .map_err(|e| format!("the keyring that keeps the sign-in could not be read: {e}"))?;
    let session = stored.filter(|s| session_ok(s)).ok_or(
        // l10n: for commands without the window, printed in the terminal.
        "not signed in; sign in to your Arakun account in Settings › Account. \
         Without a keyring, Arakun keeps the sign-in only while it runs",
    )?;
    Ok((base, session))
}

/// The stored session, for commands that run without the window (`arakun canvas`).
/// Err when the keyring could not say, so a locked keyring is not "signed out".
#[cfg(feature = "canvas")]
pub fn canvas_session() -> Result<Option<String>, String> {
    let found = keyring::read(&session_account()).map_err(String::from)?;
    Ok(found
        .map(|s| s.trim().to_string())
        .filter(|s| session_ok(s)))
}

fn load_session() -> Option<String> {
    if fixture().is_some() {
        // A sign-in to play starts signed out.
        return fixture_sign_in()
            .is_none()
            .then(|| "fixture-session-0000000000".into());
    }
    keyring::lookup(&session_account()).filter(|s| session_ok(s))
}

/// With the fixture, `ARAKUN_TEAMS_FIXTURE_SIGN_IN` starts signed out and
/// plays the sign-in dialog without GitHub: a wait for the browser, or a
/// made-up code, that opens nothing, then after a few seconds `ok` (signed in as
/// the fixture), `expired` or `denied`; anything else keeps waiting.
fn fixture_sign_in() -> Option<String> {
    fixture()?;
    std::env::var("ARAKUN_TEAMS_FIXTURE_SIGN_IN").ok()
}

/// The fixture's sign-in, as `github_flow` would run it.
async fn fixture_flow(
    this: &WeakEntity<Teams>,
    way: GitHubWay,
    outcome: String,
    cx: &mut AsyncApp,
) -> Result<(api::SignedIn, Result<(), String>), Ended> {
    const CODE_LIFE: Duration = Duration::from_secs(15 * 60);
    this.update(cx, |this, cx| {
        this.phase = match way {
            GitHubWay::Browser => Phase::Browser {
                url: "https://github.com/login/oauth/authorize".into(),
            },
            GitHubWay::Code => Phase::Waiting {
                user_code: "WDJB-MJHT".into(),
                verification_uri: "https://github.com/login/device".into(),
                expires_at: Instant::now() + CODE_LIFE - Duration::from_secs(28),
            },
        };
        cx.notify();
    })
    .map_err(|e| Ended::Failed(e.to_string()))?;
    let wait = if matches!(outcome.as_str(), "ok" | "expired" | "denied") {
        Duration::from_secs(4)
    } else {
        CODE_LIFE
    };
    cx.background_executor().timer(wait).await;
    match outcome.as_str() {
        "expired" if way == GitHubWay::Browser => Err(Ended::Unanswered),
        "expired" => Err(Ended::Expired),
        "denied" => Err(Ended::Denied),
        _ => {
            // l10n: the dev fixture only.
            let path = fixture().ok_or_else(|| Ended::Failed("no fixture".into()))?;
            let me = read_fixture(&path).map_err(|e| Ended::Failed(e.to_string()))?;
            Ok((
                api::SignedIn {
                    session: "fixture-session-0000000000".into(),
                    me,
                },
                Ok(()),
            ))
        }
    }
}

/// `ARAKUN_TEAMS_FIXTURE=<me.json>` stands in for the session and `GET /me`,
/// to look at the UI offline (in `arakun dev`, say). The file holds what
/// `/me` would answer.
pub(crate) fn fixture() -> Option<std::path::PathBuf> {
    std::env::var_os("ARAKUN_TEAMS_FIXTURE").map(Into::into)
}

fn read_fixture(path: &std::path::Path) -> Result<Me, ApiError> {
    let text = std::fs::read_to_string(path).map_err(|e| ApiError::Network(e.to_string()))?;
    serde_json::from_str(&text).map_err(|_| ApiError::Unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decline_redraws_once_its_wait_is_over() {
        let access = |status: &str, retry_at| cloud::CloudAccess {
            status: status.into(),
            retry_at,
            github: true,
            ..Default::default()
        };
        assert_eq!(
            cooldown_left(&access("declined", Some(160)), 100),
            Some(Duration::from_secs(61))
        );
        assert_eq!(cooldown_left(&access("declined", Some(100)), 100), None);
        assert_eq!(cooldown_left(&access("declined", None), 100), None);
        assert_eq!(cooldown_left(&access("pending", Some(160)), 100), None);
    }

    #[test]
    fn email_errors_are_the_servers_words_as_a_sentence() {
        assert_eq!(
            email_error(&cloud::Error::Refused(
                "the code is wrong or has run out; ask for a new one".into()
            )),
            "The code is wrong or has run out; ask for a new one."
        );
        assert_eq!(
            email_error(&cloud::Error::Refused("HTTP 500".into())),
            "The server answered: HTTP 500."
        );
        assert_eq!(
            email_error(&cloud::Error::Unreachable("timed out".into())),
            "Could not reach the server (timed out)."
        );
    }

    #[test]
    fn sessions_look_like_the_servers() {
        assert!(session_ok("Qm9vbXNoYWthbGFrYS1ib29tc2hha2FsYWthLWJvb20"));
        assert!(!session_ok(""));
        assert!(!session_ok("short"));
        assert!(!session_ok("has spaces in it, which no session has"));
        assert!(!session_ok("Qm9vbXNoYWthbGFrYS1ib29tc2hha2FsYWthLWJvb20\n"));
    }

    #[test]
    fn a_poll_without_an_answer_is_tried_again_a_few_times() {
        let offline = cloud::Error::Unreachable("timed out".into());
        assert!(poll_again(&offline, 0));
        assert!(poll_again(&offline, POLL_DROPS - 1));
        assert!(!poll_again(&offline, POLL_DROPS));
        assert!(!poll_again(&cloud::Error::Refused("bad".into()), 0));
        assert!(!poll_again(&cloud::Error::SignedOut, 0));
    }

    #[test]
    fn another_server_keeps_its_own_session() {
        assert_eq!(keyring_account_for(None), "teams-session");
        assert_eq!(keyring_account_for(Some(" ")), "teams-session");
        assert_eq!(
            keyring_account_for(Some("https://app.arakun.dev/")),
            "teams-session"
        );
        assert_eq!(
            keyring_account_for(Some("https://app.arakun.ai")),
            "teams-session"
        );
        assert_eq!(
            keyring_account_for(Some("https://app.arakun.dev.evil.com")),
            "teams-session@https://app.arakun.dev.evil.com"
        );
        assert_eq!(
            keyring_account_for(Some("http://localhost:8787/")),
            "teams-session@http://localhost:8787"
        );
    }

    #[test]
    fn me_is_asked_again_less_and_less_often() {
        let mut after = FIRST_RETRY;
        let mut waits = Vec::new();
        for _ in 0..8 {
            waits.push(after.as_secs());
            after = next_retry(after);
        }
        assert_eq!(waits, [15, 30, 60, 120, 240, 480, 600, 600]);
    }

    #[test]
    fn me_is_not_asked_twice_at_once() {
        assert!(!already_asking(false, false));
        // The first request after start, with Settings opening during it.
        assert!(already_asking(true, false));
        // A retry waits, or its request is on its way.
        assert!(already_asking(false, true));
    }

    #[test]
    fn a_failed_picture_is_tried_again_after_a_wait() {
        let now = Instant::now();
        assert!(wants_download(None, now));
        assert!(!wants_download(Some(&Picture::Pending(None)), now));
        assert!(!wants_download(Some(&Picture::Ready(PathBuf::new())), now));
        let failed = Picture::Failed(now);
        assert!(!wants_download(Some(&failed), now));
        assert!(!wants_download(
            Some(&failed),
            now + PICTURE_RETRY - Duration::from_secs(1)
        ));
        assert!(wants_download(Some(&failed), now + PICTURE_RETRY));
    }

    #[test]
    fn me_is_asked_again_once_the_answer_is_old() {
        let now = Instant::now();
        assert!(stale(None, now));
        assert!(!stale(Some(now), now));
        assert!(!stale(Some(now), now + STALE - Duration::from_secs(1)));
        assert!(stale(Some(now), now + STALE));
    }

    #[test]
    fn a_signed_in_account_is_not_taken_for_signed_out() {
        assert_eq!(access(false, None), Access::SignedOut);
        // Offline at start, or `/me` still on its way.
        assert_eq!(access(true, None), Access::Unknown);
        assert_eq!(access(true, Some(false)), Access::Off);
        assert_eq!(access(true, Some(true)), Access::On);
    }

    #[test]
    fn a_sign_in_that_github_approved_is_not_cancelled() {
        assert!(can_cancel(&Phase::Starting));
        assert!(can_cancel(&Phase::Waiting {
            user_code: "ABCD-1234".into(),
            verification_uri: "https://github.com/login/device".into(),
            expires_at: Instant::now(),
        }));
        assert!(can_cancel(&Phase::Browser {
            url: "https://github.com/login/oauth/authorize".into(),
        }));
        // A sign-in that ended without a session is put away the same way.
        assert!(can_cancel(&Phase::Expired {
            user_code: Some("ABCD-1234".into()),
        }));
        assert!(can_cancel(&Phase::Denied { user_code: None }));
        assert!(!can_cancel(&Phase::Finishing));
        assert!(can_cancel(&Phase::Mailing {
            email: "a@b.c".into()
        }));
        assert!(can_cancel(&Phase::CodeSent {
            email: "a@b.c".into()
        }));
        // Like Finishing: the session may be made whatever happens here.
        assert!(!can_cancel(&Phase::Checking {
            email: "a@b.c".into()
        }));
        assert!(!can_cancel(&Phase::Idle));
    }

    #[test]
    fn sign_out_forgets_the_session_before_asking_the_server() {
        let steps = std::cell::RefCell::new(Vec::new());
        end_session(
            "the-session",
            Some("https://teams.example"),
            || steps.borrow_mut().push("clear".to_string()),
            |base, session| {
                steps.borrow_mut().push(format!("logout {base} {session}"));
                Err(ApiError::Network("offline".into()))
            },
        );
        assert_eq!(
            steps.into_inner(),
            ["clear", "logout https://teams.example the-session"]
        );
    }

    #[test]
    fn sign_out_without_a_server_still_forgets_the_session() {
        let mut cleared = false;
        end_session(
            "the-session",
            None,
            || cleared = true,
            |_, _| panic!("no server to ask"),
        );
        assert!(cleared);
    }
}
