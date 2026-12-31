//! Every action a person can take in the window, declared once: its stable
//! name, what it does, what it takes, and whether a command needs a person's
//! approval to run it. Shortcuts, the palette, buttons and `arakun action`
//! run these through `Shell::run_action`, so they cannot drift apart.

use std::path::PathBuf;

use gpui::SharedString;

use crate::agent::AgentKind;
use crate::github::pr::ItemRef;
use crate::l10n::Text;
use crate::palette::item::Setting;
use crate::settings_registry::Id as SettingId;
use crate::sidebar::View;

/// How much a person must be asked before a command runs an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Easy to see and to undo: layout, tabs, views, a new session.
    Plain,
    /// A setting, as ADR 0005 defines guarded settings.
    Guarded,
    /// Can't be taken back, or reaches outside Arakun.
    Irreversible,
}

impl Class {
    /// Its word in `arakun action ls` and the docs; stable, never translated.
    pub fn id(self) -> &'static str {
        match self {
            Class::Plain => "plain",
            Class::Guarded => "guarded",
            Class::Irreversible => "irreversible",
        }
    }
}

/// What an action works on, which decides where a command's action lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The whole window.
    Window,
    /// One environment.
    Env,
    /// The tab strip and panes on screen. The window keeps one live strip, so
    /// for another environment the window shows that one first.
    OnScreen,
}

impl Scope {
    /// Its word in `arakun action ls --json`; stable, never translated.
    pub fn id(self) -> &'static str {
        match self {
            Scope::Window => "window",
            Scope::Env => "env",
            Scope::OnScreen => "on-screen",
        }
    }
}

/// What an argument names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    Number { min: u32, max: u32 },
    Text,
    Env,
    Project,
    Session,
    Pull,
    Run,
    View,
    Path,
    Line,
    Url,
    Setting,
    Agent,
}

impl ArgKind {
    /// Its word in `arakun action ls`; stable, never translated.
    pub fn id(self) -> &'static str {
        match self {
            ArgKind::Number { .. } => "number",
            ArgKind::Text => "text",
            ArgKind::Env => "env",
            ArgKind::Project => "project",
            ArgKind::Session => "session",
            ArgKind::Pull => "pull",
            ArgKind::Run => "run",
            ArgKind::View => "view",
            ArgKind::Path => "path",
            ArgKind::Line => "line",
            ArgKind::Url => "url",
            ArgKind::Setting => "setting",
            ArgKind::Agent => "agent",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arg {
    pub name: &'static str,
    pub kind: ArgKind,
    pub required: bool,
}

/// One entry of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Def {
    /// Kebab-case. An interface from now on: a rename keeps the old name too.
    pub name: &'static str,
    /// One line on what it does.
    pub about: Text,
    pub args: &'static [Arg],
    pub class: Class,
    pub scope: Scope,
    /// Only does something with a project open.
    pub project: bool,
    /// Only macOS has it.
    pub mac_only: bool,
    /// Brings the window up when a command runs it, as what it opens is
    /// only useful seen.
    pub raises: bool,
}

const fn def(name: &'static str, about: Text, class: Class, scope: Scope) -> Def {
    Def {
        name,
        about,
        args: &[],
        class,
        scope,
        project: false,
        mac_only: false,
        raises: false,
    }
}

const fn plain(name: &'static str, about: Text, scope: Scope) -> Def {
    def(name, about, Class::Plain, scope)
}

impl Def {
    const fn takes(mut self, args: &'static [Arg]) -> Self {
        self.args = args;
        self
    }

    const fn needs_project(mut self) -> Self {
        self.project = true;
        self
    }

    const fn mac(mut self) -> Self {
        self.mac_only = true;
        self
    }

    const fn raising(mut self) -> Self {
        self.raises = true;
        self
    }
}

const fn arg(name: &'static str, kind: ArgKind) -> Arg {
    Arg {
        name,
        kind,
        required: true,
    }
}

const fn optional(name: &'static str, kind: ArgKind) -> Arg {
    Arg {
        name,
        kind,
        required: false,
    }
}

/// An entry of an environment's history, by its number (`arakun vcs log`).
const HISTORY_ENTRY: &[Arg] = &[arg(
    "entry",
    ArgKind::Number {
        min: 1,
        max: u32::MAX,
    },
)];
const ONE_TO_NINE: &[Arg] = &[arg("n", ArgKind::Number { min: 1, max: 9 })];
const PULL: &[Arg] = &[arg("pull", ArgKind::Pull)];
const AUTOMATION: &[Arg] = &[arg(
    "automation",
    ArgKind::Number {
        min: 1,
        max: u32::MAX,
    },
)];
const RUN: &[Arg] = &[arg("run", ArgKind::Run)];

use Class::{Guarded, Irreversible};
use Scope::{Env, OnScreen, Window};

/// The Canvas tab's actions. Declared in every build so that
/// docs/actions.md lists them whatever features the tests run with.
#[cfg(any(feature = "canvas", test))]
const CANVAS: [Def; 2] = [
    // `arakun canvas open` runs it to show a person what an agent made.
    plain("open-canvas", Text::Key("action-open-canvas"), Window)
        .takes(&[
            optional("canvas", ArgKind::Text),
            optional("page", ArgKind::Text),
            optional("frame", ArgKind::Text),
        ])
        .raising(),
    plain(
        "canvas-open",
        Text::Key("palette-cmd-canvas-open-blurb"),
        Window,
    ),
];

/// The experimental bots' actions, declared in every test build for the
/// same reason as the Canvas tab's.
#[cfg(any(feature = "bots", test))]
const BOTS: [Def; 3] = [
    plain("open-bot", Text::Key("action-open-bot"), Window).takes(&[arg("bot", ArgKind::Text)]),
    plain("new-bot", Text::Key("action-new-bot"), Window),
    plain(
        "new-bot-from-template",
        Text::Key("action-new-bot-from-template"),
        Window,
    ),
];

/// Old names that still run an action after a rename, as scripts and
/// pins.json keep them: `(old, new)`.
pub static ALIASES: &[(&str, &str)] = &[];

pub static ACTIONS: &[Def] = &[
    // Getting around
    plain("open-palette", Text::Key("keymap-open-palette"), Window).raising(),
    plain("next-env", Text::Key("action-next-env"), Window),
    plain("prev-env", Text::Key("action-prev-env"), Window),
    plain("tab-back", Text::Key("action-tab-back"), OnScreen),
    plain("tab-forward", Text::Key("action-tab-forward"), OnScreen),
    plain(
        "toggle-sidebar",
        Text::Key("palette-cmd-toggle-sidebar-blurb"),
        Window,
    ),
    plain("toggle-panel", Text::Key("keymap-toggle-workspace"), Window),
    plain(
        "toggle-subagents",
        Text::Key("keymap-workspace-session-tab"),
        Window,
    ),
    plain(
        "search-session",
        Text::Key("keymap-search-session"),
        OnScreen,
    ),
    plain(
        "session-page-up",
        Text::Key("keymap-session-page-up"),
        OnScreen,
    ),
    plain(
        "session-page-down",
        Text::Key("keymap-session-page-down"),
        OnScreen,
    ),
    plain("prev-prompt", Text::Key("keymap-prev-prompt"), OnScreen),
    plain("next-prompt", Text::Key("keymap-next-prompt"), OnScreen),
    plain(
        "jump-to-latest",
        Text::Key("keymap-jump-to-latest"),
        OnScreen,
    ),
    plain("pinned", Text::Key("keymap-open-pin"), Window).takes(ONE_TO_NINE),
    plain("settings", Text::Key("palette-cmd-settings-blurb"), Window).raising(),
    plain("open-setting", Text::Key("action-open-setting"), Window)
        .takes(&[arg("setting", ArgKind::Setting)])
        .raising(),
    plain("select-project", Text::Key("action-select-project"), Window)
        .takes(&[arg("project", ArgKind::Project)]),
    plain("select-env", Text::Key("action-select-env"), Window).takes(&[arg("env", ArgKind::Env)]),
    plain("show-profile", Text::Key("action-show-profile"), Window)
        .takes(&[optional("profile", ArgKind::Text)]),
    plain(
        "move-to-profile",
        Text::Key("action-move-to-profile"),
        Window,
    )
    .takes(&[
        arg("project", ArgKind::Project),
        optional("profile", ArgKind::Text),
    ]),
    plain("show-changes", Text::Key("action-show-changes"), Window).needs_project(),
    plain("open-session", Text::Key("action-open-session"), Window)
        .takes(&[arg("env", ArgKind::Env), arg("session", ArgKind::Session)]),
    plain(
        "project-sessions",
        Text::Key("action-project-sessions"),
        Window,
    )
    .takes(ONE_TO_NINE),
    // Projects, environments and sessions
    plain(
        "new-session",
        Text::Key("palette-cmd-new-session-blurb"),
        Env,
    ),
    plain("new-chat", Text::Key("palette-cmd-new-chat-blurb"), Window),
    plain("new-env", Text::Key("keymap-new-environment-now"), Env).needs_project(),
    plain(
        "new-env-options",
        Text::Key("keymap-new-environment-ask"),
        Env,
    )
    .needs_project(),
    plain(
        "add-project",
        Text::Key("palette-cmd-add-project-blurb"),
        Window,
    ),
    plain("clean-up", Text::Key("palette-cmd-clean-up-blurb"), Window).raising(),
    plain(
        "onboarding",
        Text::Key("palette-cmd-onboarding-blurb"),
        Window,
    ),
    plain(
        "more-agents",
        Text::Key("palette-cmd-more-agents-blurb"),
        Env,
    ),
    plain("ask", Text::Key("action-ask"), Env).takes(&[
        arg("prompt", ArgKind::Text),
        optional("model", ArgKind::Text),
        optional("branch", ArgKind::Text),
    ]),
    plain("send", Text::Key("keymap-composer-send"), OnScreen).needs_project(),
    plain("send-now", Text::Key("keymap-composer-interrupt"), OnScreen).needs_project(),
    plain("stop", Text::Key("keymap-composer-stop"), OnScreen).needs_project(),
    plain("sign-in", Text::Key("action-sign-in"), Window).takes(&[arg("agent", ArgKind::Agent)]),
    // Tabs and panes
    plain(
        "close-tab",
        Text::Key("palette-cmd-close-tab-blurb"),
        OnScreen,
    )
    .needs_project(),
    plain(
        "reopen-tab",
        Text::Key("palette-cmd-reopen-tab-blurb"),
        OnScreen,
    ),
    plain("next-tab", Text::Key("action-next-tab"), OnScreen),
    plain("prev-tab", Text::Key("action-prev-tab"), OnScreen),
    plain("select-tab", Text::Key("keymap-go-to-tab"), OnScreen).takes(ONE_TO_NINE),
    plain("move-tab-left", Text::Key("action-move-tab-left"), OnScreen),
    plain(
        "move-tab-right",
        Text::Key("action-move-tab-right"),
        OnScreen,
    ),
    plain("pin-tab", Text::Key("keymap-pin-tab"), OnScreen),
    plain("lead-swarm", Text::Key("action-lead-swarm"), OnScreen),
    plain("stop-swarm", Text::Key("action-stop-swarm"), OnScreen),
    plain("split-right", Text::Key("action-split-right"), OnScreen),
    plain("split-down", Text::Key("action-split-down"), OnScreen),
    plain(
        "focus-prev-pane",
        Text::Key("action-focus-prev-pane"),
        OnScreen,
    ),
    plain(
        "focus-next-pane",
        Text::Key("action-focus-next-pane"),
        OnScreen,
    ),
    plain("swap-panes", Text::Key("keymap-swap-pane"), OnScreen),
    plain("keep-diff", Text::Key("keymap-changes-keep"), OnScreen).needs_project(),
    plain(
        "toggle-authorship",
        Text::Key("action-toggle-authorship"),
        OnScreen,
    )
    .needs_project(),
    // Terminals, browsers and files
    plain(
        "toggle-dock",
        Text::Key("palette-cmd-toggle-dock-blurb"),
        Window,
    ),
    plain(
        "new-terminal",
        Text::Key("palette-cmd-new-terminal-blurb"),
        Env,
    ),
    plain(
        "new-browser",
        Text::Key("palette-cmd-new-browser-blurb"),
        Env,
    ),
    plain("run-in-terminal", Text::Key("action-run-in-terminal"), Env)
        .takes(&[arg("command", ArgKind::Text)]),
    plain("open-file", Text::Key("action-open-file"), Env)
        .takes(&[arg("path", ArgKind::Path), optional("line", ArgKind::Line)])
        .needs_project(),
    plain("history-undo", Text::Key("action-history-undo"), Env)
        .takes(HISTORY_ENTRY)
        .needs_project(),
    plain("history-restore", Text::Key("action-history-restore"), Env)
        .takes(HISTORY_ENTRY)
        .needs_project(),
    plain("sync-base", Text::Key("action-sync-base"), Env).needs_project(),
    plain("sync-base-start", Text::Key("action-sync-base-start"), Env).needs_project(),
    plain("land-branch", Text::Key("action-land-branch"), Env)
        .takes(&[arg("branch", ArgKind::Text)])
        .needs_project(),
    plain("open-url", Text::Key("action-open-url"), Window).takes(&[arg("url", ArgKind::Url)]),
    // Views
    plain("open-view", Text::Key("action-open-view"), Window).takes(&[arg("view", ArgKind::View)]),
    plain("open-runs", Text::Key("action-open-runs"), Window)
        .takes(&[optional("run", ArgKind::Run)]),
    plain("open-branches", Text::Key("action-open-branches"), Window),
    plain("reveal-branch", Text::Key("action-reveal-branch"), Env)
        .takes(&[arg("branch", ArgKind::Text)]),
    plain("open-github", Text::Key("action-open-github"), Window),
    plain("open-memory", Text::Key("action-open-memory"), Window),
    #[cfg(feature = "canvas")]
    CANVAS[0],
    #[cfg(feature = "canvas")]
    CANVAS[1],
    #[cfg(feature = "bots")]
    BOTS[0],
    #[cfg(feature = "bots")]
    BOTS[1],
    #[cfg(feature = "bots")]
    BOTS[2],
    plain("toggle-todo", Text::Key("action-toggle-todo"), Window).takes(&[arg(
        "todo",
        ArgKind::Number {
            min: 1,
            max: u32::MAX,
        },
    )]),
    plain(
        "open-automation",
        Text::Key("action-open-automation"),
        Window,
    )
    .takes(AUTOMATION),
    plain("run-automation", Text::Key("action-run-automation"), Window).takes(AUTOMATION),
    def(
        "toggle-automation",
        Text::Key("action-toggle-automation"),
        Guarded,
        Window,
    )
    .takes(AUTOMATION),
    def(
        "remove-automation",
        Text::Key("action-remove-automation"),
        Guarded,
        Window,
    )
    .takes(AUTOMATION),
    // CI and GitHub
    def("rerun-ci", Text::Key("action-rerun-ci"), Irreversible, Env).takes(RUN),
    plain("fix-run", Text::Key("action-fix-run"), Env).takes(RUN),
    plain("open-pull", Text::Key("action-open-pull"), Window).takes(PULL),
    def(
        "merge-pull",
        Text::Key("action-merge-pull"),
        Irreversible,
        Window,
    )
    .takes(&[arg("pull", ArgKind::Pull), arg("head", ArgKind::Text)]),
    def(
        "approve-pull",
        Text::Key("action-approve-pull"),
        Irreversible,
        Window,
    )
    .takes(PULL),
    def(
        "comment-pull",
        Text::Key("action-comment-pull"),
        Irreversible,
        Window,
    )
    .takes(PULL),
    plain("review-pull", Text::Key("keymap-github-review"), Window).takes(PULL),
    plain("catch-up", Text::Key("action-catch-up"), Window).takes(PULL),
    plain("summarize", Text::Key("action-summarize"), Window).takes(PULL),
    plain("cloud-task", Text::Key("action-cloud-task"), Window).raising(),
    plain("pilot-connect", Text::Key("action-pilot-connect"), Window),
    // Settings and look
    def(
        "toggle-setting",
        Text::Key("action-toggle-setting"),
        Guarded,
        Window,
    )
    .takes(&[arg("setting", ArgKind::Setting)]),
    def(
        "toggle-redacted",
        Text::Key("keymap-redacted"),
        Guarded,
        Window,
    ),
    plain(
        "customize",
        Text::Key("palette-cmd-customize-blurb"),
        Window,
    ),
    plain(
        "customize-sidebar",
        Text::Key("palette-cmd-customize-sidebar-blurb"),
        Window,
    ),
    plain(
        "show-island",
        Text::Key("palette-cmd-show-island-blurb"),
        Window,
    ),
    plain("zoom-in", Text::Key("palette-cmd-zoom-in-blurb"), Window),
    plain("zoom-out", Text::Key("palette-cmd-zoom-out-blurb"), Window),
    plain(
        "zoom-reset",
        Text::Key("palette-cmd-zoom-reset-blurb"),
        Window,
    ),
    plain(
        "send-feedback",
        Text::Key("palette-cmd-send-feedback-blurb"),
        Window,
    ),
    // The window and the app
    plain(
        "minimize-window",
        Text::Key("palette-cmd-minimize-window-blurb"),
        Window,
    ),
    plain(
        "maximize-window",
        Text::Key("palette-cmd-maximize-window-blurb"),
        Window,
    ),
    plain(
        "full-screen",
        Text::Key("palette-cmd-full-screen-blurb"),
        Window,
    ),
    plain("hide", Text::Key("action-hide"), Window).mac(),
    plain("hide-others", Text::Key("action-hide-others"), Window).mac(),
    def(
        "quit",
        Text::Key("palette-cmd-quit-blurb"),
        Irreversible,
        Window,
    ),
];

/// The entry named `name`, or once named it.
pub fn find(name: &str) -> Option<&'static Def> {
    let name = ALIASES
        .iter()
        .find(|(old, _)| *old == name)
        .map_or(name, |(_, new)| *new);
    ACTIONS.iter().find(|d| d.name == name)
}

/// Up to three names close to `name`, closest first, for a mistyped one.
pub fn closest(name: &str) -> Vec<&'static str> {
    let most = (name.chars().count() / 3).max(2);
    let mut near: Vec<(usize, &'static str)> = ACTIONS
        .iter()
        .map(|d| (distance(name, d.name), d.name))
        .filter(|(d, _)| *d <= most)
        .collect();
    near.sort();
    near.into_iter().take(3).map(|(_, n)| n).collect()
}

/// Levenshtein distance, by characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}

/// `value` as action `def`'s number argument `name`, inside its range.
pub fn number(def: &Def, name: &str, value: &str) -> Result<u32, Refusal> {
    let Some(ArgKind::Number { min, max }) =
        def.args.iter().find(|a| a.name == name).map(|a| a.kind)
    else {
        return Err(Refusal::BadArgument(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "{} takes no number --{name}",
            def.name
        )));
    };
    match value.trim().parse::<u32>() {
        Ok(n) if (min..=max).contains(&n) => Ok(n),
        _ => Err(Refusal::BadArgument(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "--{name} of {} is a number from {min} to {max}, not `{value}`",
            def.name
        ))),
    }
}

/// A canvas on the backend to open in the Canvas tab: its id, and the page and
/// frame to show, by id.
#[cfg(feature = "canvas")]
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasAt {
    pub canvas: String,
    pub page: Option<String>,
    pub frame: Option<String>,
}

/// One action, with its arguments as stable values: paths, ids and names,
/// never positions in the window's lists, which change under a command.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    OpenPalette,
    NextEnv,
    PrevEnv,
    TabBack,
    TabForward,
    ToggleSidebar,
    TogglePanel,
    ToggleSubagents,
    SearchSession,
    SessionPageUp,
    SessionPageDown,
    PrevPrompt,
    NextPrompt,
    JumpToLatest,
    /// Pin 1 to 9.
    Pinned(u8),
    Settings,
    OpenSetting(SettingId),
    SelectProject {
        path: PathBuf,
    },
    SelectEnv {
        env: PathBuf,
    },
    /// The sidebar on a profile, by id or name, or on All projects.
    ShowProfile(Option<String>),
    /// A project to a profile, by id or name, or out of the one it is in.
    MoveToProfile {
        path: PathBuf,
        profile: Option<String>,
    },
    OpenSession {
        env: PathBuf,
        id: SharedString,
    },
    /// The sessions of project 1 to 9, in the sidebar's order.
    ProjectSessions(u8),
    NewSession,
    /// A new session in the built-in Chats space, made on first use.
    NewChat,
    NewEnv,
    NewEnvOptions,
    AddProject,
    /// The Clean up dialog; it asks before anything goes.
    CleanUp,
    Onboarding,
    /// "More agents": the ACP registry's agents, to search and pick one.
    MoreAgents,
    /// The Workspace panel at its Changes tab.
    ShowChanges,
    /// A new agent session: the prompt, a model id, a branch to work on.
    Ask {
        prompt: String,
        model: Option<String>,
        branch: Option<String>,
    },
    /// The composer's draft, queued while the agent works.
    Send,
    /// The composer's draft, stopping the running turn for it.
    SendNow,
    Stop,
    SignIn(AgentKind),
    CloseTab,
    ReopenTab,
    NextTab,
    PrevTab,
    /// Tab 1 to 8; 9 is the last tab.
    SelectTab(u8),
    MoveTabLeft,
    MoveTabRight,
    PinTab,
    LeadSwarm,
    StopSwarm,
    SplitRight,
    SplitDown,
    FocusPrevPane,
    FocusNextPane,
    SwapPanes,
    KeepDiff,
    /// Shows or hides who wrote each line of the file or diff tab in front.
    ToggleAuthorship,
    ToggleDock,
    NewTerminal,
    NewBrowser,
    RunInTerminal(String),
    /// Takes an entry of the environment's history back.
    HistoryUndo(u32),
    /// Puts the files back as they were after an entry of the history.
    HistoryRestore(u32),
    /// Brings the environment's branch onto its base; a sync that would
    /// conflict changes nothing.
    SyncBase,
    /// The same, and a conflict is left in the files for a session to resolve.
    SyncBaseStart,
    /// Merges an environment's branch, or a branch by name, into this one.
    LandBranch(String),
    OpenFile {
        path: PathBuf,
        line: Option<u32>,
    },
    OpenUrl(String),
    OpenView(View),
    /// The Runs tab, at a run when given.
    OpenRuns {
        id: Option<u64>,
    },
    OpenBranches,
    RevealBranch(String),
    OpenGitHub,
    OpenMemory,
    /// The Canvas tab, at a canvas on the backend when given.
    #[cfg(feature = "canvas")]
    OpenCanvas(Option<CanvasAt>),
    /// The Canvas tab, asking for a folder to open in it.
    #[cfg(feature = "canvas")]
    CanvasOpen,
    /// A bot's page: its Home Chat and its panel. By id or name.
    #[cfg(feature = "bots")]
    OpenBot(String),
    /// The New bot dialog, empty.
    #[cfg(feature = "bots")]
    NewBot,
    /// The New bot dialog on its templates.
    #[cfg(feature = "bots")]
    NewBotFromTemplate,
    ToggleTodo(u64),
    /// An automation, by id, with its settings and its last run.
    OpenAutomation(u64),
    RunAutomation(u64),
    ToggleAutomation(u64),
    /// Deletes an automation with its history.
    RemoveAutomation(u64),
    RerunCi {
        root: PathBuf,
        id: u64,
    },
    FixRun {
        root: PathBuf,
        id: u64,
    },
    OpenPull(ItemRef),
    /// The head the person saw, so a push since is not merged unseen.
    MergePull {
        pull: ItemRef,
        head: String,
    },
    ApprovePull(ItemRef),
    CommentPull(ItemRef),
    ReviewPull(ItemRef),
    CatchUp(ItemRef),
    Summarize(ItemRef),
    CloudTask,
    PilotConnect,
    ToggleSetting(Setting),
    ToggleRedacted,
    Customize,
    CustomizeSidebar,
    ShowIsland,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    SendFeedback,
    MinimizeWindow,
    MaximizeWindow,
    FullScreen,
    Hide,
    HideOthers,
    Quit,
}

impl Act {
    pub fn name(&self) -> &'static str {
        match self {
            Act::OpenPalette => "open-palette",
            Act::NextEnv => "next-env",
            Act::PrevEnv => "prev-env",
            Act::TabBack => "tab-back",
            Act::TabForward => "tab-forward",
            Act::ToggleSidebar => "toggle-sidebar",
            Act::TogglePanel => "toggle-panel",
            Act::ToggleSubagents => "toggle-subagents",
            Act::SearchSession => "search-session",
            Act::SessionPageUp => "session-page-up",
            Act::SessionPageDown => "session-page-down",
            Act::PrevPrompt => "prev-prompt",
            Act::NextPrompt => "next-prompt",
            Act::JumpToLatest => "jump-to-latest",
            Act::Pinned(_) => "pinned",
            Act::Settings => "settings",
            Act::OpenSetting(_) => "open-setting",
            Act::SelectProject { .. } => "select-project",
            Act::SelectEnv { .. } => "select-env",
            Act::ShowProfile(_) => "show-profile",
            Act::MoveToProfile { .. } => "move-to-profile",
            Act::ShowChanges => "show-changes",
            Act::OpenSession { .. } => "open-session",
            Act::ProjectSessions(_) => "project-sessions",
            Act::NewSession => "new-session",
            Act::NewChat => "new-chat",
            Act::NewEnv => "new-env",
            Act::NewEnvOptions => "new-env-options",
            Act::AddProject => "add-project",
            Act::CleanUp => "clean-up",
            Act::Onboarding => "onboarding",
            Act::MoreAgents => "more-agents",
            Act::Ask { .. } => "ask",
            Act::Send => "send",
            Act::SendNow => "send-now",
            Act::Stop => "stop",
            Act::SignIn(_) => "sign-in",
            Act::CloseTab => "close-tab",
            Act::ReopenTab => "reopen-tab",
            Act::NextTab => "next-tab",
            Act::PrevTab => "prev-tab",
            Act::SelectTab(_) => "select-tab",
            Act::MoveTabLeft => "move-tab-left",
            Act::MoveTabRight => "move-tab-right",
            Act::PinTab => "pin-tab",
            Act::LeadSwarm => "lead-swarm",
            Act::StopSwarm => "stop-swarm",
            Act::SplitRight => "split-right",
            Act::SplitDown => "split-down",
            Act::FocusPrevPane => "focus-prev-pane",
            Act::FocusNextPane => "focus-next-pane",
            Act::SwapPanes => "swap-panes",
            Act::KeepDiff => "keep-diff",
            Act::ToggleAuthorship => "toggle-authorship",
            Act::ToggleDock => "toggle-dock",
            Act::NewTerminal => "new-terminal",
            Act::NewBrowser => "new-browser",
            Act::RunInTerminal(_) => "run-in-terminal",
            Act::HistoryUndo(_) => "history-undo",
            Act::HistoryRestore(_) => "history-restore",
            Act::SyncBase => "sync-base",
            Act::SyncBaseStart => "sync-base-start",
            Act::LandBranch(_) => "land-branch",
            Act::OpenFile { .. } => "open-file",
            Act::OpenUrl(_) => "open-url",
            Act::OpenView(_) => "open-view",
            Act::OpenRuns { .. } => "open-runs",
            Act::OpenBranches => "open-branches",
            Act::RevealBranch(_) => "reveal-branch",
            Act::OpenGitHub => "open-github",
            Act::OpenMemory => "open-memory",
            #[cfg(feature = "canvas")]
            Act::OpenCanvas(_) => "open-canvas",
            #[cfg(feature = "canvas")]
            Act::CanvasOpen => "canvas-open",
            #[cfg(feature = "bots")]
            Act::OpenBot(_) => "open-bot",
            #[cfg(feature = "bots")]
            Act::NewBot => "new-bot",
            #[cfg(feature = "bots")]
            Act::NewBotFromTemplate => "new-bot-from-template",
            Act::ToggleTodo(_) => "toggle-todo",
            Act::OpenAutomation(_) => "open-automation",
            Act::RunAutomation(_) => "run-automation",
            Act::ToggleAutomation(_) => "toggle-automation",
            Act::RemoveAutomation(_) => "remove-automation",
            Act::RerunCi { .. } => "rerun-ci",
            Act::FixRun { .. } => "fix-run",
            Act::OpenPull(_) => "open-pull",
            Act::MergePull { .. } => "merge-pull",
            Act::ApprovePull(_) => "approve-pull",
            Act::CommentPull(_) => "comment-pull",
            Act::ReviewPull(_) => "review-pull",
            Act::CatchUp(_) => "catch-up",
            Act::Summarize(_) => "summarize",
            Act::CloudTask => "cloud-task",
            Act::PilotConnect => "pilot-connect",
            Act::ToggleSetting(_) => "toggle-setting",
            Act::ToggleRedacted => "toggle-redacted",
            Act::Customize => "customize",
            Act::CustomizeSidebar => "customize-sidebar",
            Act::ShowIsland => "show-island",
            Act::ZoomIn => "zoom-in",
            Act::ZoomOut => "zoom-out",
            Act::ZoomReset => "zoom-reset",
            Act::SendFeedback => "send-feedback",
            Act::MinimizeWindow => "minimize-window",
            Act::MaximizeWindow => "maximize-window",
            Act::FullScreen => "full-screen",
            Act::Hide => "hide",
            Act::HideOthers => "hide-others",
            Act::Quit => "quit",
        }
    }

    pub fn def(&self) -> &'static Def {
        // A test checks every variant's name is listed.
        find(self.name()).expect("every action is in ACTIONS")
    }
}

/// Who asked for an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// A person: a key, the palette, a button or the menu.
    Person,
    /// `arakun action`. `sandboxed` comes from the socket the request came in
    /// on, never from what the client says.
    Command { sandboxed: bool },
}

/// Why an action did not run. The codes are for scripts and agents, so they
/// stay English and never change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    UnknownAction {
        name: String,
        suggest: Vec<&'static str>,
    },
    BadArgument(String),
    NotFound(String),
    /// Not possible right now: no project open, nothing to swap.
    NotNow(String),
    NeedsApproval(String),
    // Answers from the approval dialog, which doesn't exist yet.
    #[allow(dead_code)]
    Declined,
    #[allow(dead_code)]
    TimedOut,
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::UnknownAction { .. } => "unknown-action",
            Refusal::BadArgument(_) => "bad-argument",
            Refusal::NotFound(_) => "not-found",
            Refusal::NotNow(_) => "not-now",
            Refusal::NeedsApproval(_) => "needs-approval",
            Refusal::Declined => "declined",
            Refusal::TimedOut => "timed-out",
        }
    }
}

/// What `arakun action run` exits with for a refusal's code, which is all it
/// gets back from the window: 2 for a mistake in the request, as for other
/// usage mistakes; 3 when a person's approval is missing; 1 otherwise.
pub fn exit_code(code: &str) -> i32 {
    match code {
        "unknown-action" | "bad-argument" => 2,
        "needs-approval" | "declined" | "timed-out" => 3,
        _ => 1,
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::UnknownAction { name, suggest } if suggest.is_empty() => {
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                write!(f, "no action named `{name}`")
            }
            Refusal::UnknownAction { name, suggest } => {
                let near = suggest.join(", ");
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                write!(f, "no action named `{name}`; did you mean {near}?")
            }
            Refusal::BadArgument(why)
            | Refusal::NotFound(why)
            | Refusal::NotNow(why)
            | Refusal::NeedsApproval(why) => f.write_str(why),
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            Refusal::Declined => f.write_str("the person declined"),
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            Refusal::TimedOut => f.write_str("no answer from the person in time"),
        }
    }
}

/// Whether `caller` may run `def` now. The only place the approval rule
/// lives: a person always may; a command may run a plain action, unless it
/// comes from a sandboxed agent. Commands can't ask for approval yet, so the
/// rest is refused rather than waiting.
pub fn gate(def: &Def, caller: Caller) -> Result<(), Refusal> {
    match caller {
        Caller::Person => Ok(()),
        Caller::Command { sandboxed } if !sandboxed && def.class == Class::Plain => Ok(()),
        Caller::Command { .. } => Err(Refusal::NeedsApproval(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "{} needs a person's approval: a person can do it in the Arakun window; \
             commands can't ask for approval yet",
            def.name
        ))),
    }
}

/// The actions on the window itself. The macOS menu runs them too, where it
/// has a window but no `Shell` to hand.
pub(crate) fn run_window_act(act: &Act, window: &gpui::Window) {
    match act {
        Act::MinimizeWindow => window.minimize_window(),
        Act::MaximizeWindow => window.zoom_window(),
        Act::FullScreen => window.toggle_fullscreen(),
        _ => {}
    }
}

/// The actions on the app. The macOS menu runs them too, with no window open.
pub(crate) fn run_app_act(act: &Act, cx: &mut gpui::App) {
    match act {
        // Only macOS hides an app; gpui has the calls there alone.
        #[cfg(target_os = "macos")]
        Act::Hide => cx.hide(),
        #[cfg(target_os = "macos")]
        Act::HideOthers => cx.hide_other_apps(),
        Act::Quit => cx.quit(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// `arakun canvas open` asks the window for this action by name.
    #[cfg(feature = "canvas")]
    #[test]
    fn what_canvas_open_sends_is_an_action_with_those_arguments() {
        let sent = arakun_canvas::cli::open_request("cv1", Some("p2"), Some("f3"));
        let action = sent.action.unwrap();
        let def = find(&action.name).unwrap();
        for (name, _) in &action.args {
            assert!(def.args.iter().any(|a| a.name == name), "{name}");
        }
    }

    #[test]
    fn every_entry_has_a_unique_kebab_case_name_and_a_description() {
        let mut seen = HashSet::new();
        for def in ACTIONS {
            assert!(seen.insert(def.name), "{} is listed twice", def.name);
            assert!(
                !def.name.is_empty()
                    && !def.name.starts_with('-')
                    && !def.name.ends_with('-')
                    && !def.name.contains("--")
                    && def
                        .name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{} is not kebab-case",
                def.name
            );
            let Text::Key(key) = def.about else {
                panic!("{} has no translation key", def.name);
            };
            assert!(
                !key.is_empty() && def.about.english() != key,
                "{}: {key} is not in locales/en.arb",
                def.name
            );
            let _: Class = def.class;
        }
    }

    #[test]
    fn find_knows_every_action_and_every_entry_is_an_action() {
        let names: HashSet<&str> = every_act().iter().map(Act::name).collect();
        for name in &names {
            assert!(find(name).is_some(), "{name} has no entry in ACTIONS");
        }
        for def in ACTIONS {
            assert!(names.contains(def.name), "{} has no Act", def.name);
        }
        for act in every_act() {
            assert_eq!(act.def().name, act.name());
        }
    }

    #[test]
    fn a_misspelled_name_suggests_the_closest() {
        assert!(find("spilt-right").is_none());
        let near = closest("spilt-right");
        assert_eq!(near.first(), Some(&"split-right"));
        assert!(near.len() <= 3);
        assert!(closest("zzzzzzzzzzzzzzzz").is_empty());
    }

    #[test]
    fn numbered_families_take_their_range() {
        let def = find("select-tab").unwrap();
        for n in 1..=9 {
            assert_eq!(number(def, "n", &n.to_string()), Ok(n));
        }
        for bad in ["0", "10", "x", ""] {
            let err = number(def, "n", bad).unwrap_err();
            assert_eq!(err.code(), "bad-argument", "{bad}");
        }
        assert_eq!(number(def, "nope", "1").unwrap_err().code(), "bad-argument");
        assert_eq!(number(find("pinned").unwrap(), "n", "9"), Ok(9));
        assert_eq!(
            number(find("project-sessions").unwrap(), "n", "10")
                .unwrap_err()
                .code(),
            "bad-argument"
        );
    }

    #[test]
    fn the_gate_lets_people_through_and_holds_commands_that_need_approval() {
        let plain = find("split-right").unwrap();
        let quit = find("quit").unwrap();
        let setting = find("toggle-setting").unwrap();
        let free = Caller::Command { sandboxed: false };
        let sandboxed = Caller::Command { sandboxed: true };
        assert_eq!(gate(plain, free), Ok(()));
        assert_eq!(gate(plain, sandboxed).unwrap_err().code(), "needs-approval");
        assert_eq!(gate(quit, free).unwrap_err().code(), "needs-approval");
        assert_eq!(gate(setting, free).unwrap_err().code(), "needs-approval");
        assert_eq!(gate(quit, Caller::Person), Ok(()));
        assert_eq!(gate(setting, Caller::Person), Ok(()));
    }

    #[test]
    fn a_sandboxed_command_needs_approval_for_every_action() {
        for def in ACTIONS {
            let refused = gate(def, Caller::Command { sandboxed: true });
            assert_eq!(
                refused.map_err(|r| r.code()),
                Err("needs-approval"),
                "{}",
                def.name
            );
        }
    }

    #[test]
    fn refusals_have_fixed_codes_and_exit_codes() {
        let all = [
            (
                Refusal::UnknownAction {
                    name: "x".into(),
                    suggest: Vec::new(),
                },
                "unknown-action",
                2,
            ),
            (Refusal::BadArgument("x".into()), "bad-argument", 2),
            (Refusal::NotFound("x".into()), "not-found", 1),
            (Refusal::NotNow("x".into()), "not-now", 1),
            (Refusal::NeedsApproval("x".into()), "needs-approval", 3),
            (Refusal::Declined, "declined", 3),
            (Refusal::TimedOut, "timed-out", 3),
        ];
        for (r, code, exit) in all {
            assert_eq!(r.code(), code);
            assert_eq!(exit_code(r.code()), exit, "{code}");
        }
    }

    #[test]
    fn classes_follow_what_an_action_can_undo() {
        for name in [
            "quit",
            "merge-pull",
            "approve-pull",
            "comment-pull",
            "rerun-ci",
        ] {
            assert_eq!(find(name).unwrap().class, Class::Irreversible, "{name}");
        }
        for name in ["toggle-setting", "toggle-redacted"] {
            assert_eq!(find(name).unwrap().class, Class::Guarded, "{name}");
        }
        for name in ["close-tab", "ask", "send", "stop", "new-session"] {
            assert_eq!(find(name).unwrap().class, Class::Plain, "{name}");
        }
    }

    const DOC_BEGIN: &str = "<!-- actions: begin; written from src/actions.rs -->";
    const DOC_END: &str = "<!-- actions: end -->";

    /// Every action with the feature only some builds have it with. Those
    /// come last so the table is the same in every build.
    fn listed() -> Vec<(&'static Def, Option<&'static str>)> {
        let gated: [(&'static [Def], &'static str); 2] = [
            (&CANVAS, " (only with the Canvas tab)"),
            (&BOTS, " (only with bots, experimental)"),
        ];
        let is_gated = |d: &Def| {
            gated
                .iter()
                .any(|(defs, _)| defs.iter().any(|c| c.name == d.name))
        };
        ACTIONS
            .iter()
            .filter(|d| !is_gated(d))
            .map(|d| (d, None))
            .chain(
                gated
                    .into_iter()
                    .flat_map(|(defs, note)| defs.iter().map(move |d| (d, Some(note)))),
            )
            .collect()
    }

    fn doc_row(def: &Def, only: Option<&str>) -> String {
        // The docs stay English, whatever language the tests run in.
        let about = def.about.english();
        let mut about = about.trim_end_matches('.').replace('|', "\\|");
        if def.mac_only {
            about.push_str(" (macOS)");
        }
        if let Some(only) = only {
            about.push_str(only);
        }
        let args: Vec<String> = def
            .args
            .iter()
            .map(|a| {
                let mut out = format!("`--{}`", a.name);
                if let ArgKind::Number { min, max } = a.kind
                    && max != u32::MAX
                {
                    out.push_str(&format!(" {min}–{max}"));
                }
                if !a.required {
                    out.push_str(" (optional)");
                }
                out
            })
            .collect();
        let args = if args.is_empty() {
            "—".to_string()
        } else {
            args.join(", ")
        };
        let class = def.class.id();
        let keys = crate::keymap::doc_keys(def.name).unwrap_or_else(|| "—".into());
        format!("| `{}` | {about} | {args} | {class} | {keys} |\n", def.name)
    }

    /// The table in docs/actions.md, between its markers.
    fn doc_section() -> String {
        let mut out = format!(
            "{DOC_BEGIN}\n\n| Action | What it does | Arguments | Class | Shortcut |\n\
             | -- | -- | -- | -- | -- |\n"
        );
        for (def, only) in listed() {
            out.push_str(&doc_row(def, only));
        }
        out.push('\n');
        out.push_str(DOC_END);
        out
    }

    /// docs/actions.md and where its section starts and ends.
    fn doc() -> (std::path::PathBuf, String, usize, usize) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/actions.md");
        // A Windows checkout has CRLF (Git's core.autocrlf); the section is LF.
        let doc = std::fs::read_to_string(&path)
            .expect("docs/actions.md is missing")
            .replace("\r\n", "\n");
        let start = doc
            .find(DOC_BEGIN)
            .expect("docs/actions.md has no actions: begin marker");
        let end = doc[start..]
            .find(DOC_END)
            .expect("docs/actions.md has no actions: end marker")
            + start
            + DOC_END.len();
        (path, doc, start, end)
    }

    /// The names in a table section that no longer run an action. Scripts
    /// and pins.json hold names, so a rename keeps the old one in ALIASES.
    fn lost_names(section: &str) -> Vec<String> {
        let gated = || CANVAS.iter().chain(BOTS.iter());
        section
            .lines()
            .filter_map(|l| Some(l.strip_prefix("| `")?.split_once('`')?.0.to_string()))
            .filter(|n| find(n).is_none() && !gated().any(|d| d.name == n.as_str()))
            .collect()
    }

    /// Run with `ARAKUN_BLESS=1` to write the table into the docs.
    #[test]
    fn the_docs_list_every_action() {
        let (path, doc, start, end) = doc();
        let want = doc_section();
        if doc[start..end] == want {
            return;
        }
        if crate::env_flag::on("ARAKUN_BLESS") {
            let lost = lost_names(&doc[start..end]);
            assert!(
                lost.is_empty(),
                "{lost:?} would leave docs/actions.md; keep each old name in ALIASES"
            );
            std::fs::write(&path, format!("{}{want}{}", &doc[..start], &doc[end..])).unwrap();
            return;
        }
        panic!(
            "the actions in docs/actions.md are not the list in src/actions.rs; \
             write them with `ARAKUN_BLESS=1 cargo test --no-default-features actions`"
        );
    }

    #[test]
    fn no_name_goes_without_an_alias() {
        let (_, doc, start, end) = doc();
        let lost = lost_names(&doc[start..end]);
        assert!(
            lost.is_empty(),
            "{lost:?} no longer run an action; keep each old name in ALIASES"
        );
        assert_eq!(
            lost_names("| `split-right` | x |\n| `gone-for-good` | x |"),
            ["gone-for-good"]
        );
        for (old, new) in ALIASES {
            assert!(
                ACTIONS.iter().all(|d| d.name != *old),
                "{old} is both a name and an alias"
            );
            assert_eq!(find(old).map(|d| d.name), Some(*new), "{old} → {new}");
        }
    }

    /// One of each action. The match below has no wildcard, so a new variant
    /// fails to compile here until it is added, and the test above then
    /// fails until it has an entry.
    fn every_act() -> Vec<Act> {
        let pull = ItemRef {
            repo: "o/r".into(),
            number: 1,
            kind: crate::github::pr::ItemKind::Pull,
        };
        let all = vec![
            Act::OpenPalette,
            Act::NextEnv,
            Act::PrevEnv,
            Act::TabBack,
            Act::TabForward,
            Act::ToggleSidebar,
            Act::TogglePanel,
            Act::ToggleSubagents,
            Act::SearchSession,
            Act::SessionPageUp,
            Act::SessionPageDown,
            Act::PrevPrompt,
            Act::NextPrompt,
            Act::JumpToLatest,
            Act::Pinned(1),
            Act::Settings,
            Act::OpenSetting(SettingId::Language),
            Act::SelectProject { path: "/p".into() },
            Act::SelectEnv { env: "/p".into() },
            Act::ShowProfile(None),
            Act::MoveToProfile {
                path: "/p".into(),
                profile: None,
            },
            Act::ShowChanges,
            Act::OpenSession {
                env: "/p".into(),
                id: "s".into(),
            },
            Act::ProjectSessions(1),
            Act::NewSession,
            Act::NewChat,
            Act::NewEnv,
            Act::NewEnvOptions,
            Act::AddProject,
            Act::CleanUp,
            Act::Onboarding,
            Act::MoreAgents,
            Act::Ask {
                prompt: "p".into(),
                model: None,
                branch: None,
            },
            Act::Send,
            Act::SendNow,
            Act::Stop,
            Act::SignIn(AgentKind::Claude),
            Act::CloseTab,
            Act::ReopenTab,
            Act::NextTab,
            Act::PrevTab,
            Act::SelectTab(9),
            Act::MoveTabLeft,
            Act::MoveTabRight,
            Act::PinTab,
            Act::LeadSwarm,
            Act::StopSwarm,
            Act::SplitRight,
            Act::SplitDown,
            Act::FocusPrevPane,
            Act::FocusNextPane,
            Act::SwapPanes,
            Act::KeepDiff,
            Act::ToggleAuthorship,
            Act::ToggleDock,
            Act::NewTerminal,
            Act::NewBrowser,
            Act::RunInTerminal("ls".into()),
            Act::HistoryUndo(1),
            Act::HistoryRestore(1),
            Act::SyncBase,
            Act::SyncBaseStart,
            Act::LandBranch("worker".into()),
            Act::OpenFile {
                path: "/p/a".into(),
                line: None,
            },
            Act::OpenUrl("https://example.com".into()),
            Act::OpenView(View::Inbox),
            Act::OpenRuns { id: None },
            Act::OpenBranches,
            Act::RevealBranch("b".into()),
            Act::OpenGitHub,
            Act::OpenMemory,
            #[cfg(feature = "canvas")]
            Act::OpenCanvas(None),
            #[cfg(feature = "canvas")]
            Act::CanvasOpen,
            #[cfg(feature = "bots")]
            Act::OpenBot("pip".into()),
            #[cfg(feature = "bots")]
            Act::NewBot,
            #[cfg(feature = "bots")]
            Act::NewBotFromTemplate,
            Act::ToggleTodo(1),
            Act::OpenAutomation(1),
            Act::RunAutomation(1),
            Act::ToggleAutomation(1),
            Act::RemoveAutomation(1),
            Act::RerunCi {
                root: "/p".into(),
                id: 1,
            },
            Act::FixRun {
                root: "/p".into(),
                id: 1,
            },
            Act::OpenPull(pull.clone()),
            Act::MergePull {
                pull: pull.clone(),
                head: "abc".into(),
            },
            Act::ApprovePull(pull.clone()),
            Act::CommentPull(pull.clone()),
            Act::ReviewPull(pull.clone()),
            Act::CatchUp(pull.clone()),
            Act::Summarize(pull),
            Act::CloudTask,
            Act::PilotConnect,
            Act::ToggleSetting(Setting::Glass),
            Act::ToggleRedacted,
            Act::Customize,
            Act::CustomizeSidebar,
            Act::ShowIsland,
            Act::ZoomIn,
            Act::ZoomOut,
            Act::ZoomReset,
            Act::SendFeedback,
            Act::MinimizeWindow,
            Act::MaximizeWindow,
            Act::FullScreen,
            Act::Hide,
            Act::HideOthers,
            Act::Quit,
        ];
        for act in &all {
            match act {
                Act::OpenPalette
                | Act::NextEnv
                | Act::PrevEnv
                | Act::TabBack
                | Act::TabForward
                | Act::ToggleSidebar
                | Act::TogglePanel
                | Act::ToggleSubagents
                | Act::SearchSession
                | Act::SessionPageUp
                | Act::SessionPageDown
                | Act::PrevPrompt
                | Act::NextPrompt
                | Act::JumpToLatest
                | Act::Pinned(_)
                | Act::Settings
                | Act::OpenSetting(_)
                | Act::SelectProject { .. }
                | Act::SelectEnv { .. }
                | Act::ShowProfile(_)
                | Act::MoveToProfile { .. }
                | Act::ShowChanges
                | Act::OpenSession { .. }
                | Act::ProjectSessions(_)
                | Act::NewSession
                | Act::NewChat
                | Act::NewEnv
                | Act::NewEnvOptions
                | Act::AddProject
                | Act::CleanUp
                | Act::Onboarding
                | Act::MoreAgents
                | Act::Ask { .. }
                | Act::Send
                | Act::SendNow
                | Act::Stop
                | Act::SignIn(_)
                | Act::CloseTab
                | Act::ReopenTab
                | Act::NextTab
                | Act::PrevTab
                | Act::SelectTab(_)
                | Act::MoveTabLeft
                | Act::MoveTabRight
                | Act::PinTab
                | Act::LeadSwarm
                | Act::StopSwarm
                | Act::SplitRight
                | Act::SplitDown
                | Act::FocusPrevPane
                | Act::FocusNextPane
                | Act::SwapPanes
                | Act::KeepDiff
                | Act::ToggleAuthorship
                | Act::ToggleDock
                | Act::NewTerminal
                | Act::NewBrowser
                | Act::RunInTerminal(_)
                | Act::HistoryUndo(_)
                | Act::HistoryRestore(_)
                | Act::SyncBase
                | Act::SyncBaseStart
                | Act::LandBranch(_)
                | Act::OpenFile { .. }
                | Act::OpenUrl(_)
                | Act::OpenView(_)
                | Act::OpenRuns { .. }
                | Act::OpenBranches
                | Act::RevealBranch(_)
                | Act::OpenGitHub
                | Act::OpenMemory
                | Act::ToggleTodo(_)
                | Act::OpenAutomation(_)
                | Act::RunAutomation(_)
                | Act::ToggleAutomation(_)
                | Act::RemoveAutomation(_)
                | Act::RerunCi { .. }
                | Act::FixRun { .. }
                | Act::OpenPull(_)
                | Act::MergePull { .. }
                | Act::ApprovePull(_)
                | Act::CommentPull(_)
                | Act::ReviewPull(_)
                | Act::CatchUp(_)
                | Act::Summarize(_)
                | Act::CloudTask
                | Act::PilotConnect
                | Act::ToggleSetting(_)
                | Act::ToggleRedacted
                | Act::Customize
                | Act::CustomizeSidebar
                | Act::ShowIsland
                | Act::ZoomIn
                | Act::ZoomOut
                | Act::ZoomReset
                | Act::SendFeedback
                | Act::MinimizeWindow
                | Act::MaximizeWindow
                | Act::FullScreen
                | Act::Hide
                | Act::HideOthers
                | Act::Quit => {}
                #[cfg(feature = "canvas")]
                Act::OpenCanvas(_) | Act::CanvasOpen => {}
                #[cfg(feature = "bots")]
                Act::OpenBot(_) | Act::NewBot | Act::NewBotFromTemplate => {}
            }
        }
        all
    }
}
