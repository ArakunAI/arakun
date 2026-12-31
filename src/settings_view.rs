//! The Settings dialog: the search and the sections on the left, grouped as
//! Arakun's own and the agents', and the chosen section on the right as
//! captioned cards of rows.

mod keychain;

use crate::ui::Type;
use crate::ui::Typography as _;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::agent::AgentKind;
use crate::agent::claude_auth;
use crate::agent::plan::{self, PlanUsage};
use crate::agent::saved_secret::Saved;
use crate::cleanup::build_output;
use crate::env_name;
use crate::input::{InputEvent, TextInput};
use crate::settings_registry::{self as reg, Group, Id, Section};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, icon};
#[cfg(feature = "voice")]
use crate::voice::{self, Tone};

pub use keychain::KeyProject;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountAction {
    SignIn,
    SignOut,
    /// Runs the connection's install command.
    Install,
}

pub enum SettingsEvent {
    Dismissed,
    /// Sign the connection with this id in or out.
    Account(String, AccountAction),
    OpenCodeGoSignIn,
    OpenUsage,
    /// Close Settings and open the Customize panel.
    OpenCustomize,
    /// A switch of the registry changed; the shell does what follows from it.
    Switched(Id),
    /// The whole UI's zoom, in percent.
    Zoom(u32),
    /// How sessions and tabs show, and the preset it came from, if any.
    TabLayout(
        crate::tab_layout::TabLayout,
        Option<crate::tab_layout::Preset>,
    ),
    /// The sidebar's width, in points.
    SidebarWidth(f32),
    ReduceMotion(crate::ui::motion::Reduce),
    /// An extension view turned on or off in the sidebar.
    SidebarView(crate::sidebar::View, bool),
    /// A project's setup script (`check` false) or check command; `None` clears it.
    ProjectCommand {
        project: std::path::PathBuf,
        check: bool,
        command: Option<String>,
    },
    /// A project's agents run sandboxed, or not.
    ProjectSandbox {
        project: std::path::PathBuf,
        on: bool,
    },
    /// A project's agents may use the keychain, or ask first.
    ProjectKeychain {
        project: std::path::PathBuf,
        on: bool,
    },
    /// A project's agents on `server`, in its folders `places`, run sandboxed or not.
    ServerSandbox {
        server: String,
        places: Vec<String>,
        on: bool,
    },
    /// The variables a project's agents get even though they look like secrets.
    ProjectPassEnv {
        project: std::path::PathBuf,
        names: Vec<String>,
    },
    /// A project's saved secret `id` has a new name.
    ProjectSecretRename {
        project: std::path::PathBuf,
        id: String,
        name: String,
    },
    /// A project's agents start with saved secret `id` in variable `env`, or
    /// without it for `None`.
    ProjectSecretEnv {
        project: std::path::PathBuf,
        id: String,
        env: Option<String>,
    },
    /// A project's saved secret `id` is read from a password manager at
    /// `reference`, or from the keyring for `None`.
    ProjectSecretReference {
        project: std::path::PathBuf,
        id: String,
        reference: Option<String>,
    },
    /// A project's saved secret `id` is removed; its value is gone already.
    ProjectSecretRemove {
        project: std::path::PathBuf,
        id: String,
    },
    /// The branch a project's new environments start from; `None` for origin's default.
    ProjectBase {
        project: std::path::PathBuf,
        base: Option<String>,
    },
    /// Quit and start again, which installs the downloaded update.
    RestartToUpdate,
    /// Close Settings and open the feedback form.
    SendFeedback,
    /// Open the Clean up dialog over Settings.
    CleanUp,
    /// Close Settings and open the Profile dialog, which has the GitHub sign-in.
    OpenProfile,
    /// Close Settings and open the form that connects arakun-pilot.
    OpenPilot,
    #[cfg(feature = "coderlabs")]
    OpenTasks,
    #[cfg(feature = "coderlabs")]
    DisconnectCoderSpace,
}

impl SettingsEvent {
    /// [`SettingsEvent::Account`] for an agent's connection.
    fn account(kind: AgentKind, action: AccountAction) -> Self {
        SettingsEvent::Account(crate::connection::agents::id(kind), action)
    }
}

/// The project open when the dialog opened, for its Project section.
pub struct ProjectSettings {
    pub path: std::path::PathBuf,
    pub name: SharedString,
    pub setup: Option<String>,
    pub check: Option<String>,
    pub base: Option<String>,
    pub sandbox: bool,
    /// Authorship notes go with the repository's pushes and fetches
    /// (`vcs::share`).
    pub share_authorship: bool,
    /// The names in Pass to agents, separated by spaces.
    pub pass_env: String,
    /// The secrets saved for its agents: names only, never a value.
    pub secrets: Vec<crate::agent::saved_secret::Saved>,
    /// Its agents may use the secrets of the person's keychain.
    pub keychain: bool,
    /// The project lives on a server: its commands are not saved here.
    pub remote: bool,
    /// A space: no git, so no setup script, check or base branch.
    pub space: bool,
    /// The servers it has folders on whose sandbox a device may change.
    pub servers: Vec<ServerSandbox>,
}

/// Whether a project's agents on one server run sandboxed.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerSandbox {
    pub server: String,
    /// What the server calls itself.
    pub machine: SharedString,
    /// The project's folders there; the switch sets them all.
    pub places: Vec<String>,
    /// On only when it is on for all of them.
    pub on: bool,
    /// Only a connected server can be told.
    pub connected: bool,
}

/// What a row of Saved secrets is being changed to, by the saved secret's id.
#[derive(Clone, PartialEq, Eq)]
enum SecretEdit {
    Rename(String),
    Replace(String),
    Env(String),
    /// Read from a password manager, at the reference typed.
    Reference(String),
}

impl SecretEdit {
    fn id(&self) -> &str {
        match self {
            SecretEdit::Rename(id)
            | SecretEdit::Replace(id)
            | SecretEdit::Env(id)
            | SecretEdit::Reference(id) => id,
        }
    }
}

/// A text field of the Project section.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectField {
    Setup,
    Check,
    Base,
}

/// How a saved secret's value shows: never at all.
const MASKED: &str = "••••••••";

/// The variable names typed in Pass to agents: separated by spaces or commas,
/// each once.
fn pass_env_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in text.split(|c: char| c.is_whitespace() || c == ',') {
        if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Whether the search `query` leaves `s` in the list: a row of it, the
/// section itself, or for Shortcuts a shortcut.
fn listed(s: Section, query: &str) -> bool {
    s.matches(query)
        || (s == Section::Shortcuts
            && crate::keymap::sheet()
                .iter()
                .any(|line| SettingsDialog::shortcut_matches(query, line)))
}

/// The section the last dialog was left on.
static LAST_SECTION: AtomicU8 = AtomicU8::new(0);

/// Makes the next dialog open on General, where the link setting is.
pub fn start_on_general() {
    start_on(Section::General);
}

/// Makes the next dialog open on Branches, where the environment cleanup is.
pub fn start_on_branches() {
    start_on(Section::Branches);
}

/// Makes the next dialog open on Tabs, where the optional tabs are turned on.
pub fn start_on_tabs() {
    start_on(Section::Tabs);
}

/// Makes the next dialog open on Account, where GitHub is linked.
pub fn start_on_account() {
    start_on(Section::Account);
}

/// Makes the next dialog open on Linear, where the sign-ins are.
pub fn start_on_linear() {
    start_on(Section::Linear);
}

fn start_on(section: Section) {
    let ix = Section::ALL.iter().position(|s| *s == section).unwrap_or(0);
    LAST_SECTION.store(ix as u8, Ordering::Relaxed);
}

/// The row the next dialog opens on, searched for so it stands alone.
static START_ROW: std::sync::Mutex<Option<Id>> = std::sync::Mutex::new(None);

/// Makes the next dialog open on the row of `id`, as the palette does for
/// a setting it can't change in place.
pub fn start_on_setting(id: Id) {
    start_on(reg::entry(id).section);
    *START_ROW.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
}

/// The queue key of the "Test voice" sample.
#[cfg(feature = "voice")]
const TEST_KEY: &str = "settings-test";
const DIALOG_W: f32 = 880.;
/// The section list's column, search included.
const LIST_W: f32 = 248.;
/// The list and the pane under the header. A short window shrinks it.
const BODY_H: f32 = 560.;
/// A row of the section list, as tall as one of the rail's.
const NAV_ROW_H: f32 = 32.;

pub struct SettingsDialog {
    /// Whether a Factory API key is connected, for Droid's dot in the list.
    droid: bool,
    /// The Teams sign-in, for the Account section.
    teams: Entity<crate::arakun_teams::Teams>,
    /// The account's sign-in methods, for the Account section.
    methods: Entity<crate::arakun_teams::methods::MethodsView>,
    /// Who is signed in to CoderSpace, if anyone.
    #[cfg(feature = "coderlabs")]
    coderspace: Option<String>,
    /// The claude.ai plan usage, when Claude Code is signed in.
    claude: Option<PlanUsage>,
    /// The API key or endpoint Claude Code runs on instead of a plan, if any.
    claude_access: Option<claude_auth::Access>,
    /// The providers OpenCode has credentials for.
    opencode: Vec<String>,
    /// How Codex is signed in, if it is.
    codex: Option<&'static str>,
    /// The variable with Codex's API key, when the environment has one.
    codex_env: Option<&'static str>,
    /// Whether `devin auth login` has signed in.
    devin: bool,
    /// The variable with Devin's API key, when the environment has one.
    devin_env: Option<&'static str>,
    /// Whether `grok login` (or the old `cursor-agent login`) has signed in.
    grok: bool,
    /// The variable with Grok Build's API key, when the environment has one.
    grok_env: Option<&'static str>,
    /// Whether agy keeps its sign-in in a file; a keyring sign-in reads as `false`.
    antigravity: bool,
    /// `GEMINI_API_KEY`, when the environment has it.
    antigravity_env: Option<&'static str>,
    input: Entity<TextInput>,
    section: Section,
    #[cfg(feature = "voice")]
    voice: voice::Settings,
    /// Whether the keyring holds an ElevenLabs key; `None` while it is being read.
    #[cfg(feature = "voice")]
    voice_key: Option<bool>,
    #[cfg(feature = "voice")]
    key_input: Entity<TextInput>,
    #[cfg(feature = "voice")]
    voice_input: Entity<TextInput>,
    /// What the last save or test did, and whether it failed.
    #[cfg(feature = "voice")]
    voice_note: Option<(SharedString, bool)>,
    #[cfg(feature = "voice")]
    voice_busy: bool,
    /// What Colors and Shape are set to, for the Appearance summary.
    look: crate::customize_view::Summary,
    /// The nightly switch was clicked and its warning is showing.
    confirm_nightly: bool,
    /// The settings pane's scroll, so a slider that moves the layout can stay
    /// under the pointer.
    pane_scroll: gpui::ScrollHandle,
    /// Who names the branch of a new environment after its first prompt.
    namer: env_name::Namer,
    namer_input: Entity<TextInput>,
    /// Why the last crash report or usage count choice could not be saved.
    telemetry_error: Option<SharedString>,
    /// What this computer sent, newest first, while the list is open.
    sent_log: Option<Vec<serde_json::Value>>,
    /// The row whose last change could not be saved, and what to say under it.
    save_error: Option<(Id, SharedString)>,
    /// The agent whose default model is being chosen, its list open.
    choosing_default: Option<AgentKind>,
    clean_up_focus: FocusHandle,
    /// Whether arakun-pilot has settings, for the Account section.
    pilot: bool,
    /// The extension views the sidebar shows.
    views_on: Vec<crate::sidebar::View>,
    /// How many bots there are, and how many are off.
    #[cfg(feature = "bots")]
    bots: (usize, usize),
    /// The open project, if there is one.
    project: Option<ProjectSettings>,
    setup_input: Entity<TextInput>,
    check_input: Entity<TextInput>,
    base_input: Entity<TextInput>,
    pass_input: Entity<TextInput>,
    /// The saved secret being renamed or replaced, and the field for it.
    secret_edit: Option<SecretEdit>,
    secret_name_input: Entity<TextInput>,
    secret_value_input: Entity<TextInput>,
    secret_env_input: Entity<TextInput>,
    secret_ref_input: Entity<TextInput>,
    /// What the last change to a saved secret did, and whether it failed.
    secret_note: Option<(SharedString, bool)>,
    /// The sidebar's width, which the Tabs and sessions part sets too.
    pub rail_w: f32,
    /// The Linear sign-ins and Start from Linear, for Settings › Linear.
    pub linear: Option<Entity<crate::linear_view::LinearView>>,
    /// What GitHub reads, for Settings › GitHub's filter and Mark all read.
    pub github: Option<Entity<crate::github::GitHub>>,
    /// Mark all read was clicked once and asks to be sure.
    confirm_mark_all: bool,
    /// Settings › Connections, which the shell gives with `set_connections`.
    connections: Option<Entity<crate::connections_view::Page>>,
    keychain: Option<Entity<keychain::KeychainPage>>,
    keychain_store: Option<Entity<crate::keychain_store::KeychainStore>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsDialog {}

impl SettingsDialog {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        droid: bool,
        teams: Entity<crate::arakun_teams::Teams>,
        look: crate::customize_view::Summary,
        #[cfg(feature = "coderlabs")] coderspace: Option<String>,
        views_on: Vec<crate::sidebar::View>,
        project: Option<ProjectSettings>,
        pilot: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Shortcuts match too; the list's column is too narrow to say so.
        let input = cx.new(|cx| TextInput::new(t!("settings-search"), cx));
        let sub = cx.subscribe_in(&input, window, Self::on_input);
        window.focus(&input.focus_handle(cx), cx);
        let section =
            Section::ALL[LAST_SECTION.load(Ordering::Relaxed) as usize % Section::ALL.len()];
        if let Some(id) = START_ROW.lock().unwrap_or_else(|e| e.into_inner()).take() {
            input.update(cx, |i, cx| i.set_text(reg::entry(id).label, cx));
        }

        #[cfg(feature = "voice")]
        let voice = voice::settings();
        #[cfg(feature = "voice")]
        let key_input = cx.new(|cx| TextInput::new("sk_…", cx).mono().secret());
        #[cfg(feature = "voice")]
        let voice_input = cx.new(|cx| {
            let mut i = TextInput::new(t!("settings-voice-id-placeholder"), cx).mono();
            i.set_text(voice.voice_id.clone(), cx);
            i
        });
        #[cfg(feature = "voice")]
        let key_sub = cx.subscribe_in(
            &key_input,
            window,
            |this: &mut Self, _, ev, _, cx| match ev {
                InputEvent::Submit => this.save_key(cx),
                InputEvent::Cancel => cx.emit(SettingsEvent::Dismissed),
                _ => {}
            },
        );
        #[cfg(feature = "voice")]
        let voice_sub =
            cx.subscribe_in(
                &voice_input,
                window,
                |this: &mut Self, _, ev, _, cx| match ev {
                    InputEvent::Changed => this.voice_id_changed(cx),
                    InputEvent::Cancel => cx.emit(SettingsEvent::Dismissed),
                    _ => {}
                },
            );
        let namer = env_name::namer();
        let namer_input = cx.new(|cx| {
            let mut i = TextInput::new(t!("settings-naming-placeholder"), cx).mono();
            i.set_text(namer.model.clone(), cx);
            i
        });
        let namer_sub =
            cx.subscribe_in(
                &namer_input,
                window,
                |this: &mut Self, _, ev, _, cx| match ev {
                    InputEvent::Changed => {
                        let model = this.namer_input.read(cx).text().trim().to_string();
                        if model != this.namer.model {
                            this.namer.model = model;
                            env_name::set_namer(&this.namer);
                        }
                    }
                    InputEvent::Cancel => cx.emit(SettingsEvent::Dismissed),
                    _ => {}
                },
            );
        let setup_input = cx.new(|cx| {
            // l10n: an example shell command
            let mut i = TextInput::new("npm install && cp .env.example .env", cx)
                .mono()
                .redacted();
            if let Some(c) = project.as_ref().and_then(|p| p.setup.as_ref()) {
                i.set_text(c.clone(), cx);
            }
            i
        });
        let check_input = cx.new(|cx| {
            // l10n: an example shell command
            let mut i = TextInput::new("cargo test", cx).mono().redacted();
            if let Some(c) = project.as_ref().and_then(|p| p.check.as_ref()) {
                i.set_text(c.clone(), cx);
            }
            i
        });
        let base_input = cx.new(|cx| {
            let mut i = TextInput::new(t!("settings-project-base-placeholder"), cx).mono();
            if let Some(b) = project.as_ref().and_then(|p| p.base.as_ref()) {
                i.set_text(b.clone(), cx);
            }
            i
        });
        let pass_input = cx.new(|cx| {
            // l10n: example variable names
            let mut i = TextInput::new("GH_TOKEN NPM_TOKEN", cx).mono();
            if let Some(p) = project.as_ref().filter(|p| !p.pass_env.is_empty()) {
                i.set_text(p.pass_env.clone(), cx);
            }
            i
        });
        let pass_sub = cx.subscribe_in(&pass_input, window, |this: &mut Self, _, ev, _, cx| {
            this.on_pass_input(ev, cx)
        });
        let secret_name_input = cx.new(|cx| TextInput::new(t!("settings-secrets-name"), cx));
        let secret_value_input =
            cx.new(|cx| TextInput::new(t!("settings-secrets-value-placeholder"), cx).secret());
        let secret_env_input = cx.new(|cx| TextInput::new("STRIPE_KEY", cx).mono());
        let secret_ref_input = cx.new(|cx| TextInput::new("op://vault/item/field", cx).mono());
        let secret_subs = [
            &secret_name_input,
            &secret_value_input,
            &secret_env_input,
            &secret_ref_input,
        ]
        .map(|input| {
            cx.subscribe_in(input, window, |this: &mut Self, _, ev, _, cx| match ev {
                InputEvent::Submit => this.finish_secret_edit(cx),
                InputEvent::Cancel => this.cancel_secret_edit(cx),
                _ => {}
            })
        });
        let [
            secret_name_sub,
            secret_value_sub,
            secret_env_sub,
            secret_ref_sub,
        ] = secret_subs;
        let setup_sub = cx.subscribe_in(&setup_input, window, |this: &mut Self, _, ev, _, cx| {
            this.on_project_input(ProjectField::Setup, ev, cx)
        });
        let check_sub = cx.subscribe_in(&check_input, window, |this: &mut Self, _, ev, _, cx| {
            this.on_project_input(ProjectField::Check, ev, cx)
        });
        let base_sub = cx.subscribe_in(&base_input, window, |this: &mut Self, _, ev, _, cx| {
            this.on_project_input(ProjectField::Base, ev, cx)
        });
        cx.spawn(async move |this, cx| {
            let (plan, access) = cx
                .background_spawn(crate::guard::task(async move {
                    (plan::refresh(), claude_auth::access())
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.claude = plan;
                this.claude_access = access;
                cx.notify();
            });
        })
        .detach();
        #[cfg(feature = "voice")]
        cx.spawn(async move |this, cx| {
            let set = cx
                .background_spawn(crate::guard::task(
                    async move { voice::api_key().is_some() },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.voice_key = Some(set);
                cx.notify();
            });
        })
        .detach();

        teams.update(cx, |t, cx| {
            t.refresh_if_unknown(cx);
            t.refresh_if_stale(cx);
        });
        let teams_sub = cx.observe(&teams, |_, _, cx| cx.notify());
        let methods = {
            let teams = teams.clone();
            cx.new(|cx| crate::arakun_teams::methods::MethodsView::new(teams, window, cx))
        };

        Self {
            droid,
            teams,
            methods,
            #[cfg(feature = "coderlabs")]
            coderspace,
            claude: None,
            claude_access: None,
            opencode: crate::agent::opencode_providers(),
            codex: crate::agent::codex_sign_in(),
            codex_env: crate::agent::codex_env_key(),
            devin: crate::agent::devin_signed_in(),
            devin_env: crate::agent::devin_env_key(),
            grok: crate::agent::grok_signed_in(),
            grok_env: crate::agent::grok_env_key(),
            antigravity: crate::agent::antigravity_signed_in(),
            antigravity_env: crate::agent::antigravity_env_key(),
            input,
            section,
            #[cfg(feature = "voice")]
            voice,
            #[cfg(feature = "voice")]
            voice_key: None,
            #[cfg(feature = "voice")]
            key_input,
            #[cfg(feature = "voice")]
            voice_input,
            #[cfg(feature = "voice")]
            voice_note: None,
            #[cfg(feature = "voice")]
            voice_busy: false,
            namer,
            namer_input,
            telemetry_error: None,
            sent_log: None,
            save_error: None,
            choosing_default: None,
            clean_up_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            pilot,
            views_on,
            #[cfg(feature = "bots")]
            bots: {
                let all = crate::bots::store::list(&crate::bots::store::root());
                (all.len(), all.iter().filter(|b| !b.active).count())
            },
            project,
            setup_input,
            check_input,
            base_input,
            pass_input,
            secret_edit: None,
            secret_name_input,
            secret_value_input,
            secret_env_input,
            secret_ref_input,
            secret_note: None,
            look,
            rail_w: crate::state::RAIL_W,
            linear: None,
            github: None,
            confirm_mark_all: false,
            connections: None,
            keychain: None,
            keychain_store: None,
            confirm_nightly: false,
            pane_scroll: gpui::ScrollHandle::new(),
            _subs: vec![
                sub,
                #[cfg(feature = "voice")]
                key_sub,
                #[cfg(feature = "voice")]
                voice_sub,
                namer_sub,
                teams_sub,
                setup_sub,
                check_sub,
                base_sub,
                pass_sub,
                secret_name_sub,
                secret_value_sub,
                secret_env_sub,
                secret_ref_sub,
            ],
        }
    }

    /// Saves the project's setup script, check or base branch as it is typed, like
    /// the naming model, so closing the dialog keeps what the field shows.
    fn on_project_input(&mut self, field: ProjectField, ev: &InputEvent, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Changed => {}
            InputEvent::Cancel => return cx.emit(SettingsEvent::Dismissed),
            _ => return,
        }
        let Some(project) = self.project.as_mut().filter(|p| !p.remote) else {
            return;
        };
        let (input, saved) = match field {
            ProjectField::Setup => (&self.setup_input, &mut project.setup),
            ProjectField::Check => (&self.check_input, &mut project.check),
            ProjectField::Base => (&self.base_input, &mut project.base),
        };
        let text = input.read(cx).text().trim().to_string();
        let value = (!text.is_empty()).then_some(text);
        if *saved == value {
            return;
        }
        *saved = value.clone();
        let project = project.path.clone();
        cx.emit(match field {
            ProjectField::Base => SettingsEvent::ProjectBase {
                project,
                base: value,
            },
            _ => SettingsEvent::ProjectCommand {
                project,
                check: field == ProjectField::Check,
                command: value,
            },
        });
    }

    /// Saves the names in Pass to agents as they are typed.
    fn on_pass_input(&mut self, ev: &InputEvent, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Changed => {}
            InputEvent::Cancel => return cx.emit(SettingsEvent::Dismissed),
            _ => return,
        }
        let Some(project) = self.project.as_mut().filter(|p| !p.remote) else {
            return;
        };
        let names = pass_env_names(self.pass_input.read(cx).text());
        let joined = names.join(" ");
        if project.pass_env == joined {
            return;
        }
        project.pass_env = joined;
        cx.emit(SettingsEvent::ProjectPassEnv {
            project: project.path.clone(),
            names,
        });
    }

    /// Opens the field to rename or replace a saved secret. The value field
    /// starts empty: no screen shows a stored value.
    fn edit_secret(&mut self, edit: SecretEdit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        let input = match &edit {
            SecretEdit::Rename(id) => {
                let Some(s) = project.secrets.iter().find(|s| &s.id == id) else {
                    return;
                };
                let name = s.name.clone();
                self.secret_name_input
                    .update(cx, |i, cx| i.set_text(name, cx));
                self.secret_name_input.clone()
            }
            SecretEdit::Replace(_) => {
                self.secret_value_input.update(cx, |i, cx| i.clear(cx));
                self.secret_value_input.clone()
            }
            SecretEdit::Reference(id) => {
                let reference = project
                    .secrets
                    .iter()
                    .find(|s| &s.id == id)
                    .and_then(|s| s.reference.clone())
                    .unwrap_or_default();
                self.secret_ref_input
                    .update(cx, |i, cx| i.set_text(reference, cx));
                self.secret_ref_input.clone()
            }
            SecretEdit::Env(id) => {
                let var = project
                    .secrets
                    .iter()
                    .find(|s| &s.id == id)
                    .and_then(|s| s.env.clone())
                    .unwrap_or_default();
                self.secret_env_input
                    .update(cx, |i, cx| i.set_text(var, cx));
                self.secret_env_input.clone()
            }
        };
        window.focus(&input.focus_handle(cx), cx);
        self.secret_edit = Some(edit);
        self.secret_note = None;
        cx.notify();
    }

    fn cancel_secret_edit(&mut self, cx: &mut Context<Self>) {
        self.secret_value_input.update(cx, |i, cx| i.clear(cx));
        self.secret_edit = None;
        cx.notify();
    }

    /// Saves the new name, or the new value to the keyring.
    fn finish_secret_edit(&mut self, cx: &mut Context<Self>) {
        let (Some(edit), Some(project)) = (self.secret_edit.clone(), self.project.as_mut()) else {
            return;
        };
        match edit {
            SecretEdit::Rename(id) => {
                let typed = self.secret_name_input.read(cx).text().to_string();
                match crate::agent::saved_secret::check_name(&typed, &project.secrets, Some(&id)) {
                    Ok(name) => {
                        if let Some(s) = project.secrets.iter_mut().find(|s| s.id == id) {
                            s.name = name.clone();
                        }
                        cx.emit(SettingsEvent::ProjectSecretRename {
                            project: project.path.clone(),
                            id,
                            name,
                        });
                        self.secret_edit = None;
                        self.secret_note = None;
                    }
                    Err(e) => self.secret_note = Some((e.into(), true)),
                }
            }
            SecretEdit::Env(id) => {
                let typed = self.secret_env_input.read(cx).text().to_string();
                let env = crate::agent::saved_secret::check_env(&typed).and_then(|env| {
                    let taken = project
                        .secrets
                        .iter()
                        .any(|s| s.id != id && env.is_some() && s.env == env);
                    if taken {
                        return Err(t!("settings-secrets-env-taken").to_string());
                    }
                    Ok(env)
                });
                match env {
                    Ok(env) => {
                        if let Some(s) = project.secrets.iter_mut().find(|s| s.id == id) {
                            s.env = env.clone();
                        }
                        cx.emit(SettingsEvent::ProjectSecretEnv {
                            project: project.path.clone(),
                            id,
                            env,
                        });
                        self.secret_edit = None;
                        self.secret_note = None;
                    }
                    Err(e) => self.secret_note = Some((e.into(), true)),
                }
            }
            SecretEdit::Reference(id) => {
                let typed = self.secret_ref_input.read(cx).text().to_string();
                let reference = match crate::password_manager::Reference::parse(&typed) {
                    Ok(r) => r.as_str().to_string(),
                    Err(e) => {
                        self.secret_note = Some((e.into(), true));
                        cx.notify();
                        return;
                    }
                };
                let Some(s) = project.secrets.iter_mut().find(|s| s.id == id) else {
                    return;
                };
                s.reference = Some(reference.clone());
                let saved = s.clone();
                cx.emit(SettingsEvent::ProjectSecretReference {
                    project: project.path.clone(),
                    id,
                    reference: Some(reference),
                });
                self.secret_edit = None;
                self.secret_note = Some((
                    t!("settings-secrets-reference-saved", name = &saved.name),
                    false,
                ));
                // The value it had in the keyring is not needed any more.
                cx.background_spawn(crate::guard::task(async move {
                    crate::agent::saved_secret::remove(&saved);
                }))
                .detach();
            }
            SecretEdit::Replace(id) => {
                let Some(mut saved) = project.secrets.iter().find(|s| s.id == id).cloned() else {
                    return;
                };
                let value = self.secret_value_input.read(cx).text().to_string();
                if value.is_empty() {
                    return;
                }
                self.secret_value_input.update(cx, |i, cx| i.clear(cx));
                self.secret_edit = None;
                let project_path = project.path.clone();
                cx.spawn(async move |this, cx| {
                    let name = saved.name.clone();
                    // A value typed here takes the place of a reference.
                    let had_reference = saved.reference.take().is_some();
                    let done = cx
                        .background_spawn(crate::guard::task(async move {
                            crate::agent::saved_secret::replace(&saved, &value)
                        }))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if done.is_ok() && had_reference {
                            if let Some(s) = this
                                .project
                                .as_mut()
                                .and_then(|p| p.secrets.iter_mut().find(|s| s.id == id))
                            {
                                s.reference = None;
                            }
                            cx.emit(SettingsEvent::ProjectSecretReference {
                                project: project_path,
                                id,
                                reference: None,
                            });
                        }
                        this.secret_note = Some(match done {
                            Ok(()) => (t!("settings-secrets-replaced", name = &name), false),
                            Err(e) => (
                                t!("settings-secrets-replace-failed", error = e.to_string()),
                                true,
                            ),
                        });
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Check: reads a saved secret from its password manager, past what was
    /// read before, and says whether that worked, never what it read.
    fn check_secret(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(saved) = self
            .project
            .as_ref()
            .and_then(|p| p.secrets.iter().find(|s| s.id == id))
            .cloned()
        else {
            return;
        };
        let Some(reference) = saved.reference.clone() else {
            return;
        };
        self.secret_note = Some((t!("settings-secrets-reading", name = &saved.name), false));
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(crate::guard::task(async move {
                    crate::password_manager::check(&reference)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.secret_note = Some(match done {
                    Ok(()) => (t!("settings-secrets-check-ok", name = &saved.name), false),
                    Err(e) => (e.into(), true),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Refresh: forgets what was read from password managers in this run.
    fn refresh_secrets(&mut self, cx: &mut Context<Self>) {
        crate::password_manager::refresh();
        self.secret_note = Some((t!("settings-secrets-refreshed"), false));
        cx.notify();
    }

    /// Removes a saved secret: its value from the keyring, its name from the
    /// project.
    fn remove_secret(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let Some(at) = project.secrets.iter().position(|s| s.id == id) else {
            return;
        };
        let saved = project.secrets.remove(at);
        cx.emit(SettingsEvent::ProjectSecretRemove {
            project: project.path.clone(),
            id: saved.id.clone(),
        });
        if self
            .secret_edit
            .as_ref()
            .is_some_and(|e| e.id() == saved.id)
        {
            self.cancel_secret_edit(cx);
        }
        self.secret_note = Some((t!("settings-secrets-removed", name = &saved.name), false));
        cx.background_spawn(crate::guard::task(async move {
            crate::agent::saved_secret::remove(&saved);
        }))
        .detach();
        cx.notify();
    }

    /// Settings › Project › Saved secrets: each one by name, its value
    /// masked, with Rename, Replace and Remove.
    fn render_saved_secrets(
        &self,
        project: &ProjectSettings,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        let can_move = self
            .keychain_store
            .as_ref()
            .is_some_and(|k| k.read(cx).editable().is_some());
        if project.secrets.is_empty() {
            rows.push(
                row(
                    t!("settings-secrets-none"),
                    t!("settings-secrets-none-hint"),
                    div().into_any_element(),
                )
                .into_any_element(),
            );
        }
        for (i, s) in project.secrets.iter().enumerate() {
            let editing = self.secret_edit.as_ref().filter(|e| e.id() == s.id);
            let control = match editing {
                Some(edit) => {
                    let input = match edit {
                        SecretEdit::Rename(_) => self.secret_name_input.clone(),
                        SecretEdit::Replace(_) => self.secret_value_input.clone(),
                        SecretEdit::Env(_) => self.secret_env_input.clone(),
                        SecretEdit::Reference(_) => self.secret_ref_input.clone(),
                    };
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .child(field(input, 220.))
                        .child(
                            ui::button(
                                ("set-secret-done", i),
                                t!("settings-secrets-save"),
                                ButtonKind::Outline,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.finish_secret_edit(cx))),
                        )
                        .child(
                            ui::button(
                                ("set-secret-cancel", i),
                                t!("settings-secrets-cancel"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_secret_edit(cx))),
                        )
                }
                None => {
                    let (rename, replace, remove, env) =
                        (s.id.clone(), s.id.clone(), s.id.clone(), s.id.clone());
                    let (reference, check, moved) = (s.id.clone(), s.id.clone(), s.id.clone());
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        // The plain ones bring their own space.
                        .gap_y(crate::ui::sp(6.))
                        .child(
                            ui::button(
                                ("set-secret-rename", i),
                                t!("settings-secrets-rename"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_secret(SecretEdit::Rename(rename.clone()), window, cx)
                                },
                            )),
                        )
                        .child(
                            ui::button(
                                ("set-secret-env", i),
                                t!("settings-secrets-variable"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_secret(SecretEdit::Env(env.clone()), window, cx)
                                },
                            )),
                        )
                        .when(s.reference.is_some(), |d| {
                            d.child(
                                ui::button(
                                    ("set-secret-check", i),
                                    t!("settings-secrets-check"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.check_secret(&check, cx)
                                    }),
                                ),
                            )
                        })
                        .child(
                            ui::button(
                                ("set-secret-ref", i),
                                t!("settings-secrets-use-manager"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_secret(
                                        SecretEdit::Reference(reference.clone()),
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        )
                        .when(can_move && s.reference.is_none(), |d| {
                            d.child(
                                ui::button(
                                    ("set-secret-move", i),
                                    t!("settings-secrets-move"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                // action: none, it acts on one row of this page.
                                .on_click(cx.listener(
                                    move |this, _, window, cx| this.move_secret(&moved, window, cx),
                                )),
                            )
                        })
                        .child(
                            ui::button(
                                ("set-secret-replace", i),
                                if s.reference.is_some() {
                                    t!("settings-secrets-value")
                                } else {
                                    t!("settings-secrets-replace")
                                },
                                ButtonKind::Outline,
                                true,
                            )
                            .ml(crate::ui::sp(6.))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_secret(
                                        SecretEdit::Replace(replace.clone()),
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        )
                        .child(
                            ui::button(
                                ("set-secret-remove", i),
                                t!("settings-secrets-remove"),
                                ButtonKind::Danger,
                                true,
                            )
                            .ml(crate::ui::sp(6.))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.remove_secret(&remove, cx)),
                            ),
                        )
                }
            };
            let kept: SharedString = match &s.reference {
                Some(r) => t!("settings-secrets-from-manager", reference = r),
                None => MASKED.into(),
            };
            let hint = match (&s.env, editing) {
                (_, Some(SecretEdit::Env(_))) => t!("settings-secrets-env-hint"),
                (_, Some(SecretEdit::Reference(_))) => t!("settings-secrets-reference-hint"),
                (_, Some(SecretEdit::Replace(_))) if s.reference.is_some() => {
                    t!("settings-secrets-replace-hint")
                }
                (Some(var), _) => t!("settings-secrets-env-note", kept = &*kept, var = var),
                (None, _) => kept,
            };
            // Its buttons are too many to share a line with the text.
            rows.push(
                stacked_row(s.name.clone(), hint, control.into_any_element()).into_any_element(),
            );
        }
        if project.secrets.iter().any(|s| s.reference.is_some()) {
            rows.push(
                row(
                    t!("settings-secrets-manager"),
                    t!("settings-secrets-manager-hint"),
                    ui::button(
                        "set-secret-refresh",
                        t!("settings-secrets-refresh"),
                        ButtonKind::Outline,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_secrets(cx)))
                    .into_any_element(),
                )
                .into_any_element(),
            );
        }
        let mut parts = vec![titled(&t!("settings-secrets-title"), rows)];
        if let Some((text, failed)) = &self.secret_note {
            parts.push(
                div()
                    .px(crate::ui::sp(4.))
                    .ty(Type::Label)
                    .text_color(if *failed {
                        theme::danger().into()
                    } else {
                        theme::text_subtle()
                    })
                    .child(text.clone())
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .children(parts)
            .into_any_element()
    }

    #[cfg(feature = "voice")]
    fn save_key(&mut self, cx: &mut Context<Self>) {
        let key = self.key_input.read(cx).text().trim().to_string();
        if key.is_empty() || self.voice_busy {
            return;
        }
        self.voice_busy = true;
        self.voice_note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(crate::guard::task(
                    async move { voice::store_api_key(&key) },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.voice_busy = false;
                match saved {
                    Ok(()) => {
                        this.voice_key = Some(true);
                        this.key_input.update(cx, |i, cx| i.set_text("", cx));
                        this.voice_note = Some((t!("settings-voice-key-saved"), false));
                    }
                    Err(e) => {
                        this.voice_note = Some((
                            t!("settings-voice-key-save-failed", error = e.to_string()),
                            true,
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(feature = "voice")]
    fn remove_key(&mut self, cx: &mut Context<Self>) {
        if self.voice_busy {
            return;
        }
        self.voice_busy = true;
        cx.spawn(async move |this, cx| {
            cx.background_spawn(crate::guard::task(async move { voice::clear_api_key() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.voice_busy = false;
                this.voice_key = Some(false);
                this.voice_note = Some((t!("settings-voice-key-removed"), false));
                cx.notify();
            });
        })
        .detach();
    }

    /// Picks the agent that names branches; a new agent starts on its small model.
    fn set_namer_choice(&mut self, choice: env_name::Choice, cx: &mut Context<Self>) {
        if choice == self.namer.choice {
            return;
        }
        self.namer.choice = choice;
        if let Some(agent) = choice.agent() {
            self.namer.model = env_name::default_model(agent).to_string();
            let model = self.namer.model.clone();
            self.namer_input.update(cx, |i, cx| i.set_text(model, cx));
        }
        env_name::set_namer(&self.namer);
        cx.notify();
    }

    #[cfg(feature = "voice")]
    fn set_tone(&mut self, tone: Tone, cx: &mut Context<Self>) {
        self.voice.tone = tone;
        voice::store(&self.voice);
        cx.notify();
    }

    #[cfg(feature = "voice")]
    fn voice_id_changed(&mut self, cx: &mut Context<Self>) {
        let id = self.voice_input.read(cx).text().trim().to_string();
        if (id.is_empty() || voice::valid_voice_id(&id)) && id != self.voice.voice_id {
            self.voice.voice_id = id;
            voice::store(&self.voice);
        }
        cx.notify();
    }

    #[cfg(feature = "voice")]
    fn test_voice(&mut self, cx: &mut Context<Self>) {
        if self.voice_busy {
            return;
        }
        let id = self.voice.voice_id.clone();
        let tone = self.voice.tone;
        self.voice_busy = true;
        self.voice_note = None;
        voice::cancel(TEST_KEY);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let wav = cx
                .background_spawn(crate::guard::task(async move {
                    let key =
                        voice::api_key().ok_or_else(|| t!("settings-voice-no-key").to_string())?;
                    voice::fetch(&key, &id, tone, voice::SAMPLE)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.voice_busy = false;
                match wav {
                    Ok(path) => voice::play(TEST_KEY, path),
                    Err(e) => this.voice_note = Some((e.into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => {
                self.query_connections(cx);
                let shown = self.shown(cx);
                if !shown.contains(&self.section)
                    && let Some(&first) = shown.first()
                {
                    self.section = first;
                }
                cx.notify();
            }
            InputEvent::Up => self.move_section(-1, cx),
            InputEvent::Down | InputEvent::Complete => self.move_section(1, cx),
            InputEvent::Cancel => {
                if self.query(cx).is_empty() {
                    cx.emit(SettingsEvent::Dismissed);
                } else {
                    self.input.update(cx, |i, cx| i.set_text("", cx));
                }
            }
            InputEvent::Submit | InputEvent::SubmitAlt => {}
        }
    }

    /// Gives Settings › Connections its page; its sign-ins and installs go to
    /// the shell as [`SettingsEvent::Account`].
    pub fn set_connections(
        &mut self,
        page: Entity<crate::connections_view::Page>,
        cx: &mut Context<Self>,
    ) {
        self._subs.push(cx.subscribe(
            &page,
            |_, _, ev: &crate::connections_view::PageEvent, cx| match ev {
                crate::connections_view::PageEvent::Account(id, action) => {
                    cx.emit(SettingsEvent::Account(id.clone(), *action))
                }
            },
        ));
        self.connections = Some(page);
        self.query_connections(cx);
    }

    /// Gives Settings › Keychain its page.
    pub fn set_keychain(
        &mut self,
        store: Entity<crate::keychain_store::KeychainStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = self.pane_scroll.clone();
        let page = cx.new(|cx| keychain::KeychainPage::new(store.clone(), scroll, window, cx));
        self._subs.push(cx.subscribe(
            &page,
            |this, _, ev: &keychain::KeychainEvent, cx| match ev {
                keychain::KeychainEvent::SignIn => cx.emit(SettingsEvent::OpenProfile),
                keychain::KeychainEvent::Close => cx.emit(SettingsEvent::Dismissed),
                keychain::KeychainEvent::Moved { project, saved } => {
                    this.secret_moved(project, saved, cx)
                }
                // The project's own switch follows with `set_projects`.
                keychain::KeychainEvent::Stop(project) => cx.emit(SettingsEvent::ProjectKeychain {
                    project: project.clone(),
                    on: false,
                }),
            },
        ));
        // Move to keychain shows once there is one to move to.
        self._subs.push(cx.observe(&store, |_, _, cx| cx.notify()));
        store.update(cx, |s, cx| s.refresh(cx));
        self.keychain_store = Some(store);
        self.keychain = Some(page);
        cx.notify();
    }

    /// Takes in how this computer's projects are, whenever one changes: a
    /// session can save a secret or let a project use the keychain meanwhile.
    pub fn set_projects(&mut self, list: Vec<KeyProject>, cx: &mut Context<Self>) {
        let mine = self.project.as_mut();
        if let Some(mine) = mine
            && let Some(now) = list.iter().find(|p| p.path == mine.path)
        {
            mine.keychain = now.keychain;
            mine.secrets.clone_from(&now.secrets);
            let edited = self.secret_edit.as_ref();
            if edited.is_some_and(|e| !now.secrets.iter().any(|s| s.id == e.id())) {
                self.cancel_secret_edit(cx);
            }
            cx.notify();
        }
        if let Some(page) = &self.keychain {
            page.update(cx, |p, cx| p.set_projects(list, cx));
        }
    }

    /// The keychain has a project's secret now, so the project lets it go.
    fn secret_moved(&mut self, project: &std::path::Path, saved: &Saved, cx: &mut Context<Self>) {
        if self.project.as_ref().is_some_and(|p| p.path == project) {
            self.remove_secret(&saved.id, cx);
            // It was moved, so "Removed" would mislead.
            self.secret_note = None;
            return;
        }
        cx.emit(SettingsEvent::ProjectSecretRemove {
            project: project.to_path_buf(),
            id: saved.id.clone(),
        });
        let saved = saved.clone();
        cx.background_spawn(crate::guard::task(async move {
            crate::agent::saved_secret::remove(&saved);
        }))
        .detach();
    }

    /// Takes a project's saved secret to the keychain's form.
    fn move_secret(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(project), Some(page)) = (&self.project, self.keychain.clone()) else {
            return;
        };
        let Some(saved) = project.secrets.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let path = project.path.clone();
        self.show(Section::Keychain, cx);
        page.update(cx, |p, cx| p.move_here(path, saved, window, cx));
    }

    /// Passes the search on to the Connections page, which keeps the rows
    /// it names.
    fn query_connections(&self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        let whole = Self::whole(Section::Connections, &q);
        if let Some(page) = &self.connections {
            page.update(cx, |p, cx| p.set_query(&q, whole, cx));
        }
    }

    /// A button that opens Settings › Connections, where an agent signs in.
    fn connections_link(&self, agent: AgentKind, cx: &mut Context<Self>) -> AnyElement {
        ui::button_with(
            SharedString::from(format!("set-{}-connections", agent.id())),
            Some("link01"),
            t!("settings-agent-open-connections"),
            ButtonKind::Outline,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.select(Section::Connections, cx)))
        .into_any_element()
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_lowercase()
    }

    fn shortcut_matches(query: &str, line: &crate::keymap::Line) -> bool {
        let keys = Self::shortcut_keys(line);
        query.is_empty()
            || line.label.get().to_lowercase().contains(query)
            || line.label.english().to_lowercase().contains(query)
            || keys.to_lowercase().contains(query)
            || crate::platform::shortcut_label(&keys)
                .to_lowercase()
                .contains(query)
            || line.group.get().to_lowercase().contains(query)
            || line.group.english().to_lowercase().contains(query)
    }

    /// A line's keys as `keycaps` reads them: "Ctrl+K / Ctrl+P".
    fn shortcut_keys(line: &crate::keymap::Line) -> String {
        crate::keymap::key_labels(&line.keys, true).join(" / ")
    }

    /// The sections the search leaves, in order.
    fn shown(&self, cx: &App) -> Vec<Section> {
        let q = self.query(cx);
        Section::ALL
            .iter()
            .copied()
            .filter(|s| listed(*s, &q))
            .collect()
    }

    /// Moves an open dialog to Branches; its pending edits stay.
    pub fn show_branches(&mut self, cx: &mut Context<Self>) {
        self.show(Section::Branches, cx);
    }

    /// Puts the keyboard back on the button the Clean up dialog came from.
    pub fn focus_clean_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.clean_up_focus, cx);
    }

    /// Moves an open dialog to Tabs; its pending edits stay.
    pub fn show_tabs(&mut self, cx: &mut Context<Self>) {
        self.show(Section::Tabs, cx);
    }

    /// Moves an open dialog to Account; its pending edits stay.
    pub fn show_account(&mut self, cx: &mut Context<Self>) {
        self.show(Section::Account, cx);
    }

    /// Moves an open dialog to Keychain; its pending edits stay.
    pub fn show_keychain(&mut self, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Section::Keychain, cx);
        if let Some(page) = self.keychain.clone().filter(|_| add) {
            page.update(cx, |p, cx| p.add(window, cx));
        }
    }

    /// Moves an open dialog to Keychain, on the recovery code of the keychain
    /// that a session's card made.
    pub fn show_keychain_code(
        &mut self,
        code: crate::keychain::RecoveryCode,
        cx: &mut Context<Self>,
    ) {
        self.show(Section::Keychain, cx);
        if let Some(page) = &self.keychain {
            page.update(cx, |p, cx| p.show_code(code, None, cx));
        }
    }

    fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        // A search that leaves the section out would show its own empty page.
        if !listed(section, &self.query(cx)) {
            self.input.update(cx, |input, cx| input.set_text("", cx));
        }
        self.select(section, cx);
    }

    fn select(&mut self, s: Section, cx: &mut Context<Self>) {
        self.section = s;
        let ix = Section::ALL.iter().position(|x| *x == s).unwrap_or(0);
        LAST_SECTION.store(ix as u8, Ordering::Relaxed);
        cx.notify();
    }

    fn move_section(&mut self, delta: isize, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        if shown.is_empty() {
            return;
        }
        let at = shown.iter().position(|s| *s == self.section).unwrap_or(0) as isize;
        let next = (at + delta).rem_euclid(shown.len() as isize) as usize;
        self.select(shown[next], cx);
    }

    /// A sign-in in `~/.codex` comes first, as it does for the adapter; a key
    /// only in the environment is named by its variable, never shown.
    fn codex_status(&self) -> SharedString {
        match (self.codex, self.codex_env) {
            (Some(how), _) => t!("settings-agent-signed-in-detail", detail = how),
            (None, Some(var)) => t!("settings-agent-api-key", var = var),
            (None, None) => t!("settings-agent-not-signed-in"),
        }
    }

    /// Devin's own sign-in comes first; a key only in the environment is named
    /// by its variable, never shown.
    fn devin_status(&self) -> SharedString {
        match (self.devin, self.devin_env) {
            (true, _) => t!("settings-agent-signed-in"),
            (false, Some(var)) => t!("settings-agent-api-key", var = var),
            (false, None) => t!("settings-agent-not-signed-in"),
        }
    }

    /// Grok Build's own sign-in comes first; a key only in the environment is named
    /// by its variable, never shown.
    fn grok_status(&self) -> SharedString {
        match (self.grok, self.grok_env) {
            (true, _) => t!("settings-agent-signed-in"),
            (false, Some(var)) => t!("settings-agent-api-key", var = var),
            (false, None) => t!("settings-agent-not-signed-in"),
        }
    }

    /// agy's own sign-in comes first; the key is named by its variable. With no
    /// file, agy may still be signed in through the system keyring.
    fn antigravity_status(&self) -> SharedString {
        match (self.antigravity, self.antigravity_env) {
            (true, _) => t!("settings-agent-signed-in"),
            (false, Some(var)) => t!("settings-agent-api-key", var = var),
            (false, None) => t!("settings-agent-no-sign-in-found"),
        }
    }

    /// Whether an agent's section gets the green dot: it can run, through a
    /// sign-in or a key. `false` for the other sections.
    fn signed_in(&self, s: Section) -> bool {
        match s {
            Section::Claude => self.claude.is_some() || self.claude_access.is_some(),
            Section::Codex => self.codex.is_some() || self.codex_env.is_some(),
            Section::Droid => self.droid,
            Section::OpenCode => !self.opencode.is_empty(),
            Section::Devin => self.devin || self.devin_env.is_some(),
            Section::GrokBuild => self.grok || self.grok_env.is_some(),
            Section::Antigravity => self.antigravity || self.antigravity_env.is_some(),
            _ => false,
        }
    }

    /// Whether the search leaves the row of `id`: everything shows for an
    /// empty search or one that matches the row's section by name.
    fn shows(id: Id, query: &str) -> bool {
        let e = reg::entry(id);
        e.available() && (query.is_empty() || e.section.matches_itself(query) || e.matches(query))
    }

    /// The parts of a section that are not rows of the registry show only
    /// when the whole section does.
    fn whole(s: Section, query: &str) -> bool {
        query.is_empty() || s.matches_itself(query)
    }

    /// Language: the system's, or one this build has, each in its own name.
    /// It applies at once: every window draws again with the new words.
    fn language_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let chosen = crate::l10n::choice();
        let choices = std::iter::once(None).chain(crate::l10n::languages().into_iter().map(Some));
        let mut seg = ui::segmented();
        for (i, tag) in choices.enumerate() {
            let label: SharedString = match &tag {
                None => crate::t!("settings-language-system"),
                Some(tag) => crate::l10n::name(tag).into(),
            };
            let on = tag == chosen;
            seg = seg.child(
                ui::segment((reg::entry(Id::Language).key, i), None, label, on).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let saving = crate::l10n::set_choice(tag.clone());
                        this.watch_save(Id::Language, saving, cx);
                        cx.refresh_windows();
                    }),
                ),
            );
        }
        self.with_save_error(Id::Language, reg_row(Id::Language, seg))
    }

    /// When the Dynamic Island shows: always, when something needs you, or never.
    fn island_row(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::island::Show;
        let chosen = crate::island::show();
        let mut seg = ui::segmented();
        for (i, choice) in Show::ALL.into_iter().enumerate() {
            seg = seg.child(
                ui::segment(
                    (reg::entry(Id::Island).key, i),
                    None,
                    choice.label(),
                    choice == chosen,
                )
                // action: none, a setting of this dialog.
                .on_click(cx.listener(move |_, _, _, cx| {
                    if crate::island::show() != choice {
                        crate::island::set_show(choice);
                        crate::telemetry::count(crate::telemetry::Counter::SettingChanged(
                            reg::entry(Id::Island).key,
                        ));
                        cx.emit(SettingsEvent::Switched(Id::Island));
                    }
                    cx.notify();
                })),
            );
        }
        #[allow(unused_mut)]
        let mut rows: Vec<gpui::Div> = Vec::new();
        #[cfg(windows)]
        if let Some(until) = crate::settings::island_hidden_until() {
            let show = ui::button(
                "island-show-now",
                t!("settings-island-show-now"),
                ui::ButtonKind::Outline,
                true,
            )
            // action: none, a setting of this dialog.
            .on_click(cx.listener(|this, _, _, cx| {
                let saving = crate::settings::change(|s| s.general.island_hidden_until = None);
                this.watch_save(Id::Island, saving, cx);
                cx.notify();
            }));
            let hidden = island_note(
                t!("settings-island-hidden", time = crate::island::clock(until)),
                show,
            );
            rows.push(hidden);
        }
        #[cfg(windows)]
        let muted = crate::settings::read(|s| s.general.island_muted.len());
        #[cfg(windows)]
        if muted > 0 {
            let unmute = ui::button(
                "island-unmute-all",
                t!("settings-island-unmute"),
                ui::ButtonKind::Outline,
                true,
            )
            // action: none, a setting of this dialog.
            .on_click(cx.listener(|this, _, _, cx| {
                let saving = crate::settings::change(|s| s.general.island_muted.clear());
                this.watch_save(Id::Island, saving, cx);
                cx.notify();
            }));
            rows.push(island_note(
                t!("settings-island-muted", count = muted),
                unmute,
            ));
        }
        let all = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(seg)
            .children(rows);
        self.with_save_error(Id::Island, reg_stacked(Id::Island, all))
    }

    /// How large the island is. It reads the settings and follows by itself.
    #[cfg(windows)]
    fn island_size_row(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::settings::IslandSize;
        let chosen = crate::settings::island_size();
        let mut seg = ui::segmented();
        for (i, choice) in IslandSize::ALL.into_iter().enumerate() {
            seg = seg.child(
                ui::segment(
                    (reg::entry(Id::IslandSize).key, i),
                    None,
                    choice.label(),
                    choice == chosen,
                )
                // action: none, a setting of this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let saving = crate::settings::change(|s| s.general.island_size = choice);
                    this.watch_save(Id::IslandSize, saving, cx);
                    cx.notify();
                })),
            );
        }
        self.with_save_error(Id::IslandSize, reg_row(Id::IslandSize, seg))
    }

    /// Where the island is: it is dragged there, so the row only puts it back.
    /// The island reads the settings and moves by itself.
    #[cfg(windows)]
    fn island_place_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let moved = crate::settings::read(|s| s.general.island_place.is_some());
        let reset = ui::button(
            "island-place-reset",
            t!("settings-island-place-reset"),
            ui::ButtonKind::Outline,
            moved,
        )
        .when(moved, |b| {
            // action: none, a setting of this dialog.
            b.on_click(cx.listener(|this, _, _, cx| {
                let saving = crate::settings::change(|s| s.general.island_place = None);
                this.watch_save(Id::IslandPlace, saving, cx);
                cx.notify();
            }))
        });
        self.with_save_error(Id::IslandPlace, reg_row(Id::IslandPlace, reset))
    }

    /// A registry switch, as the palette turns it too.
    fn switch_row(&self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        self.switch_row_hint(id, reg::entry(id).hint, cx)
    }

    /// A registry switch with a hint that says more than the registry's. One
    /// an environment variable decides says which, and does not turn; one
    /// whose change could not be saved says so under it.
    fn switch_row_hint(
        &self,
        id: Id,
        hint: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let e = reg::entry(id);
        let forced = e.forced();
        let hint: SharedString = hint.into();
        let hint = match forced {
            Some(f) => t!("settings-set-by-env", hint = &*hint, var = f.var),
            None => hint,
        };
        let row = toggle_row(e.key, e.label, hint, e.on().unwrap_or(false))
            .when(forced.is_some(), |d| d.cursor_default())
            .on_click(cx.listener(move |this, _, _, cx| {
                let on = !reg::entry(id).on().unwrap_or(false);
                let Some(saving) = reg::set(id, on) else {
                    return;
                };
                #[cfg(feature = "voice")]
                if id == Id::ReadAloud {
                    this.voice.enabled = on;
                }
                this.watch_save(id, saving, cx);
                cx.emit(SettingsEvent::Switched(id));
                cx.notify();
            }));
        self.with_save_error(id, row.into_any_element())
    }

    /// Clears the row's last failure, then shows a new one if `saving` fails.
    fn watch_save(&mut self, id: Id, saving: crate::settings::Saving, cx: &mut Context<Self>) {
        if self.save_error.as_ref().is_some_and(|(at, _)| *at == id) {
            self.save_error = None;
        }
        cx.spawn(async move |this, cx| {
            if saving.saved().await {
                return;
            }
            this.update(cx, |this, cx| {
                this.save_error = Some((id, t!("settings-save-failed")));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// `row`, with the reason under it when the row's last change could not
    /// be saved.
    fn with_save_error(&self, id: Id, row: AnyElement) -> AnyElement {
        match &self.save_error {
            Some((at, why)) if *at == id => div()
                .flex()
                .flex_col()
                .child(row)
                .child(error_line(why.clone()))
                .into_any_element(),
            _ => row,
        }
    }

    /// One of a swarm's two limits, `Id::SwarmAtOnce` or `Id::SwarmInAll`,
    /// with the numbers it offers.
    fn swarm_limit_row(&self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        use crate::settings::{SWARM_AT_ONCE_CHOICES, SWARM_IN_ALL_CHOICES};
        let at_once = id == Id::SwarmAtOnce;
        let (choices, chosen) = crate::settings::read(|s| {
            if at_once {
                (SWARM_AT_ONCE_CHOICES, s.general.swarm_at_once)
            } else {
                (SWARM_IN_ALL_CHOICES, s.general.swarm_in_all)
            }
        });
        let mut seg = ui::segmented();
        for (i, n) in choices.into_iter().enumerate() {
            seg = seg.child(
                ui::segment((reg::entry(id).key, i), None, n.to_string(), n == chosen)
                    // action: none, a setting of this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let saving = crate::settings::change(|s| {
                            if at_once {
                                s.general.swarm_at_once = n;
                            } else {
                                s.general.swarm_in_all = n;
                            }
                        });
                        this.watch_save(id, saving, cx);
                        // The starts in line go on when more may work at once.
                        cx.emit(SettingsEvent::Switched(id));
                        cx.notify();
                    })),
            );
        }
        let e = reg::entry(id);
        let row = row(e.label, e.hint, seg.into_any_element()).into_any_element();
        self.with_save_error(id, row)
    }

    /// The card of `rows`, under the registry's caption for the first, with
    /// only the rows the search leaves. `None` when it leaves none.
    fn card(query: &str, rows: Vec<(Id, AnyElement)>) -> Option<AnyElement> {
        let caption = reg::entry(rows.first()?.0).card.get();
        Self::card_titled(&caption, query, rows)
    }

    fn card_titled(caption: &str, query: &str, rows: Vec<(Id, AnyElement)>) -> Option<AnyElement> {
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .filter(|(id, _)| Self::shows(*id, query))
            .map(|(_, r)| r)
            .collect();
        (!rows.is_empty()).then(|| titled(caption, rows))
    }

    /// One line of the section list: its icon (an agent's logo), its name,
    /// and a dot when the agent is signed in.
    fn render_row(&self, s: Section, cx: &mut Context<Self>) -> AnyElement {
        let selected = s == self.section;
        let lead = match s.agent() {
            Some(agent) => agent.icon(14.),
            None => icon(s.icon(), 14.)
                .text_color(if selected {
                    theme::text()
                } else {
                    theme::text_subtle()
                })
                .into_any_element(),
        };
        div()
            .id(s.title())
            .role(gpui::Role::Tab)
            .aria_label(s.title())
            .aria_selected(selected)
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(NAV_ROW_H))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS))
            .ty(Type::Body)
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(theme::fill_selected()).text_color(theme::text())
            })
            .when(!selected, |d| {
                d.text_color(theme::text_muted())
                    .hover(|st| st.bg(theme::fill_hover()))
            })
            .child(lead)
            .child(div().flex_1().min_w_0().truncate().child(s.title()))
            .when(self.signed_in(s), |d| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(theme::success()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(s, cx)))
            .into_any_element()
    }

    /// Arakun's optional tabs, one switch each. On, the sidebar shows it.
    fn render_tabs(&self, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let key = reg::entry(Id::SidebarViews).key;
        let rows: Vec<(Id, AnyElement)> = crate::sidebar::View::OPTIONAL
            .iter()
            .copied()
            .map(|view| {
                let on = self.views_on.contains(&view);
                let row = toggle_row(
                    SharedString::from(format!("{key}-{}", view.id())),
                    view.label(),
                    view.blurb(),
                    on,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if on {
                        this.views_on.retain(|v| *v != view);
                    } else {
                        this.views_on.push(view);
                    }
                    cx.emit(SettingsEvent::SidebarView(view, !on));
                    cx.notify();
                }))
                .into_any_element();
                (Id::SidebarViews, row)
            })
            .collect();
        stack_cards(vec![Self::card(q, rows)])
    }

    /// Whether bots are in use, and how many there are.
    #[cfg(feature = "bots")]
    fn render_bots(&self, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let card = Self::card(q, vec![(Id::Bots, self.switch_row(Id::Bots, cx))]);
        let (all, off) = self.bots;
        let count = (all > 0 && crate::settings::bots()).then(|| {
            div()
                .px(crate::ui::sp(4.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(t!("settings-bots-count", count = all, off = off))
        });
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(stack_cards(vec![card]))
            .children(count)
            .into_any_element()
    }

    fn render_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.section;
        let head = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(crate::ui::sp(2.))
            .child(div().ty(ui::Type::Heading).child(s.title()))
            .child(
                div()
                    .ty(Type::Caption)
                    .line_height(px(16.))
                    .text_color(theme::text_subtle())
                    .child(s.description()),
            );
        // A page inside the keychain has its own title.
        let own_title = s == Section::Keychain
            && self
                .keychain
                .as_ref()
                .is_some_and(|k| k.read(cx).has_title());
        let q = self.query(cx);
        let new_sessions = s
            .agent()
            .and_then(|agent| self.default_model_card(agent, &q, cx));
        let body: AnyElement = match s {
            Section::General => {
                #[allow(unused_mut)]
                let mut island = vec![(Id::Island, self.island_row(cx))];
                #[cfg(windows)]
                island.extend([
                    (Id::IslandSize, self.island_size_row(cx)),
                    (Id::IslandPlace, self.island_place_row(cx)),
                    (
                        Id::IslandFullScreen,
                        self.switch_row(Id::IslandFullScreen, cx),
                    ),
                    (Id::IslandShrinks, self.switch_row(Id::IslandShrinks, cx)),
                    (Id::IslandStays, self.switch_row(Id::IslandStays, cx)),
                ]);
                #[cfg(feature = "coderlabs")]
                island.push((
                    Id::Island,
                    toggle_row("set-wake", "Oye Arakun", "The island listens for \"Oye Arakun\" to start a call, on this computer. Off, it doesn't use the microphone until you call it yourself.", crate::island_host::wake::enabled())
                    .on_click(cx.listener(|_, _, _, cx| {
                        crate::island_host::wake::set_enabled(!crate::island_host::wake::enabled());
                        cx.notify();
                    }))
                    .into_any_element(),
                ));
                let links = self.switch_row_hint(
                    Id::LinksInArakun,
                    if crate::browser::ENABLED {
                        reg::entry(Id::LinksInArakun).hint.get()
                    } else {
                        t!("settings-links-no-browser")
                    },
                    cx,
                );
                let open_images = {
                    use crate::settings::OpenImages;
                    let chosen = crate::image_viewer::setting();
                    let mut seg = ui::segmented();
                    for (i, choice) in OpenImages::ALL.into_iter().enumerate() {
                        seg = seg.child(
                            ui::segment(
                                (reg::entry(Id::OpenImages).key, i),
                                None,
                                choice.label(),
                                choice == chosen,
                            )
                            // action: none, a setting of this dialog.
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let saving = crate::image_viewer::set_setting(choice);
                                    this.watch_save(Id::OpenImages, saving, cx);
                                    cx.notify();
                                },
                            )),
                        );
                    }
                    self.with_save_error(Id::OpenImages, reg_stacked(Id::OpenImages, seg))
                };
                stack_cards(vec![
                    Self::card(&q, vec![(Id::Language, self.language_row(cx))]),
                    Self::card(&q, vec![(Id::Arcade, self.switch_row(Id::Arcade, cx))]),
                    Self::card(&q, island),
                    Self::card(
                        &q,
                        vec![(Id::Background, self.switch_row(Id::Background, cx))],
                    ),
                    Self::card(
                        &q,
                        vec![(Id::Notifications, self.switch_row(Id::Notifications, cx))],
                    ),
                    Self::card(
                        &q,
                        vec![
                            (Id::Memory, self.switch_row(Id::Memory, cx)),
                            (Id::AgentNotes, self.switch_row(Id::AgentNotes, cx)),
                            (Id::Recaps, self.switch_row(Id::Recaps, cx)),
                            (Id::SwarmAtOnce, self.swarm_limit_row(Id::SwarmAtOnce, cx)),
                            (Id::SwarmInAll, self.swarm_limit_row(Id::SwarmInAll, cx)),
                            (Id::Checkpoints, self.switch_row(Id::Checkpoints, cx)),
                        ],
                    ),
                    Self::card(&q, self.update_rows(cx)),
                    Self::card(&q, vec![(Id::LinksInArakun, links)]),
                    Self::card(&q, vec![(Id::OpenImages, open_images)]),
                ])
            }
            Section::Appearance => self.render_appearance(&q, cx),
            Section::Tabs => self.render_tabs(&q, cx),
            #[cfg(feature = "bots")]
            Section::Bots => self.render_bots(&q, cx),
            Section::Project => self.render_project(&q, cx),
            Section::Branches => {
                let current = self.namer.choice;
                let mut choices = ui::segmented();
                for (i, choice) in env_name::Choice::ALL.into_iter().enumerate() {
                    choices = choices.child(
                        ui::segment(
                            (reg::entry(Id::NameBranches).key, i),
                            None,
                            choice.label(),
                            choice == current,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.set_namer_choice(choice, cx)),
                        ),
                    );
                }
                let current_days = crate::cleanup::days().unwrap_or(0);
                let mut days = ui::segmented();
                for (i, d) in crate::cleanup::CHOICES.into_iter().enumerate() {
                    days = days.child(
                        ui::segment(
                            (reg::entry(Id::RemoveOldEnvironments).key, i),
                            None,
                            crate::cleanup::label(d),
                            d == current_days,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            crate::cleanup::set_days(d);
                            cx.notify();
                        })),
                    );
                }
                let current_output_days = build_output::days().unwrap_or(0);
                let mut output_days = ui::segmented();
                for (i, d) in build_output::CHOICES.into_iter().enumerate() {
                    output_days = output_days.child(
                        ui::segment(
                            (reg::entry(Id::FreeBuildOutput).key, i),
                            None,
                            crate::cleanup::label(d),
                            d == current_output_days,
                        )
                        // action: none, it picks a value in this row, which `open-setting` opens.
                        .on_click(cx.listener(move |_, _, _, cx| {
                            build_output::set_days(d);
                            cx.notify();
                        })),
                    );
                }
                let current_session_days = crate::cleanup::session_days().unwrap_or(0);
                let mut session_days = ui::segmented();
                for (i, d) in crate::cleanup::SESSION_CHOICES.into_iter().enumerate() {
                    session_days = session_days.child(
                        ui::segment(
                            (reg::entry(Id::RemoveArchivedSessions).key, i),
                            None,
                            crate::cleanup::session_label(d),
                            d == current_session_days,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            crate::cleanup::set_session_days(d);
                            cx.notify();
                        })),
                    );
                }
                let naming_model = row(
                    reg::entry(Id::NamingModel).label,
                    match self.namer.choice {
                        env_name::Choice::Claude => t!("settings-naming-hint-claude"),
                        env_name::Choice::Droid => t!("settings-naming-hint-droid"),
                        env_name::Choice::Session => t!("settings-naming-hint-session"),
                        env_name::Choice::Off => t!("settings-naming-hint-off"),
                    },
                    // Only an agent picked here takes a model of its own.
                    if self.namer.choice.agent().is_some() {
                        field(self.namer_input.clone(), 180.).into_any_element()
                    } else {
                        div().into_any_element()
                    },
                )
                .into_any_element();
                let mut after_merge = vec![
                    (
                        Id::ArchiveAfterMerge,
                        self.switch_row(Id::ArchiveAfterMerge, cx),
                    ),
                    (
                        Id::RemoveOldEnvironments,
                        reg_stacked(Id::RemoveOldEnvironments, days),
                    ),
                ];
                // Only the environment cleanup deletes branches.
                if current_days > 0 {
                    after_merge.push((
                        Id::DeleteMergedBranches,
                        self.switch_row(Id::DeleteMergedBranches, cx),
                    ));
                }
                after_merge.push((
                    Id::FreeBuildOutput,
                    reg_stacked(Id::FreeBuildOutput, output_days),
                ));
                let clean_up = ui::button(
                    reg::entry(Id::CleanUpNow).key,
                    t!("settings-row-clean-up-now-button"),
                    ButtonKind::Outline,
                    true,
                )
                .track_focus(&self.clean_up_focus)
                // action: none, the window runs `clean-up` for it.
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::CleanUp)));
                after_merge.push((Id::CleanUpNow, reg_row(Id::CleanUpNow, clean_up)));
                after_merge.push((
                    Id::RemoveArchivedSessions,
                    reg_stacked(Id::RemoveArchivedSessions, session_days),
                ));
                stack_cards(vec![
                    Self::card(
                        &q,
                        vec![
                            (Id::NameBranches, reg_stacked(Id::NameBranches, choices)),
                            (Id::NamingModel, naming_model),
                        ],
                    ),
                    Self::card(&q, after_merge),
                ])
            }
            Section::Privacy => {
                let mut sent = vec![
                    (Id::CrashReports, self.telemetry_row(true, cx)),
                    (Id::UsageCounts, self.telemetry_row(false, cx)),
                ];
                if let Some(e) = &self.telemetry_error {
                    sent.push((Id::CrashReports, error_line(e.clone())));
                }
                sent.push((Id::SentLog, self.sent_log_row(cx)));
                if let Some(events) = &self.sent_log {
                    sent.push((Id::SentLog, sent_log_list(events)));
                }
                sent.push((
                    Id::Feedback,
                    reg_row(
                        Id::Feedback,
                        ui::button(
                            reg::entry(Id::Feedback).key,
                            t!("settings-feedback-send"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::SendFeedback))),
                    ),
                ));
                stack_cards(vec![
                    Self::card(
                        &q,
                        vec![
                            (Id::HideSecrets, self.switch_row(Id::HideSecrets, cx)),
                            (Id::Redacted, self.switch_row(Id::Redacted, cx)),
                        ],
                    ),
                    Self::card(
                        &q,
                        vec![(Id::DrivePages, self.switch_row(Id::DrivePages, cx))],
                    ),
                    Self::card(&q, sent),
                ])
            }
            Section::Claude => {
                let signed_in = self.claude.is_some();
                let access = self.claude_access.as_ref();
                let mut rows = vec![
                    row(
                        match (&self.claude, access) {
                            (Some(p), _) => {
                                let label = p.plan_label();
                                if label.is_empty() {
                                    t!("settings-agent-signed-in")
                                } else {
                                    t!("settings-agent-signed-in-detail", detail = label)
                                }
                            }
                            (None, Some(a)) => a.label().into(),
                            (None, None) => t!("settings-agent-not-signed-in"),
                        },
                        match (signed_in, access) {
                            (true, _) => t!("settings-claude-signed-in-hint"),
                            (false, Some(_)) => t!("settings-claude-access-hint"),
                            (false, None) => t!("settings-claude-sign-in-hint"),
                        },
                        self.connections_link(AgentKind::Claude, cx),
                    )
                    .into_any_element(),
                ];
                if let (true, Some(a)) = (signed_in, access) {
                    rows.push(
                        row(
                            a.label(),
                            t!("settings-claude-access-instead"),
                            div().into_any_element(),
                        )
                        .into_any_element(),
                    );
                }
                if self.claude.is_some() {
                    rows.push(
                        row(
                            t!("settings-claude-plan-limits"),
                            t!("settings-claude-plan-limits-hint"),
                            ui::button(
                                "set-claude-usage",
                                t!("settings-agent-open-usage"),
                                ButtonKind::Outline,
                                true,
                            )
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenUsage)))
                            .into_any_element(),
                        )
                        .into_any_element(),
                    );
                }
                rows.push(no_sign_in_row(AgentKind::Claude));
                stack_cards(vec![
                    Some(titled(&t!("settings-agent-account"), rows)),
                    Self::card(
                        &q,
                        vec![(Id::IdleCompaction, self.switch_row(Id::IdleCompaction, cx))],
                    ),
                ])
            }
            Section::Codex => {
                let signed_in = self.codex.is_some();
                stack(vec![titled(
                    &t!("settings-agent-account"),
                    vec![
                        row(
                            self.codex_status(),
                            if signed_in {
                                t!("settings-codex-signed-in-hint")
                            } else if self.codex_env.is_some() {
                                t!("settings-codex-env-hint")
                            } else {
                                t!("settings-codex-sign-in-hint")
                            },
                            self.connections_link(AgentKind::Codex, cx),
                        )
                        .into_any_element(),
                        no_sign_in_row(AgentKind::Codex),
                    ],
                )])
            }
            Section::Devin => {
                let signed_in = self.devin;
                stack(vec![titled(
                    &t!("settings-agent-account"),
                    vec![
                        row(
                            self.devin_status(),
                            if signed_in {
                                t!("settings-devin-signed-in-hint")
                            } else if self.devin_env.is_some() {
                                t!("settings-devin-env-hint")
                            } else {
                                t!("settings-devin-sign-in-hint")
                            },
                            self.connections_link(AgentKind::Devin, cx),
                        )
                        .into_any_element(),
                        no_sign_in_row(AgentKind::Devin),
                    ],
                )])
            }
            Section::GrokBuild => {
                let signed_in = self.grok;
                stack(vec![titled(
                    &t!("settings-agent-account"),
                    vec![
                        row(
                            self.grok_status(),
                            if signed_in {
                                t!("settings-grok-build-signed-in-hint")
                            } else if self.grok_env.is_some() {
                                t!("settings-grok-build-env-hint")
                            } else {
                                t!("settings-grok-build-sign-in-hint")
                            },
                            self.connections_link(AgentKind::GrokBuild, cx),
                        )
                        .into_any_element(),
                        no_sign_in_row(AgentKind::GrokBuild),
                    ],
                )])
            }
            Section::Antigravity => stack(vec![titled(
                &t!("settings-agent-account"),
                vec![
                    row(
                        self.antigravity_status(),
                        if self.antigravity {
                            t!("settings-antigravity-signed-in-hint")
                        } else if self.antigravity_env.is_some() {
                            t!("settings-antigravity-env-hint")
                        } else {
                            t!("settings-antigravity-sign-in-hint")
                        },
                        self.connections_link(AgentKind::Antigravity, cx),
                    )
                    .into_any_element(),
                    no_sign_in_row(AgentKind::Antigravity),
                ],
            )]),
            Section::Droid => {
                let whole = Self::whole(Section::Droid, &q);
                let parts = vec![whole.then(|| {
                    titled(
                        "Factory",
                        vec![
                            row(
                                t!("settings-droid-plan-usage"),
                                if self.droid {
                                    t!("settings-droid-plan-usage-hint")
                                } else {
                                    t!("settings-droid-connect-hint")
                                },
                                ui::button(
                                    "set-droid-usage",
                                    t!("settings-agent-open-usage"),
                                    ButtonKind::Outline,
                                    true,
                                )
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenUsage)),
                                )
                                .into_any_element(),
                            )
                            .into_any_element(),
                            no_sign_in_row(AgentKind::Droid),
                        ],
                    )
                })];
                #[cfg(feature = "voice")]
                let parts: Vec<_> = parts.into_iter().chain(self.render_voice(&q, cx)).collect();
                stack_cards(parts)
            }
            Section::OpenCode => {
                let signed_in = !self.opencode.is_empty();
                let go = self.opencode.iter().any(|p| p == "opencode-go");
                stack(vec![titled(
                    &t!("settings-opencode-providers"),
                    vec![
                        row(
                            if go {
                                t!("settings-opencode-go-connected")
                            } else {
                                // l10n: a plan's name
                                SharedString::new_static("OpenCode Go")
                            },
                            t!("settings-opencode-go-hint"),
                            div()
                                .flex()
                                .gap(crate::ui::sp(6.))
                                .child(
                                    ui::button_with(
                                        "set-opencode-go-key",
                                        Some("link-square02"),
                                        t!("settings-opencode-get-key"),
                                        ButtonKind::Ghost,
                                        true,
                                    )
                                    .on_click(|_, _, cx| cx.open_url("https://opencode.ai/auth")),
                                )
                                .child(
                                    ui::button(
                                        "set-opencode-go",
                                        if go {
                                            t!("settings-opencode-replace-key")
                                        } else {
                                            t!("settings-opencode-connect")
                                        },
                                        ButtonKind::Outline,
                                        true,
                                    )
                                    .on_click(cx.listener(
                                        |_, _, _, cx| cx.emit(SettingsEvent::OpenCodeGoSignIn),
                                    )),
                                )
                                .into_any_element(),
                        )
                        .into_any_element(),
                        row(
                            if signed_in {
                                t!(
                                    "settings-opencode-signed-in",
                                    providers = self.opencode.join(", ")
                                )
                            } else {
                                t!("settings-agent-not-signed-in")
                            },
                            t!("settings-opencode-sign-in-hint"),
                            if signed_in {
                                // Another provider is OpenCode's own sign-in again.
                                ui::button(
                                    "set-opencode-in",
                                    t!("settings-opencode-add-provider"),
                                    ButtonKind::Outline,
                                    true,
                                )
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(SettingsEvent::account(
                                        AgentKind::OpenCode,
                                        AccountAction::SignIn,
                                    ))
                                }))
                                .into_any_element()
                            } else {
                                self.connections_link(AgentKind::OpenCode, cx)
                            },
                        )
                        .into_any_element(),
                        no_sign_in_row(AgentKind::OpenCode),
                    ],
                )])
            }
            Section::Account => self.render_account(&q, cx),
            Section::Connections => match &self.connections {
                Some(page) => gpui::AnyView::from(page.clone()).into_any_element(),
                None => div().into_any_element(),
            },
            Section::Keychain => match &self.keychain {
                Some(page) => gpui::AnyView::from(page.clone()).into_any_element(),
                None => div().into_any_element(),
            },
            Section::GitHub => self.render_github(cx),
            Section::Linear => match &self.linear {
                // The view scrolls on its own; the pane gives it room.
                Some(view) => div()
                    .h(px(640.))
                    .child(gpui::AnyView::from(view.clone()))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            #[cfg(feature = "coderlabs")]
            Section::CoderSpace => {
                let signed_in = self.coderspace.is_some();
                let mut rows = vec![
                    row(
                        match &self.coderspace {
                            Some(who) => format!("Signed in as {who}"),
                            None => "Not signed in".to_string(),
                        },
                        if signed_in {
                            "Your pending tasks live in the Tasks tab."
                        } else {
                            "Sign in with your email from the Tasks tab to see your pending tasks."
                        },
                        ui::button("set-cs-tasks", "Open Tasks", ButtonKind::Outline, true)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenTasks)))
                            .into_any_element(),
                    )
                    .into_any_element(),
                ];
                if signed_in {
                    rows.push(
                        row(
                            "Sign out",
                            "Arakun forgets the CoderSpace session on this machine.",
                            ui::button("set-cs-disconnect", "Sign out", ButtonKind::Danger, true)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.coderspace = None;
                                    cx.emit(SettingsEvent::DisconnectCoderSpace);
                                    cx.notify();
                                }))
                                .into_any_element(),
                        )
                        .into_any_element(),
                    );
                }
                group(rows)
            }
            Section::Shortcuts => self.render_shortcuts(cx),
        };
        div()
            .id("settings-pane")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.pane_scroll)
            .px(crate::ui::sp(24.))
            .pt(crate::ui::sp(16.))
            .pb(crate::ui::sp(24.))
            .child(crate::subnav::page(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(24.))
                    .children((!own_title).then_some(head))
                    .child(body)
                    .children(new_sessions),
                "settings",
                format!("{s:?}"),
                Section::ALL.iter().position(|x| *x == s).unwrap_or(0),
                crate::subnav::Run::Down,
            ))
            .into_any_element()
    }

    /// What an agent's new sessions start on: the model the user set, with
    /// the list to choose it from under the row while it is open.
    fn default_model_card(
        &self,
        agent: AgentKind,
        q: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use crate::agent::Setting;
        use crate::model_default;
        let id = Id::DefaultModel(agent);
        let e = reg::entry(id);
        let default = crate::settings::model_default(agent);
        let mut picks = Vec::new();
        if let Some(d) = &default {
            model_default::fill(&mut picks, d);
        }
        let models = model_default::choices(agent, &picks, Setting::Model)
            .map(|(_, options)| options)
            .unwrap_or_default();
        let hint = match &default {
            None => e.hint.get(),
            Some(d) => {
                let model = crate::agent::acp_label(Setting::Model, &d.model, &models);
                if !model_default::offered(agent, &d.model) {
                    t!(
                        "settings-default-model-gone",
                        agent = agent.label(),
                        model = model
                    )
                } else if let Some(r) = &d.reasoning {
                    t!(
                        "settings-default-model-set-reasoning",
                        model = model,
                        reasoning = crate::agent::effort_name(r)
                    )
                } else {
                    t!("settings-default-model-set", model = model)
                }
            }
        };
        let open = self.choosing_default == Some(agent);
        let label = if open {
            t!("settings-default-model-done")
        } else if default.is_some() {
            t!("settings-default-model-change")
        } else {
            t!("settings-default-model-choose")
        };
        let control = div()
            .flex()
            .gap(crate::ui::sp(6.))
            .child(
                ui::button((e.key, 0usize), label, ButtonKind::Outline, true)
                    // action: none, a setting of this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choosing_default = (!open).then_some(agent);
                        cx.notify();
                    })),
            )
            .when(default.is_some(), |d| {
                d.child(
                    ui::button(
                        (e.key, 1usize),
                        t!("settings-default-model-clear"),
                        ButtonKind::Ghost,
                        true,
                    )
                    // action: none, a setting of this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choosing_default = None;
                        this.set_default_model(agent, None, cx);
                    })),
                )
            });
        let line = row(e.label, hint, control.into_any_element());
        let body = div().flex().flex_col().child(line).when(open, |d| {
            d.child(self.default_model_choices(agent, default, picks, models, cx))
        });
        Self::card(
            q,
            vec![(id, self.with_save_error(id, body.into_any_element()))],
        )
    }

    /// The models to choose a default from, and the reasoning levels of the
    /// one chosen.
    fn default_model_choices(
        &self,
        agent: AgentKind,
        default: Option<crate::settings::ModelDefault>,
        picks: crate::model_default::Picks,
        models: Vec<crate::agent::SettingOption>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::agent::Setting;
        use crate::settings::ModelDefault;
        let key = reg::entry(Id::DefaultModel(agent)).key;
        let pane = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(6.))
            .pb(crate::ui::sp(12.));
        let note = |text: SharedString| {
            div()
                .px(crate::ui::sp(8.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(text)
        };
        if models.is_empty() {
            return pane.child(note(t!("menu-model-empty", agent = agent.label())));
        }
        let chosen = default.as_ref().map(|d| d.model.clone());
        let rows: Vec<_> = models
            .into_iter()
            .filter(|o| o.disabled.is_none())
            .enumerate()
            .map(|(i, o)| {
                let on = chosen.as_ref() == Some(&o.id);
                let model = o.id.clone();
                // Claude's "Default (recommended)" says which model it is.
                let detail = (o.id == "default").then_some(o.description).flatten();
                ui::choice_row(
                    (SharedString::from(format!("{key}-model")), i),
                    o.name.clone(),
                    on,
                )
                .child(div().flex_1().min_w_0().truncate().child(o.name))
                .when_some(detail, |d, text| {
                    d.aria_description(text.clone()).child(note(text.into()))
                })
                // action: none, a setting of this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        let model = model.clone();
                        let reasoning = None;
                        this.set_default_model(agent, Some(ModelDefault { model, reasoning }), cx);
                    }
                }))
            })
            .collect();
        let list = div()
            .id((key, 2usize))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(2.))
            .max_h(px(280.))
            .overflow_y_scroll()
            .children(rows);
        let Some(default) = default else {
            return pane.child(list);
        };
        let levels = crate::model_default::choices(agent, &picks, Setting::Effort)
            .map(|(_, options)| options)
            .unwrap_or_default();
        if levels.len() < 2 {
            return pane.child(list);
        }
        let mut seg = ui::segmented();
        let auto = (None, t!("settings-default-model-reasoning-auto"));
        let levels = levels
            .into_iter()
            .filter(|o| o.disabled.is_none() && o.id != "default")
            .map(|o| (Some(o.id), o.name.into()));
        for (i, (level, name)) in std::iter::once(auto).chain(levels).enumerate() {
            let on = default.reasoning.as_deref().filter(|r| *r != "default") == level.as_deref();
            let model = default.model.clone();
            seg = seg.child(
                ui::segment(
                    (SharedString::from(format!("{key}-level")), i),
                    None,
                    name,
                    on,
                )
                // action: none, a setting of this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (model, reasoning) = (model.clone(), level.clone());
                    this.set_default_model(agent, Some(ModelDefault { model, reasoning }), cx);
                })),
            );
        }
        pane.child(list).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(8.))
                .ty(Type::Body)
                .child(t!("menu-model-reasoning"))
                .child(seg),
        )
    }

    fn set_default_model(
        &mut self,
        agent: AgentKind,
        default: Option<crate::settings::ModelDefault>,
        cx: &mut Context<Self>,
    ) {
        let id = Id::DefaultModel(agent);
        let saving = crate::settings::set_model_default(agent, default);
        self.watch_save(id, saving, cx);
        cx.emit(SettingsEvent::Switched(id));
        cx.notify();
    }

    /// The Account section: who is signed in, and the ways the account signs
    /// in. The sign-in lives in the Profile dialog; this row is how Settings,
    /// and its search, still get there.
    fn render_account(&self, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let teams = self.teams.read(cx);
        let hint = match teams.me() {
            Some(m) if teams.signed_in() => t!(
                "settings-account-signed-in-as",
                name = crate::arakun_teams::account_name(&m.login).to_string()
            ),
            _ if teams.signed_in() => t!("settings-account-signed-in"),
            _ => t!("settings-account-not-signed-in"),
        };
        let signed_in = teams.signed_in();
        let mut parts = vec![titled(
            &t!("settings-account-arakun"),
            vec![
                row(
                    t!("settings-account-profile"),
                    hint,
                    ui::button(
                        "set-profile",
                        t!("settings-account-open-profile"),
                        ButtonKind::Outline,
                        true,
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenProfile)))
                    .into_any_element(),
                )
                .into_any_element(),
            ],
        )];
        if signed_in {
            parts.push(self.methods.clone().into_any_element());
        }
        let (button, hint) = if self.pilot {
            (
                t!("settings-account-pilot-change"),
                t!("settings-account-pilot-connected-hint"),
            )
        } else {
            (
                t!("settings-account-pilot-connect"),
                t!("settings-account-pilot-hint"),
            )
        };
        let e = reg::entry(Id::Pilot);
        let pilot = row(
            e.label,
            hint,
            ui::button(e.key, button, ButtonKind::Outline, true)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenPilot)))
                .into_any_element(),
        )
        .into_any_element();
        parts.extend(Self::card(q, vec![(Id::Pilot, pilot)]));
        stack(parts)
    }

    /// The Updates card: the automatic switch, and the version with what
    /// the last check found.
    fn update_rows(&self, cx: &mut Context<Self>) -> Vec<(Id, AnyElement)> {
        use crate::update::{self, Metered, Status};
        let version = format!("Arakun {}", env!("ARAKUN_VERSION"));
        if !update::release_build() {
            return vec![(
                Id::Version,
                row(
                    version,
                    t!("settings-update-from-source"),
                    div().into_any_element(),
                )
                .into_any_element(),
            )];
        }
        let auto = self.switch_row(Id::AutoUpdate, cx);
        let nightly = self.nightly_row(cx);
        let status = update::status();
        let busy = matches!(status, Status::Checking | Status::Downloading(_));
        // Its size is in the status, so this click agrees to the download.
        let held = matches!(status, Status::Held(..));
        let action = match &status {
            // Only Linux and macOS can start Arakun again by themselves.
            Status::Ready(tag) if cfg!(unix) && update::will_install(tag) => ui::button(
                "set-update-restart",
                t!("settings-update-restart"),
                ButtonKind::Outline,
                true,
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::RestartToUpdate))),
            _ => ui::button(
                reg::entry(Id::Version).key,
                if held {
                    t!("settings-update-download")
                } else {
                    t!("settings-update-check")
                },
                ButtonKind::Outline,
                !busy,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                if busy {
                    return;
                }
                update::set_status(Status::Checking);
                cx.spawn(async move |this, cx| {
                    let on_metered = if held { Metered::Agreed } else { Metered::Ask };
                    cx.background_spawn(crate::guard::task(
                        async move { update::check(on_metered) },
                    ))
                    .await
                    .ok();
                    this.update(cx, |_, cx| cx.notify()).ok();
                })
                .detach();
                cx.notify();
            })),
        };
        let current = row(version, status.text(), action.into_any_element()).into_any_element();
        vec![
            (Id::AutoUpdate, auto),
            (Id::Nightly, nightly),
            (Id::Version, current),
        ]
    }

    /// The nightly channel: a switch that shows what nightlies risk, and asks
    /// again, before it takes them.
    fn nightly_row(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::update::{self, Channel};
        let on = update::channel() == Channel::Nightly;
        let hint = if on {
            t!("settings-update-nightly-on-hint")
        } else {
            t!("settings-update-nightly-off-hint")
        };
        // Off the UI thread: the write waits while another Arakun installs
        // an update (update::channel_lock).
        let set = |to: Channel, cx: &mut Context<Self>| {
            cx.spawn(async move |this, cx| {
                let saved = cx
                    .background_spawn(crate::guard::task(async move { update::set_channel(to) }))
                    .await;
                if let Err(e) = &saved {
                    eprintln!("arakun: the update channel will not last past a restart: {e}");
                }
                this.update(cx, |this, cx| {
                    this.save_error = saved.err().map(|e| {
                        let why = t!("settings-update-nightly-not-saved", error = e.to_string());
                        (Id::Nightly, why)
                    });
                    cx.notify();
                })
                .ok();
            })
            .detach();
        };
        let e = reg::entry(Id::Nightly);
        let switch_row =
            toggle_row(e.key, e.label, hint, on).on_click(cx.listener(move |this, _, _, cx| {
                if on {
                    set(Channel::Stable, cx);
                } else {
                    this.confirm_nightly = !this.confirm_nightly;
                    cx.notify();
                }
            }));
        if on || !self.confirm_nightly {
            return self.with_save_error(Id::Nightly, switch_row.into_any_element());
        }
        let warning = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(10.))
            .mx(crate::ui::sp(14.))
            .mb(crate::ui::sp(12.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::warn())
            .child(
                div()
                    .ty(Type::Label)
                    .text_color(theme::warn())
                    .font_weight(FontWeight::MEDIUM)
                    .child(t!("settings-update-nightly-warning-title")),
            )
            .child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_muted())
                    .child(t!("settings-update-nightly-warning")),
            )
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(8.))
                    .child(
                        ui::button(
                            "set-nightly-yes",
                            t!("settings-update-nightly-confirm"),
                            ButtonKind::Danger,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm_nightly = false;
                            set(Channel::Nightly, cx);
                        })),
                    )
                    .child(
                        ui::button(
                            "set-nightly-no",
                            t!("settings-update-nightly-cancel"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_nightly = false;
                            cx.notify();
                        })),
                    ),
            );
        let shown = div()
            .flex()
            .flex_col()
            .child(switch_row)
            .child(warning)
            .into_any_element();
        self.with_save_error(Id::Nightly, shown)
    }

    /// Puts `id` in use across the app and remembers it.
    /// The Crash reports (`crashes`) or Usage counts switch. It shows what is
    /// sent; when an environment variable decides that, it says which and
    /// does not change.
    /// "What Arakun sent", with Show to list it under the row.
    fn sent_log_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.sent_log.is_some();
        let label = if open {
            t!("settings-sent-log-hide")
        } else {
            t!("settings-sent-log-show")
        };
        reg_row(
            Id::SentLog,
            // action: none, shows or hides a list in this dialog.
            ui::button(
                reg::entry(Id::SentLog).key,
                label,
                ButtonKind::Outline,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sent_log(cx))),
        )
    }

    fn toggle_sent_log(&mut self, cx: &mut Context<Self>) {
        if self.sent_log.take().is_some() {
            cx.notify();
            return;
        }
        // Up to 256 KB to read and parse: off the UI thread.
        let read = cx.background_spawn(crate::guard::task(async {
            crate::telemetry::sent_events_here(SENT_SHOWN)
        }));
        cx.spawn(async move |this, cx| {
            let events = read.await;
            let _ = this.update(cx, |this, cx| {
                this.sent_log = Some(events);
                cx.notify();
            });
        })
        .detach();
    }

    fn telemetry_row(&self, crashes: bool, cx: &mut Context<Self>) -> AnyElement {
        use crate::telemetry::{self, Consent};
        let saved = telemetry::consent().unwrap_or_default();
        let locked = telemetry::env_override();
        let shown = if locked.is_some() {
            telemetry::effective()
        } else {
            saved
        };
        let (e, on) = if crashes {
            (reg::entry(Id::CrashReports), shown.crashes)
        } else {
            (reg::entry(Id::UsageCounts), shown.usage)
        };
        let (title, hint) = (e.label, e.hint);
        let hint: SharedString = match locked {
            Some(var) => t!("settings-set-by-env", hint = hint.to_string(), var = var),
            None => hint.into(),
        };
        row(title, hint.clone(), switch(on).into_any_element())
            .id(e.key)
            .map(|d| ui::as_switch(d, title, on))
            .aria_description(hint)
            .when(locked.is_none(), |d| d.cursor_pointer())
            .on_click(cx.listener(move |this, _, _, cx| {
                if locked.is_some() {
                    return;
                }
                let choice = if crashes {
                    Consent {
                        crashes: !saved.crashes,
                        ..saved
                    }
                } else {
                    Consent {
                        usage: !saved.usage,
                        ..saved
                    }
                };
                this.telemetry_error = telemetry::set_consent(choice).err().map(Into::into);
                cx.notify();
            }))
            .into_any_element()
    }

    /// What Colors and Shape are set to, and the way to the Customize panel
    /// where they are changed: there the app stays in view, not under a dialog.
    /// Settings › GitHub: which organizations and repositories show, and
    /// Mark all read.
    fn render_github(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(github) = self.github.clone() else {
            return div().into_any_element();
        };
        let (owners, repos, focus, unread) = {
            let g = github.read(cx);
            let (owners, repos) = g.scopes();
            (owners, repos, g.focus().to_vec(), g.unread_in_focus())
        };
        let shown =
            |name: &str| focus.is_empty() || focus.iter().any(|f| f.eq_ignore_ascii_case(name));
        let mut rows: Vec<AnyElement> = Vec::new();
        let gh = github.clone();
        rows.push(
            toggle_row(
                "gh-focus-all",
                t!("settings-github-focus-all"),
                "",
                focus.is_empty(),
            )
            // action: none, a setting of this dialog.
            .on_click(cx.listener(move |_, _, _, cx| {
                gh.update(cx, |g, cx| g.toggle_focus(None, cx));
                cx.notify();
            }))
            .into_any_element(),
        );
        for (i, (name, n)) in owners.iter().chain(repos.iter()).enumerate() {
            let (gh, entry) = (github.clone(), name.clone());
            rows.push(
                toggle_row(
                    ("gh-focus", i),
                    name.clone(),
                    n.to_string(),
                    shown(name) && !focus.is_empty(),
                )
                // action: none, a setting of this dialog.
                .on_click(cx.listener(move |_, _, _, cx| {
                    gh.update(cx, |g, cx| g.toggle_focus(Some(&entry), cx));
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        if owners.is_empty() && repos.is_empty() {
            rows.push(
                row(
                    t!("settings-github-focus-empty"),
                    "",
                    div().into_any_element(),
                )
                .into_any_element(),
            );
        }
        let n = unread.len();
        let confirm = self.confirm_mark_all;
        let mark = ui::button(
            "gh-mark-all",
            if confirm {
                t!("settings-github-mark-all-confirm", count = n)
            } else {
                t!("settings-github-mark-all")
            },
            if confirm {
                ui::ButtonKind::Danger
            } else {
                ui::ButtonKind::Outline
            },
            n > 0,
        )
        // action: none, a setting of this dialog.
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.confirm_mark_all {
                this.confirm_mark_all = true;
            } else {
                this.confirm_mark_all = false;
                let ids = unread.clone();
                github.update(cx, |g, cx| g.mark_all_read(ids, cx));
            }
            cx.notify();
        }));
        stack(vec![
            titled(&t!("settings-github-focus-title"), rows),
            titled(
                "",
                vec![
                    row(t!("settings-github-mark-all"), "", mark.into_any_element())
                        .into_any_element(),
                ],
            ),
        ])
    }

    fn render_appearance(&self, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let value = |text: String| {
            div()
                .flex_none()
                .max_w(px(360.))
                .truncate()
                .ty(Type::Label)
                .text_color(theme::text())
                .child(text)
                .into_any_element()
        };
        let open = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(12.))
            .child(
                ui::button_with(
                    "set-customize",
                    Some("paint-board"),
                    t!("settings-appearance-open-customize"),
                    ButtonKind::Primary,
                    true,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::OpenCustomize))),
            )
            .child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!("settings-appearance-customize-hint")),
            )
            .into_any_element();
        let zoom = {
            let pct = crate::ui_zoom::pct();
            let step = |id: &'static str, icon: &'static str, label: SharedString, steps: i32| {
                let to = crate::ui_zoom::next(pct, steps);
                ui::icon_button(id, icon, 13., label)
                    .when(to != pct, |b| {
                        b.on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::Zoom(to));
                            cx.notify();
                        }))
                    })
                    .when(to == pct, |b| b.opacity(0.4))
            };
            reg_row(
                Id::Zoom,
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .child(step(
                        "set-zoom-out",
                        "minus-sign",
                        crate::t!("settings-zoom-out"),
                        -1,
                    ))
                    .child(
                        div()
                            .w(px(44.))
                            .text_center()
                            .ty(Type::Label)
                            .child(format!("{pct}%")),
                    )
                    .child(step(
                        "set-zoom-in",
                        "add01",
                        crate::t!("settings-zoom-in"),
                        1,
                    ))
                    .child(
                        ui::button(
                            "set-zoom-reset",
                            crate::t!("settings-zoom-reset"),
                            ButtonKind::Ghost,
                            pct != 100,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if pct != 100 {
                                cx.emit(SettingsEvent::Zoom(100));
                                cx.notify();
                            }
                        })),
                    ),
            )
        };
        let motion = {
            use crate::ui::motion::{self, Reduce};
            let chosen = motion::choice();
            let mut seg = ui::segmented();
            for r in Reduce::ALL {
                seg = seg.child(
                    ui::segment(
                        ("set-reduce-motion", r as usize),
                        None,
                        r.label(),
                        r == chosen,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::ReduceMotion(r));
                        cx.notify();
                    })),
                );
            }
            reg_row(Id::ReduceMotion, seg)
        };
        // The panel shows these; here they are only what they are set to.
        let summary = |id: Id, text: String| {
            (
                id,
                row(reg::entry(id).label, "", value(text)).into_any_element(),
            )
        };
        let look = Self::card(
            q,
            vec![
                summary(Id::Colors, self.look.colors.clone()),
                summary(Id::Shape, self.look.shape.clone()),
                summary(Id::SidebarLook, self.look.sidebar.clone()),
            ],
        );
        let has_look = look.is_some();
        stack_cards(vec![
            self.render_tabs_and_sessions(q, cx),
            look,
            has_look.then_some(open),
            Self::card(q, vec![(Id::Zoom, zoom), (Id::ReduceMotion, motion)]),
        ])
    }

    /// Tabs and sessions: three presets on top, then the options they set.
    fn render_tabs_and_sessions(&self, q: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::tab_layout::{
            BarShows, LongTitles, Opt, Preset, Quiet, SessionsIn, Sort, StateMark, TabLayout,
        };
        let layout = crate::tab_layout::current();
        // What the options come to: profiles always group by project.
        let shown = if self.look.profiles {
            layout.in_profiles()
        } else {
            layout
        };
        let chosen = layout.preset();
        let tiles = div()
            .id(reg::entry(Id::TabsPreset).key)
            .role(gpui::Role::RadioGroup)
            .aria_label(t!("settings-tabs-preset-label"))
            .flex()
            .gap(crate::ui::sp(12.))
            .children(
                Preset::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| preset_tile(i, p, chosen == Some(p), cx)),
            );
        let note = match chosen {
            Some(p) => t!("settings-tabs-set-by", preset = p.label().to_string()),
            None => t!("settings-tabs-arranged"),
        };
        // A segmented control for one option; off when the other options
        // make it mean nothing.
        let seg = |id: &'static str,
                   on: bool,
                   choices: Vec<(SharedString, bool, bool, TabLayout)>,
                   cx: &mut Context<Self>| {
            let mut s = ui::segmented();
            for (i, (label, picked, allowed, next)) in choices.into_iter().enumerate() {
                let live = on && allowed;
                s = s.child(
                    ui::segment((id, i), None, label, picked)
                        .when(!live, |d| d.opacity(0.4))
                        .when(live, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                // The window widens a sidebar too narrow for the tree.
                                if next.tree() && !layout.tree() {
                                    this.rail_w = this.rail_w.max(crate::tab_layout::SIDEBAR_W);
                                }
                                cx.emit(SettingsEvent::TabLayout(next, None));
                                cx.notify();
                            }))
                        }),
                );
            }
            s.into_any_element()
        };
        let with = |f: &dyn Fn(&mut TabLayout)| layout.with(f);
        let sessions_in = seg(
            "tabs-sessions-in",
            true,
            [
                (t!("settings-tabs-sessions-sidebar"), SessionsIn::Sidebar),
                (t!("settings-tabs-sessions-title-bar"), SessionsIn::TitleBar),
                (t!("settings-tabs-sessions-both"), SessionsIn::Both),
            ]
            .into_iter()
            .map(|(l, v)| {
                (
                    l,
                    layout.sessions_in == v,
                    true,
                    with(&|t| t.sessions_in = v),
                )
            })
            .collect(),
            cx,
        );
        let bar_shows = seg(
            "tabs-bar-shows",
            true,
            [
                (t!("settings-tabs-bar-pinned"), BarShows::Pinned),
                (t!("settings-tabs-bar-project"), BarShows::Project),
                (t!("settings-tabs-bar-all-open"), BarShows::AllOpen),
            ]
            .into_iter()
            .map(|(l, v)| {
                (
                    l,
                    layout.bar_shows == v,
                    layout.allows_bar(v),
                    with(&|t| t.bar_shows = v),
                )
            })
            .collect(),
            cx,
        );
        let state = seg(
            "tabs-state",
            true,
            [
                (t!("settings-tabs-state-icon"), StateMark::Icon),
                (t!("settings-tabs-state-dot"), StateMark::Dot),
                (t!("settings-tabs-state-word"), StateMark::Word),
            ]
            .into_iter()
            .map(|(l, v)| (l, layout.state == v, true, with(&|t| t.state = v)))
            .collect(),
            cx,
        );
        let quiet = seg(
            "tabs-quiet",
            shown.applies(Opt::Quiet),
            [
                (t!("settings-tabs-quiet-open"), Quiet::Open),
                (t!("settings-tabs-quiet-folded"), Quiet::Folded),
                (t!("settings-tabs-quiet-hidden"), Quiet::Hidden),
            ]
            .into_iter()
            .map(|(l, v)| (l, layout.quiet == v, true, with(&|t| t.quiet = v)))
            .collect(),
            cx,
        );
        let titles = seg(
            "tabs-titles",
            layout.applies(Opt::Titles),
            [
                (t!("settings-tabs-titles-cut"), LongTitles::Cut),
                (t!("settings-tabs-titles-two-lines"), LongTitles::TwoLines),
            ]
            .into_iter()
            .map(|(l, v)| (l, layout.titles == v, true, with(&|t| t.titles = v)))
            .collect(),
            cx,
        );
        let sort = seg(
            "tabs-sort",
            layout.applies(Opt::Sort),
            Sort::ALL
                .into_iter()
                .map(|v| (v.label(), layout.sort == v, true, with(&|t| t.sort = v)))
                .collect(),
            cx,
        );
        let group_on = layout.applies(Opt::Group) && !self.look.profiles;
        let grouped = with(&|t| t.group = !layout.group);
        let group_switch = div()
            .id("tabs-group")
            .map(crate::ui::focusable)
            .role(gpui::Role::Switch)
            .aria_label(reg::entry(Id::GroupByProject).label)
            .aria_toggled(crate::ui::toggled(shown.group))
            .child(ui::switch(shown.group))
            .when(!group_on, |d| d.opacity(0.4))
            .when(group_on, |d| {
                d.cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SettingsEvent::TabLayout(grouped, None));
                    cx.notify();
                }))
            })
            .into_any_element();
        let width = {
            const MIN: f32 = 160.;
            const MAX: f32 = 320.;
            let w = self.rail_w.clamp(MIN, MAX);
            let this = cx.entity();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(crate::ui::sp(12.))
                .child(div().w(px(200.)).child(ui::slider(
                    reg::entry(Id::SidebarWidth).key,
                    (w - MIN) / (MAX - MIN),
                    ui::blend_track(theme::fill_selected(), theme::text_faint()),
                    theme::text(),
                    move |t, _, cx| {
                        let w = (MIN + t.clamp(0., 1.) * (MAX - MIN)).round();
                        this.update(cx, |d, cx| {
                            if d.rail_w != w {
                                d.rail_w = w;
                                cx.emit(SettingsEvent::SidebarWidth(w));
                                cx.notify();
                            }
                        });
                    },
                )))
                .child(
                    div()
                        .w(px(32.))
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(format!("{w:.0}")),
                )
                .into_any_element()
        };
        let agent_sessions = {
            use crate::settings::AgentSessions;
            let chosen = crate::settings::read(|s| s.general.agent_sessions);
            let mut seg = ui::segmented();
            for (i, choice) in AgentSessions::ALL.into_iter().enumerate() {
                seg = seg.child(
                    ui::segment(
                        (reg::entry(Id::AgentSessions).key, i),
                        None,
                        choice.label(),
                        choice == chosen,
                    )
                    // action: none, a setting of this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let saving = crate::settings::change(|s| s.general.agent_sessions = choice);
                        this.watch_save(Id::AgentSessions, saving, cx);
                        cx.notify();
                    })),
                );
            }
            seg.into_any_element()
        };
        let dim = |on: bool, r: gpui::Div| r.when(!on, |d| d.opacity(0.6)).into_any_element();
        let opt = |id: Id, control: AnyElement| {
            let e = reg::entry(id);
            row(e.label, e.hint, control)
        };
        let options: Vec<AnyElement> = [
            (
                Id::SessionsIn,
                opt(Id::SessionsIn, sessions_in).into_any_element(),
            ),
            (
                Id::BarShows,
                opt(Id::BarShows, bar_shows).into_any_element(),
            ),
            (Id::StateMark, opt(Id::StateMark, state).into_any_element()),
            (
                Id::GroupByProject,
                dim(group_on, opt(Id::GroupByProject, group_switch)),
            ),
            (
                Id::SortSessions,
                dim(layout.applies(Opt::Sort), opt(Id::SortSessions, sort)),
            ),
            (
                Id::QuietProjects,
                dim(shown.applies(Opt::Quiet), opt(Id::QuietProjects, quiet)),
            ),
            (
                Id::LongTitles,
                dim(layout.applies(Opt::Titles), opt(Id::LongTitles, titles)),
            ),
            (
                Id::SidebarWidth,
                opt(Id::SidebarWidth, width).into_any_element(),
            ),
        ]
        .into_iter()
        .filter(|(id, _)| Self::shows(*id, q))
        .map(|(_, r)| r)
        .collect();
        // Not a preset's: under their own card, apart from what one sets.
        let mut own = Vec::new();
        if Self::shows(Id::AgentSessions, q) {
            own.push(self.with_save_error(
                Id::AgentSessions,
                opt(Id::AgentSessions, agent_sessions).into_any_element(),
            ));
        }
        if Self::shows(Id::Headlines, q) {
            own.push(self.switch_row(Id::Headlines, cx));
        }
        if Self::shows(Id::SessionsButton, q) {
            own.push(self.switch_row(Id::SessionsButton, cx));
        }
        if Self::shows(Id::TabEnvironments, q) {
            own.push(self.switch_row(Id::TabEnvironments, cx));
        }
        let presets = Self::shows(Id::TabsPreset, q);
        if !presets && options.is_empty() && own.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .child(ui::overline(&reg::entry(Id::TabsPreset).card.get()).px(crate::ui::sp(4.)))
                .when(presets, |d| {
                    d.child(
                        div()
                            .px(crate::ui::sp(4.))
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(reg::entry(Id::TabsPreset).hint.get()),
                    )
                    .child(tiles)
                })
                .when(!options.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .px(crate::ui::sp(4.))
                            .pt(crate::ui::sp(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .child(ui::overline(&t!("settings-tabs-options"))),
                            )
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_faint())
                                    .child(note),
                            ),
                    )
                    .child(group(options))
                })
                .when(!own.is_empty(), |d| {
                    d.child(div().pt(crate::ui::sp(8.)).child(group(own)))
                })
                .into_any_element(),
        )
    }

    /// A Sandbox agents switch for each server the project has folders on.
    /// One that isn't connected can't be told, so its switch only shows.
    fn server_sandboxes(
        &self,
        project: &ProjectSettings,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        project
            .servers
            .iter()
            .map(|s| {
                let title = t!(
                    "settings-project-server-sandbox",
                    server = s.machine.as_ref()
                );
                if !s.connected {
                    let hint = t!(
                        "settings-project-server-sandbox-offline",
                        server = s.machine.as_ref()
                    );
                    return row(title, hint, switch(s.on).into_any_element())
                        .opacity(0.4)
                        .into_any_element();
                }
                let hint = t!(
                    "settings-project-server-sandbox-hint",
                    server = s.machine.as_ref()
                );
                let server = s.server.clone();
                toggle_row(
                    SharedString::from(format!("server-sandbox-{}", s.server)),
                    title,
                    hint,
                    s.on,
                )
                // action: none, a setting of this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(s) = this
                        .project
                        .as_mut()
                        .and_then(|p| p.servers.iter_mut().find(|s| s.server == server))
                    else {
                        return;
                    };
                    s.on = !s.on;
                    cx.emit(SettingsEvent::ServerSandbox {
                        server: s.server.clone(),
                        places: s.places.clone(),
                        on: s.on,
                    });
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect()
    }

    /// The folder of the project this dialog shows, if any.
    pub fn project_path(&self) -> Option<&std::path::Path> {
        self.project.as_ref().map(|p| p.path.as_path())
    }

    /// The open project's servers as they now are: a server's answer, or one
    /// that connected or went.
    pub fn set_servers(&mut self, servers: Vec<ServerSandbox>, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.project
            && p.servers != servers
        {
            p.servers = servers;
            cx.notify();
        }
    }

    /// The open project's setup script, check and base branch, saved as they are typed.
    fn render_project(&self, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(project) = &self.project else {
            return group(vec![
                row(
                    t!("settings-project-none"),
                    t!("settings-project-none-hint"),
                    div().into_any_element(),
                )
                .into_any_element(),
            ]);
        };
        if project.remote {
            let mut rows = vec![
                row(
                    t!("settings-project-remote"),
                    t!("settings-project-remote-hint"),
                    div().into_any_element(),
                )
                .into_any_element(),
            ];
            rows.extend(self.server_sandboxes(project, cx));
            return stack(vec![titled(&project.name, rows)]);
        }
        let sandbox = if cfg!(windows) {
            // Windows has no sandbox to put them in.
            row(
                reg::entry(Id::Sandbox).label,
                t!("settings-project-sandbox-windows"),
                div().into_any_element(),
            )
            .into_any_element()
        } else {
            let e = reg::entry(Id::Sandbox);
            toggle_row(
                e.key,
                e.label,
                if cfg!(target_os = "macos") {
                    t!("settings-project-sandbox-macos")
                } else {
                    t!("settings-project-sandbox-linux")
                },
                project.sandbox,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                let Some(p) = this.project.as_mut().filter(|p| !p.remote) else {
                    return;
                };
                p.sandbox = !p.sandbox;
                cx.emit(SettingsEvent::ProjectSandbox {
                    project: p.path.clone(),
                    on: p.sandbox,
                });
                cx.notify();
            }))
            .into_any_element()
        };
        let e = reg::entry(Id::ProjectKeychain);
        let keychain = toggle_row(e.key, e.label, e.hint, project.keychain)
            // action: none, it is this dialog's project's own switch.
            .on_click(cx.listener(|this, _, _, cx| {
                let Some(p) = this.project.as_mut().filter(|p| !p.remote) else {
                    return;
                };
                p.keychain = !p.keychain;
                cx.emit(SettingsEvent::ProjectKeychain {
                    project: p.path.clone(),
                    on: p.keychain,
                });
                cx.notify();
            }))
            .into_any_element();
        let text =
            |id: Id, input: &Entity<TextInput>| (id, reg_stacked(id, field(input.clone(), 420.)));
        let mut rows = Vec::new();
        if !project.space {
            rows.extend([
                text(Id::SetupScript, &self.setup_input),
                text(Id::CheckCommand, &self.check_input),
                text(Id::BaseBranch, &self.base_input),
            ]);
        }
        rows.extend([text(Id::PassEnv, &self.pass_input), (Id::Sandbox, sandbox)]);
        if !project.space {
            let e = reg::entry(Id::ShareAuthorship);
            let share = toggle_row(e.key, e.label, e.hint, project.share_authorship)
                // action: none, a repository's setting: `arakun vcs share on` from a terminal.
                .on_click(cx.listener(|this, _, _, cx| {
                    let Some(p) = this.project.as_mut().filter(|p| !p.remote) else {
                        return;
                    };
                    p.share_authorship = !p.share_authorship;
                    let (path, on) = (p.path.clone(), p.share_authorship);
                    cx.background_spawn(async move {
                        crate::vcs::share::set(&path, on);
                    })
                    .detach();
                    cx.notify();
                }));
            rows.push((Id::ShareAuthorship, share.into_any_element()));
        }
        rows.extend(
            self.server_sandboxes(project, cx)
                .into_iter()
                .map(|r| (Id::Sandbox, r)),
        );
        rows.push((Id::ProjectKeychain, keychain));
        stack_cards(vec![
            Self::card_titled(&project.name, q, rows),
            Self::shows(Id::SavedSecrets, q).then(|| self.render_saved_secrets(project, cx)),
        ])
    }

    /// Droid's questions read aloud: the cards under Droid's own.
    #[cfg(feature = "voice")]
    fn render_voice(&self, q: &str, cx: &mut Context<Self>) -> Vec<Option<AnyElement>> {
        let busy = self.voice_busy;
        let key_set = self.voice_key == Some(true);
        let typed_id = self.voice_input.read(cx).text().trim().to_string();
        let id_ok = voice::valid_voice_id(&typed_id);
        let can_test = key_set && id_ok && !busy;

        let key_control = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .child(field(self.key_input.clone(), 260.))
            .child(
                ui::button(
                    "set-voice-key-save",
                    t!("settings-voice-key-save"),
                    ButtonKind::Outline,
                    !busy,
                )
                .on_click(cx.listener(|this, _, _, cx| this.save_key(cx))),
            )
            .when(key_set, |d| {
                d.child(
                    ui::button(
                        "set-voice-key-remove",
                        t!("settings-voice-key-remove"),
                        ButtonKind::Danger,
                        !busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.remove_key(cx))),
                )
            });
        let key_hint: SharedString = match self.voice_key {
            None => t!("settings-voice-key-checking"),
            Some(true) => t!("settings-voice-key-set"),
            Some(false) => reg::entry(Id::VoiceKey).hint.get(),
        };
        let id_hint: SharedString = if typed_id.is_empty() || id_ok {
            reg::entry(Id::VoiceName).hint.get()
        } else {
            t!("settings-voice-id-invalid")
        };

        let tone = self.voice.tone;
        let tones = ui::segmented().children(Tone::ALL.into_iter().map(|t| {
            ui::segment(t.label(), None, t.label(), t == tone)
                .on_click(cx.listener(move |this, _, _, cx| this.set_tone(t, cx)))
        }));

        let test_control = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .when(busy, |d| d.child(ui::spinner(12., theme::mix(0.5))))
            .child(
                ui::button(
                    reg::entry(Id::VoiceTest).key,
                    t!("settings-voice-test"),
                    ButtonKind::Outline,
                    can_test,
                )
                .when(can_test, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.test_voice(cx)))
                }),
            );

        let note = self.voice_note.clone().or_else(|| {
            voice::last_error()
                .map(|e| (t!("settings-voice-last-error", error = e.to_string()), true))
        });

        let key = reg::entry(Id::VoiceKey);
        let voice_id = reg::entry(Id::VoiceName);
        let mut blocks = vec![
            Self::card(
                q,
                vec![
                    (Id::ReadAloud, self.switch_row(Id::ReadAloud, cx)),
                    (Id::VoiceTone, reg_row(Id::VoiceTone, tones)),
                ],
            ),
            Self::card(
                q,
                vec![
                    (
                        Id::VoiceKey,
                        stacked_row(key.label, key_hint, key_control.into_any_element())
                            .into_any_element(),
                    ),
                    (
                        Id::VoiceName,
                        stacked_row(
                            voice_id.label,
                            id_hint,
                            field(self.voice_input.clone(), 260.).into_any_element(),
                        )
                        .into_any_element(),
                    ),
                    (Id::VoiceTest, reg_row(Id::VoiceTest, test_control)),
                ],
            ),
        ];
        let any_shown = blocks.iter().any(Option::is_some);
        if let Some((text, failed)) = note.filter(|_| any_shown) {
            blocks.push(Some(
                div()
                    .px(crate::ui::sp(4.))
                    .ty(Type::Label)
                    .line_height(px(17.))
                    .text_color(if failed {
                        theme::danger().into()
                    } else {
                        theme::text_subtle()
                    })
                    .child(text)
                    .into_any_element(),
            ));
        }
        blocks
    }

    fn render_shortcuts(&self, cx: &App) -> AnyElement {
        let q = self.query(cx);
        let mut groups: Vec<(crate::l10n::Text, Vec<crate::keymap::Line>)> = Vec::new();
        for line in crate::keymap::sheet()
            .into_iter()
            .filter(|line| Self::shortcut_matches(&q, line))
        {
            match groups.iter_mut().find(|(g, _)| *g == line.group) {
                Some((_, v)) => v.push(line),
                None => groups.push((line.group, vec![line])),
            }
        }
        if groups.is_empty() {
            return div()
                .py(crate::ui::sp(24.))
                .text_center()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(t!("settings-shortcuts-none"))
                .into_any_element();
        }
        stack(
            groups
                .into_iter()
                .map(|(name, items)| {
                    titled(
                        &name.get(),
                        items
                            .into_iter()
                            .map(|line| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(crate::ui::sp(12.))
                                    .min_h(px(36.))
                                    .px(crate::ui::sp(14.))
                                    .py(crate::ui::sp(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .ty(Type::Body)
                                            .text_color(theme::text_muted())
                                            .child(line.label.get()),
                                    )
                                    .child(keycaps(&Self::shortcut_keys(&line)))
                                    .into_any_element()
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    }
}

impl Focusable for SettingsDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// A text field sized for a settings row.
fn field(input: Entity<TextInput>, width: f32) -> gpui::Div {
    ui::field().flex_none().w(px(width)).child(input)
}

/// How many sent events Settings › Privacy lists.
const SENT_SHOWN: usize = 200;

/// The events this computer sent, as they were sent: the name and time, then
/// every property.
fn sent_log_list(events: &[serde_json::Value]) -> AnyElement {
    let file = crate::paths::TELEMETRY_SENT.name();
    let head = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(crate::ui::sp(8.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(if events.is_empty() {
            t!("settings-sent-log-empty")
        } else {
            t!("settings-sent-log-count", count = events.len(), file = file)
        })
        .child(
            // action: none, opens the file this list is read from.
            ui::button(
                "set-sent-log-open",
                t!("settings-sent-log-open-file"),
                ButtonKind::Ghost,
                true,
            )
            .on_click(|_, _, _| {
                crate::platform::open(crate::paths::store(crate::paths::TELEMETRY_SENT))
            }),
        );
    let items = events.iter().map(|e| {
        let name = e["event"].as_str().unwrap_or_default().to_string();
        let when = e["timestamp"].as_str().unwrap_or_default().to_string();
        let props = e
            .get("properties")
            .map(|p| p.to_string())
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(2.))
            .py(crate::ui::sp(6.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(crate::ui::sp(8.))
                    .child(div().ty(Type::Label).text_color(theme::text()).child(name))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(when),
                    ),
            )
            .child(
                div()
                    .ty(Type::Mono)
                    .text_color(theme::text_muted())
                    .child(props),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(12.))
        .pb(crate::ui::sp(12.))
        .child(head)
        .child(
            div()
                .id("set-sent-log-list")
                .flex()
                .flex_col()
                .max_h(px(320.))
                .overflow_y_scroll()
                .children(items),
        )
        .into_any_element()
}

/// Rows in one card, divided by hairlines.
/// Why a change didn't work, under its row.
fn error_line(text: SharedString) -> AnyElement {
    div()
        .px(crate::ui::sp(14.))
        .pb(crate::ui::sp(10.))
        .ty(Type::Label)
        .text_color(theme::error())
        .child(text)
        .into_any_element()
}

pub(crate) fn group(rows: Vec<AnyElement>) -> AnyElement {
    ui::surface_card()
        .children(rows.into_iter().enumerate().map(|(i, r)| {
            div()
                .when(i > 0, |d| {
                    d.border_t_1().border_color(theme::border_subtle())
                })
                .child(r)
        }))
        .into_any_element()
}

/// A card of rows under its caption: one part of a section.
pub(crate) fn titled(caption: &str, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .child(ui::overline(caption).px(crate::ui::sp(4.)))
        .child(group(rows))
        .into_any_element()
}

/// A preset of Tabs and sessions: a small drawing of the window it makes,
/// its name and what it does.
fn preset_tile(
    i: usize,
    p: crate::tab_layout::Preset,
    chosen: bool,
    cx: &mut Context<SettingsDialog>,
) -> AnyElement {
    use crate::tab_layout::Preset;
    let bar = |n: usize| {
        div()
            .flex()
            .gap(crate::ui::sp(3.))
            .children((0..n).map(|_| {
                div()
                    .w(px(14.))
                    .h(px(4.))
                    .rounded(crate::ui::rad(2.))
                    .bg(theme::text_faint())
            }))
    };
    let lines = |n: usize| {
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(4.))
            .children((0..n).map(|k| {
                div()
                    .h(px(2.))
                    .w(px(if k % 3 == 0 { 34. } else { 26. }))
                    .bg(theme::text_faint())
            }))
    };
    let (tree, left_tabs, right_tabs) = match p {
        Preset::Focused => (5, 2, 0),
        Preset::Classic => (2, 2, 2),
        Preset::Everything => (7, 2, 2),
    };
    let drawing = div()
        .flex()
        .gap(crate::ui::sp(8.))
        .h(px(64.))
        .p(crate::ui::sp(8.))
        .rounded(crate::ui::rad(6.))
        .bg(theme::fill_raised())
        .child(lines(tree))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(6.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(bar(left_tabs))
                        .child(bar(right_tabs)),
                )
                .child(
                    div()
                        .flex_1()
                        .rounded(crate::ui::rad(3.))
                        .bg(theme::fill_selected()),
                ),
        );
    div()
        .id(("tabs-preset", i))
        .map(crate::ui::focusable)
        .map(|d| ui::labelled(d, gpui::Role::RadioButton, p.label()))
        .aria_toggled(crate::ui::toggled(chosen))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .p(crate::ui::sp(10.))
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(if chosen {
            theme::active()
        } else {
            theme::border()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::fill_hover()))
        .child(drawing)
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .ty(Type::Body)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child(p.label()),
                )
                .when(chosen, |d| {
                    d.child(icon("tick02", 14.).text_color(theme::active()))
                }),
        )
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(p.blurb()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            // The window widens a sidebar too narrow for the tree; say so here too.
            if let Some(min) = p.min_sidebar_w() {
                this.rail_w = this.rail_w.max(min);
            }
            cx.emit(SettingsEvent::TabLayout(p.layout(), Some(p)));
            cx.notify();
        }))
        .into_any_element()
}

/// The cards the search leaves, one under the other.
fn stack_cards(parts: Vec<Option<AnyElement>>) -> AnyElement {
    stack(parts.into_iter().flatten().collect())
}

/// A registry row: its label and hint, its control on the right.
fn reg_row(id: Id, control: impl IntoElement) -> AnyElement {
    let e = reg::entry(id);
    row(e.label, e.hint, control.into_any_element()).into_any_element()
}

/// What the island is at now, picked on the island itself, and its way out.
#[cfg(windows)]
fn island_note(says: SharedString, button: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(crate::ui::sp(12.))
        .ty(Type::Label)
        .text_color(theme::text_muted())
        .child(says)
        .child(button)
}

/// A registry row with its control under the text.
fn reg_stacked(id: Id, control: impl IntoElement) -> AnyElement {
    let e = reg::entry(id);
    stacked_row(e.label, e.hint, control.into_any_element()).into_any_element()
}

/// A section's parts, one under the other.
fn stack(parts: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(24.))
        .children(parts)
        .into_any_element()
}

/// A setting's name, and under it a hint of a line or two.
fn label_block(title: impl Into<SharedString>, hint: impl Into<SharedString>) -> gpui::Div {
    let hint = hint.into();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(crate::ui::sp(2.))
        .child(
            div()
                .ty(Type::Body)
                .line_height(px(18.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text())
                .child(title.into()),
        )
        .when(!hint.is_empty(), |d| {
            d.child(
                div()
                    .ty(Type::Caption)
                    .line_height(px(16.))
                    .text_color(theme::text_subtle())
                    .child(hint),
            )
        })
}

/// Why the agent's section has no sign-in prompt of Arakun's own: it uses the
/// CLI's sign-in, read only. People who see plan limits appear without being
/// asked should know where they come from.
fn no_sign_in_row(agent: AgentKind) -> AnyElement {
    row(
        t!("settings-agent-no-arakun-account"),
        crate::agent::cli_login::notice(agent),
        div().into_any_element(),
    )
    .into_any_element()
}

/// One setting: what it is on the left, its control on the right. A control
/// wider than about 200 px goes in a `stacked_row` instead, so it doesn't
/// squeeze the text into a narrow column.
pub(crate) fn row(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    control: AnyElement,
) -> gpui::Div {
    row_frame().child(label_block(title, hint)).child(control)
}

/// `row` before its text and control are in it.
fn row_frame() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(16.))
        .px(crate::ui::sp(14.))
        .py(crate::ui::sp(12.))
        .hover(|s| s.bg(theme::fill_raised()))
}

/// One setting that turns on and off: `row` with a switch, clickable as a
/// whole, and read by screen readers as a switch with the hint after it.
fn toggle_row(
    id: impl Into<gpui::ElementId>,
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    let (title, hint) = (title.into(), hint.into());
    row(title.clone(), hint.clone(), switch(on).into_any_element())
        .id(id)
        .map(|d| ui::as_switch(d, title, on))
        .aria_description(hint)
        .cursor_pointer()
}

/// One setting with its control under the text: chips, a field, or more
/// choices than fit beside it.
pub(crate) fn stacked_row(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    control: AnyElement,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(10.))
        .px(crate::ui::sp(14.))
        .py(crate::ui::sp(12.))
        .child(label_block(title, hint))
        // In a row of its own, so a segmented control keeps its width
        // instead of stretching across the card.
        .child(div().flex().flex_wrap().items_center().child(control))
}

/// "Ctrl+K / Ctrl+P" as key caps: Ctrl K / Ctrl P, and ⌘ K / ⌘ P on macOS.
fn keycaps(keys: &str) -> AnyElement {
    let keys = crate::platform::shortcut_label(keys);
    let sep = |s: &str| {
        div()
            .px(crate::ui::sp(2.))
            .ty(Type::Caption)
            .text_color(theme::text_faint())
            .child(s.to_string())
    };
    let mut out = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(4.));
    for (i, alt) in keys.split(" / ").enumerate() {
        if i > 0 {
            out = out.child(sep("/"));
        }
        for (j, part) in alt.split(" … ").enumerate() {
            if j > 0 {
                out = out.child(sep("…"));
            }
            let combo: Vec<&str> = if part.ends_with("++") {
                vec![part.trim_end_matches("++"), "+"]
            } else if !part.contains('+') {
                // macOS writes "⇧⌘T": one cap per modifier symbol, then the key.
                let key = part.trim_start_matches(['⌃', '⌥', '⇧', '⌘']);
                let mods = &part[..part.len() - key.len()];
                mods.char_indices()
                    .map(|(i, c)| &mods[i..i + c.len_utf8()])
                    .chain([key])
                    .collect()
            } else {
                part.split('+').collect()
            };
            for k in combo {
                out = out.child(ui::keycap(k.to_string()));
            }
        }
    }
    out.into_any_element()
}

pub use crate::ui::switch;

impl Render for SettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.query(cx);
        let shown = self.shown(cx);
        if let Some(page) = &self.keychain {
            let on = self.section == Section::Keychain && !shown.is_empty();
            page.update(cx, |p, cx| p.show(on, cx));
        }

        // Filled and borderless, like the rail's search, so it reads as part
        // of the list it filters.
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(ui::INPUT_H))
            .px(crate::ui::sp(10.))
            .rounded(crate::ui::rad(ui::RADIUS))
            .bg(theme::fill_hover())
            .ty(Type::Body)
            .line_height(px(20.))
            .child(icon("search01", 14.).text_color(theme::text_subtle()))
            .child(self.input.clone());

        let mut list = div()
            .id("settings-sections")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt(crate::ui::sp(16.))
            .gap(crate::ui::sp(2.));
        for (i, group) in Group::ALL.into_iter().enumerate() {
            let rows: Vec<_> = shown.iter().filter(|s| s.group() == group).collect();
            if rows.is_empty() {
                continue;
            }
            list = list.child(
                ui::overline(&group.title())
                    .px(crate::ui::sp(8.))
                    .pb(crate::ui::sp(6.))
                    .when(i > 0, |d| d.pt(crate::ui::sp(16.))),
            );
            for s in rows {
                list = list.child(self.render_row(*s, cx));
            }
        }

        // The version, or how many sections the search leaves.
        let foot: SharedString = if q.is_empty() {
            format!("Arakun {}", env!("ARAKUN_VERSION")).into()
        } else {
            t!("settings-search-count", count = shown.len())
        };

        let nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LIST_W))
            .h_full()
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(12.))
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(search)
            .child(list)
            .child(
                div()
                    .flex_none()
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(8.))
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(foot),
            );

        let pane: AnyElement = if shown.is_empty() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(crate::ui::sp(10.))
                .h_full()
                .px(crate::ui::sp(24.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(icon("search01", 20.).text_color(theme::text_faint()))
                .child(crate::platform::shortcut_label(&t!(
                    "settings-nothing-matches"
                )))
                .into_any_element()
        } else {
            self.render_pane(cx)
        };

        ui::modal_panel("settings", DIALOG_W, t!("settings-title"))
            .child(ui::modal_header(
                t!("settings-title"),
                Some(t!("settings-subtitle")),
                ui::close_button("settings-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Dismissed))),
            ))
            .child(
                div()
                    .flex()
                    .h(px(BODY_H))
                    .min_h_0()
                    .mt(crate::ui::sp(12.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .overflow_hidden()
                    .child(nav)
                    .child(pane),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_to_agents_takes_names_once() {
        assert_eq!(
            pass_env_names(" GH_TOKEN, NPM_TOKEN\tGH_TOKEN,,"),
            ["GH_TOKEN", "NPM_TOKEN"]
        );
        assert!(pass_env_names("  ").is_empty());
    }

    #[test]
    fn shortcut_search_reads_keys_and_words() {
        let sc = &crate::keymap::Line {
            group: crate::l10n::Text::Key("keymap-group-tabs"),
            label: crate::l10n::Text::Key("keymap-close-tab"),
            keys: vec!["ctrl-w"],
        };
        assert!(SettingsDialog::shortcut_matches("ctrl+w", sc));
        assert!(SettingsDialog::shortcut_matches("close", sc));
        assert!(SettingsDialog::shortcut_matches("panes", sc));
        assert!(!SettingsDialog::shortcut_matches("terminal", sc));
    }

    /// ↑ and ↓ walk `Section::ALL`, and the list draws it group by group, so
    /// the two orders must agree or the keys would jump around the list.
    #[test]
    fn sections_are_listed_group_by_group() {
        let groups: Vec<Group> = Section::ALL.iter().map(|s| s.group()).collect();
        let mut sorted = groups.clone();
        sorted.sort_by_key(|g| Group::ALL.iter().position(|x| x == g));
        assert_eq!(groups, sorted);
        assert!(
            Section::ALL
                .iter()
                .all(|s| (s.group() == Group::Agents) == s.agent().is_some())
        );
    }

    #[test]
    fn shortcuts_list_by_their_keys() {
        assert!(listed(Section::Shortcuts, "ctrl+w"));
        assert!(!listed(Section::General, "ctrl+w"));
    }

    /// A search that names the section shows all of it; one that names a
    /// row shows that row's card and not the rest.
    #[test]
    fn rows_show_by_row_or_by_section() {
        assert!(SettingsDialog::shows(Id::AutoUpdate, "general"));
        assert!(SettingsDialog::shows(Id::Island, "island"));
        assert!(!SettingsDialog::shows(Id::AutoUpdate, "island"));
        assert!(SettingsDialog::whole(Section::Droid, "factory"));
        assert!(!SettingsDialog::whole(Section::Droid, "elevenlabs"));
        #[cfg(feature = "voice")]
        assert!(SettingsDialog::shows(Id::VoiceKey, "elevenlabs"));
    }
}
