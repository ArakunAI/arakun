//! The account's keychain as the app knows it: what this computer can open of
//! it now, and the one way to change it. `core/src/keychain` does the work.
//! Settings › Keychain and the cloud environments' pages draw from here.

mod fixture;

use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, SharedString, Subscription, Task};

use crate::arakun_teams::Teams;
use crate::cloud;
use crate::keychain::{self as core, Contents, Open, Problem, State};

/// Over the real server and keyring, or the fixture's.
pub use crate::keychain::AnyKeychain as Handle;

pub use fixture::environment as pretend_environment;

/// A cloud environment, for [`core::act`] to give secrets.
pub type There = Box<dyn core::Environment + Send>;

/// Who is signed in, and so whose keychain it is.
#[derive(Clone, PartialEq, Eq)]
struct Who {
    base: String,
    session: String,
    account: u64,
}

/// Agents reach it the same way, off the UI thread.
impl core::agents::Reach for Who {
    fn keychain(&self) -> Handle {
        self.handle()
    }
    fn environment(&self, label: &str) -> There {
        Who::environment(self, label)
    }
}

impl Who {
    fn handle(&self) -> Handle {
        if crate::arakun_teams::fixture().is_some() {
            return fixture::handle();
        }
        core::Computer::keychain(&self.base, &self.session.as_str().into(), self.account).boxed()
    }

    fn environment(&self, label: &str) -> There {
        if crate::arakun_teams::fixture().is_some() {
            return Box::new(fixture::There(label.to_string()));
        }
        Box::new(core::Online {
            base: self.base.clone(),
            session: self.session.as_str().into(),
            label: label.to_string(),
        })
    }
}

/// A cloud environment a secret can be for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Environment {
    pub label: String,
    pub name: SharedString,
}

pub struct KeychainStore {
    teams: Entity<Teams>,
    who: Option<Who>,
    state: Option<State>,
    /// Why the last read failed. The state before it stays.
    error: Option<SharedString>,
    reading: bool,
    /// Counts the calls that change it, so a slower read before one is dropped.
    turn: u64,
    environments: Vec<Environment>,
    _teams: Subscription,
}

impl KeychainStore {
    pub fn new(teams: Entity<Teams>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(&teams, |this, _, cx| this.follow_account(cx));
        let mut this = Self {
            teams,
            who: None,
            state: None,
            error: None,
            reading: false,
            turn: 0,
            environments: Vec::new(),
            _teams: watch,
        };
        this.follow_account(cx);
        this
    }

    fn follow_account(&mut self, cx: &mut Context<Self>) {
        let who = self.teams.read(cx).account().map(|a| Who {
            base: a.base,
            session: a.session,
            account: a.github_id,
        });
        if who == self.who {
            return;
        }
        core::agents::set_reach(who.clone().map(|w| Arc::new(w) as _));
        self.who = who;
        self.state = None;
        self.error = None;
        self.reading = false;
        self.turn += 1;
        cx.notify();
    }

    /// Signed in, and the server has said to which account.
    pub fn signed_in(&self) -> bool {
        self.who.is_some()
    }

    pub fn state(&self) -> Option<&State> {
        self.state.as_ref()
    }

    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    pub fn open(&self) -> Option<&Open> {
        match &self.state {
            Some(State::Open(open)) => Some(open),
            _ => None,
        }
    }

    /// What it holds, when this computer can also change it now.
    pub fn editable(&self) -> Option<&Contents> {
        self.open().filter(|o| !o.offline).map(|o| &o.contents)
    }

    pub fn environments(&self) -> &[Environment] {
        &self.environments
    }

    pub fn set_environments(&mut self, list: Vec<Environment>, cx: &mut Context<Self>) {
        if self.environments != list {
            self.environments = list;
            cx.notify();
        }
    }

    pub fn environment(&self, label: &str) -> Option<There> {
        self.who.as_ref().map(|who| who.environment(label))
    }

    /// Takes the secrets back from every cloud environment of the account,
    /// for when the keychain goes. The list is asked for first: one that was
    /// left out would keep its secrets.
    pub fn lock_every_environment(&self) -> impl FnOnce() -> Result<(), Problem> + Send + 'static {
        let who = self.who.clone();
        move || {
            let Some(who) = who else {
                return Ok(());
            };
            let labels: Vec<String> = if crate::arakun_teams::fixture().is_some() {
                fixture::unlocked()
            } else {
                cloud::cloud_machines(&who.base, &who.session)?
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|m| m.keychain == Some(cloud::Lock::Unlocked))
                    .map(|m| m.label)
                    .collect()
            };
            for label in labels {
                core::Environment::lock(&*who.environment(&label))?;
            }
            Ok(())
        }
    }

    /// Reads it again. Does nothing while a read is under way.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(who) = self.who.clone().filter(|_| !self.reading) else {
            return;
        };
        self.reading = true;
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(async move { who.handle().state() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.turn == turn {
                    this.reading = false;
                    this.settle(got, cx);
                }
            });
        })
        .detach();
    }

    /// Runs `act` off the UI thread, then takes in how the keychain is after
    /// it, also when it failed: another device may be why.
    pub fn run<T: Send + 'static>(
        &mut self,
        act: impl FnOnce(&Handle) -> Result<T, Problem> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, Problem>> {
        let Some(who) = self.who.clone() else {
            return Task::ready(Err(Problem::Cloud(cloud::Error::SignedOut)));
        };
        self.turn += 1;
        self.reading = true;
        let turn = self.turn;
        cx.spawn(async move |this, cx| {
            let (done, state) = cx
                .background_spawn(async move {
                    let handle = who.handle();
                    (act(&handle), handle.state())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.turn == turn {
                    this.reading = false;
                    this.settle(state, cx);
                }
            });
            done
        })
    }

    fn settle(&mut self, got: Result<State, Problem>, cx: &mut Context<Self>) {
        match got {
            Ok(state) => {
                self.state = Some(state);
                self.error = None;
            }
            Err(Problem::Cloud(cloud::Error::SignedOut)) => {
                self.teams.update(cx, |t, cx| t.session_ended(cx));
            }
            Err(e) => self.error = Some(e.to_string().into()),
        }
        cx.notify();
    }
}
