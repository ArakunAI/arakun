//! Every row of the Settings dialog, once: its name, its hint, where it sits
//! and the words that find it. The dialog draws its rows and its search from
//! this list, and the palette's `:` scope lists the same rows under the same
//! names, so the two can't disagree.

use gpui::SharedString;

use crate::agent::AgentKind;
use crate::l10n::Text::{self, Plain};
use crate::settings::{Forced, Saving};
use crate::t;

/// Where a section sits in the list: Arakun's own settings, then the agents'.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Arakun,
    Agents,
}

impl Group {
    pub const ALL: [Group; 2] = [Group::Arakun, Group::Agents];

    pub fn title(self) -> SharedString {
        match self {
            // The app's name.
            Group::Arakun => "Arakun".into(),
            Group::Agents => t!("settings-group-agents"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    General,
    Appearance,
    Tabs,
    #[cfg(feature = "bots")]
    Bots,
    Project,
    Branches,
    Privacy,
    Account,
    Keychain,
    Connections,
    GitHub,
    Linear,
    #[cfg(feature = "coderlabs")]
    CoderSpace,
    Shortcuts,
    Claude,
    Codex,
    Droid,
    OpenCode,
    Devin,
    GrokBuild,
    Antigravity,
}

impl Section {
    /// In the order the list shows them, so ↑ and ↓ move down the list.
    pub const ALL: &[Section] = &[
        Section::General,
        Section::Appearance,
        Section::Tabs,
        #[cfg(feature = "bots")]
        Section::Bots,
        Section::Project,
        Section::Branches,
        Section::Privacy,
        Section::Account,
        Section::Keychain,
        Section::Connections,
        Section::GitHub,
        Section::Linear,
        #[cfg(feature = "coderlabs")]
        Section::CoderSpace,
        Section::Shortcuts,
        Section::Claude,
        Section::Codex,
        Section::Droid,
        Section::OpenCode,
        Section::Devin,
        Section::GrokBuild,
        Section::Antigravity,
    ];

    pub fn group(self) -> Group {
        if self.agent().is_some() {
            Group::Agents
        } else {
            Group::Arakun
        }
    }

    /// The agent a section is about; the list shows its logo.
    pub fn agent(self) -> Option<AgentKind> {
        match self {
            Section::Claude => Some(AgentKind::Claude),
            Section::Codex => Some(AgentKind::Codex),
            Section::Droid => Some(AgentKind::Droid),
            Section::OpenCode => Some(AgentKind::OpenCode),
            Section::Devin => Some(AgentKind::Devin),
            Section::GrokBuild => Some(AgentKind::GrokBuild),
            Section::Antigravity => Some(AgentKind::Antigravity),
            _ => None,
        }
    }

    pub fn title(self) -> SharedString {
        self.title_text().get()
    }

    /// The title as `Text`, so the search reads it in English too.
    fn title_text(self) -> Text {
        match self {
            Section::General => Text::Key("settings-section-general"),
            Section::Appearance => Text::Key("settings-section-appearance"),
            Section::Tabs => Text::Key("settings-section-tabs"),
            #[cfg(feature = "bots")]
            Section::Bots => Text::Key("bots-section-title"),
            Section::Project => Text::Key("settings-section-project"),
            Section::Branches => Text::Key("settings-section-branches"),
            Section::Privacy => Text::Key("settings-section-privacy"),
            Section::Account => Text::Key("settings-section-account"),
            Section::Keychain => Text::Key("settings-section-keychain"),
            Section::Connections => Text::Key("settings-section-connections"),
            // l10n: the products' names stay as they are.
            Section::GitHub => Plain("GitHub"),
            Section::Linear => Plain("Linear"),
            #[cfg(feature = "coderlabs")]
            Section::CoderSpace => Plain("CoderSpace"),
            Section::Shortcuts => Text::Key("settings-section-shortcuts"),
            // l10n: the agents' product names stay as they are.
            Section::Claude => Plain("Claude Code"),
            Section::Codex => Plain("Codex"),
            Section::Droid => Plain("Droid"),
            Section::OpenCode => Plain("OpenCode"),
            Section::Devin => Plain("Devin"),
            Section::GrokBuild => Plain("Grok Build"), // l10n: a product name
            Section::Antigravity => Plain("Antigravity"),
        }
    }

    /// The list's icon for a section that is not an agent's.
    pub fn icon(self) -> &'static str {
        match self {
            Section::General => "settings01",
            Section::Appearance => "paint-board",
            Section::Tabs => "dashboard-square01",
            #[cfg(feature = "bots")]
            Section::Bots => "bot",
            Section::Project => "folder01",
            Section::Branches => "git-branch",
            Section::Privacy => "shield-alert",
            Section::Account => "user",
            Section::Keychain => "square-lock02",
            Section::Connections => "link01",
            Section::GitHub => "github",
            Section::Linear => "linear",
            #[cfg(feature = "coderlabs")]
            Section::CoderSpace => "check-list",
            Section::Shortcuts => "keyboard",
            Section::Claude
            | Section::Codex
            | Section::Droid
            | Section::OpenCode
            | Section::Devin
            | Section::GrokBuild
            | Section::Antigravity => "bot",
        }
    }

    pub fn description(self) -> SharedString {
        match self {
            Section::General => t!("settings-section-general-description"),
            Section::Appearance => t!("settings-section-appearance-description"),
            Section::Tabs => t!("settings-section-tabs-description"),
            #[cfg(feature = "bots")]
            Section::Bots => t!("settings-section-bots-description"),
            Section::Project => t!("settings-section-project-description"),
            Section::Branches => t!("settings-section-branches-description"),
            Section::Privacy => t!("settings-section-privacy-description"),
            Section::Account => t!("settings-section-account-description"),
            Section::Keychain => t!("settings-section-keychain-description"),
            Section::Connections => t!("settings-section-connections-description"),
            Section::GitHub => t!("settings-section-github-description"),
            Section::Linear => t!("settings-section-linear-description"),
            #[cfg(feature = "coderlabs")]
            Section::CoderSpace => "Your pending tasks, inside Arakun.".into(),
            Section::Shortcuts => t!("settings-section-shortcuts-description"),
            Section::Claude => t!("settings-section-claude-description"),
            Section::Codex => t!("settings-section-codex-description"),
            Section::Droid if cfg!(feature = "voice") => {
                t!("settings-section-droid-description-voice")
            }
            Section::Droid => t!("settings-section-droid-description"),
            Section::OpenCode => t!("settings-section-opencode-description"),
            Section::Devin => t!("settings-section-devin-description"),
            Section::GrokBuild => t!("settings-section-grok-build-description"),
            Section::Antigravity => t!("settings-section-antigravity-description"),
        }
    }

    /// Words for the parts of a section that are not rows of the registry,
    /// such as an agent's sign-in. Rows carry their own.
    pub fn keywords(self) -> Option<Text> {
        Some(match self {
            Section::Account => Text::Key("settings-section-account-keywords"),
            Section::Keychain => Text::Key("settings-section-keychain-keywords"),
            Section::Connections => Text::Key("settings-section-connections-keywords"),
            Section::GitHub => Text::Key("settings-section-github-keywords"),
            Section::Linear => Text::Key("settings-section-linear-keywords"),
            #[cfg(feature = "coderlabs")]
            Section::CoderSpace => Plain("tasks sign in sign out email"),
            Section::Shortcuts => Text::Key("settings-section-shortcuts-keywords"),
            Section::Claude => Text::Key("settings-section-claude-keywords"),
            Section::Codex => Text::Key("settings-section-codex-keywords"),
            Section::Droid => Text::Key("settings-section-droid-keywords"),
            Section::OpenCode => Text::Key("settings-section-opencode-keywords"),
            Section::Devin => Text::Key("settings-section-devin-keywords"),
            Section::GrokBuild => Text::Key("settings-section-grok-build-keywords"),
            Section::Antigravity => Text::Key("settings-section-antigravity-keywords"),
            _ => return None,
        })
    }

    /// Whether the search `query` (lower case, trimmed) names the section
    /// itself, which shows all of it. Not its description: that mentions
    /// rows, and a search for a row should leave that row alone. The title
    /// and keywords count in the language in use and in English.
    pub fn matches_itself(self, query: &str) -> bool {
        let mut text = both(self.title_text());
        if let Some(k) = self.keywords() {
            text.push(' ');
            text.push_str(&both(k));
        }
        words_in(query, &text.to_lowercase())
    }

    /// Whether the search leaves this section in the list: the section
    /// itself or one of its rows matches.
    pub fn matches(self, query: &str) -> bool {
        query.is_empty()
            || self.matches_itself(query)
            || (self == Section::Connections && names_a_connection(query))
            || ALL
                .iter()
                .any(|e| e.section == self && e.available() && e.matches(query))
    }
}

/// Whether `query` names a connection by its label, which leaves Connections
/// in the list with that row alone.
fn names_a_connection(query: &str) -> bool {
    let registry = crate::connections::registry();
    crate::connections_view::GROUPS.into_iter().any(|g| {
        registry
            .in_group(g)
            .any(|c| crate::connections_view::label_matches(&c.search_text(), query))
    })
}

/// One row of the dialog. The variants are named after what the row sets.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Id {
    Language,
    Arcade,
    Island,
    IslandStays,
    IslandSize,
    IslandPlace,
    IslandFullScreen,
    IslandShrinks,
    Background,
    SidebarViews,
    Notifications,
    Memory,
    AgentNotes,
    Recaps,
    #[cfg(feature = "bots")]
    Bots,
    Checkpoints,
    AutoUpdate,
    Nightly,
    Version,
    LinksInArakun,
    OpenImages,
    TabsPreset,
    SessionsIn,
    BarShows,
    StateMark,
    GroupByProject,
    SortSessions,
    QuietProjects,
    LongTitles,
    AgentSessions,
    SwarmAtOnce,
    SwarmInAll,
    Headlines,
    SessionsButton,
    TabEnvironments,
    SidebarWidth,
    Colors,
    Shape,
    SidebarLook,
    Zoom,
    ReduceMotion,
    SetupScript,
    CheckCommand,
    BaseBranch,
    PassEnv,
    Sandbox,
    ShareAuthorship,
    ProjectKeychain,
    SavedSecrets,
    NameBranches,
    NamingModel,
    ArchiveAfterMerge,
    RemoveOldEnvironments,
    DeleteMergedBranches,
    FreeBuildOutput,
    CleanUpNow,
    RemoveArchivedSessions,
    HideSecrets,
    Redacted,
    DrivePages,
    CrashReports,
    UsageCounts,
    SentLog,
    Feedback,
    Pilot,
    IdleCompaction,
    /// What an agent's new sessions start on.
    DefaultModel(AgentKind),
    #[cfg(feature = "voice")]
    ReadAloud,
    #[cfg(feature = "voice")]
    VoiceTone,
    #[cfg(feature = "voice")]
    VoiceKey,
    #[cfg(feature = "voice")]
    VoiceName,
    #[cfg(feature = "voice")]
    VoiceTest,
}

/// A setting that is on or off, read and written where it is kept. What else
/// has to follow (the island shown, windows redrawn) is the shell's part:
/// `Shell::after_setting`.
#[derive(Clone, Copy)]
pub struct Switch {
    /// What is in use, which is what an environment variable says when one
    /// decides it.
    pub get: fn() -> bool,
    /// What comes back tells whether the change was saved.
    pub set: fn(bool) -> Saving,
    /// The variable that decides it for this run, if one does. Then neither
    /// the dialog nor the palette turns it.
    pub forced: fn() -> Option<Forced>,
}

pub struct Entry {
    pub id: Id,
    /// The element id of its row, and the palette row's id after `setting:`.
    pub key: &'static str,
    pub label: Text,
    /// The hint under the label. A few rows say more, or less, as things
    /// change; this is what the search and the palette read.
    pub hint: Text,
    pub section: Section,
    /// The caption of the card it is in.
    pub card: Text,
    /// Words the search matches besides the label, hint and card, in the
    /// language in use and in English.
    pub keywords: Text,
    /// Set for a plain switch, which the palette turns on and off in place.
    /// Other rows open Settings on them.
    pub switch: Option<Switch>,
}

impl Entry {
    /// "Settings › General › Dynamic Island": where the row is.
    pub fn path(&self) -> String {
        t!(
            "settings-row-path",
            section = self.section.title().to_string(),
            card = self.card.get().to_string()
        )
        .to_string()
    }

    /// In the language in use or in English, so an English word still finds
    /// a translated row.
    pub fn matches(&self, query: &str) -> bool {
        words_in(query, &self.words().to_lowercase())
    }

    /// What the palette finds the row by besides its label: its place and
    /// its words, in the language in use and in English.
    pub fn palette_words(&self) -> String {
        format!("{} {}", self.path(), self.words())
    }

    /// The label, hint, card and keywords in the language in use and in
    /// English.
    fn words(&self) -> String {
        [self.label, self.hint, self.card, self.keywords]
            .map(both)
            .join(" ")
    }

    /// Whether this build has the row at all.
    pub fn available(&self) -> bool {
        match self.id {
            Id::Background => cfg!(target_os = "linux"),
            Id::IslandSize
            | Id::IslandStays
            | Id::IslandPlace
            | Id::IslandFullScreen
            | Id::IslandShrinks => cfg!(windows),
            // Windows has no agent sandbox; the row only says so.
            _ => true,
        }
    }

    pub fn on(&self) -> Option<bool> {
        self.switch.map(|s| (s.get)())
    }

    /// The variable that decides this switch for the run, if one does.
    pub fn forced(&self) -> Option<Forced> {
        self.switch.and_then(|s| (s.forced)())
    }
}

fn words_in(query: &str, text: &str) -> bool {
    query.split_whitespace().all(|w| text.contains(w))
}

/// A text in the language in use, then in English when that differs.
fn both(text: Text) -> String {
    let (here, english) = (text.get(), text.english());
    if here == english {
        here.to_string()
    } else {
        format!("{here} {english}")
    }
}

pub fn entry(id: Id) -> &'static Entry {
    ALL.iter()
        .find(|e| e.id == id)
        .expect("every Id has an entry")
}

/// Turns a switch on or off where it is kept. `None` for a row that isn't
/// one, or one an environment variable decides.
pub fn set(id: Id, on: bool) -> Option<Saving> {
    let e = entry(id);
    if e.forced().is_some() {
        return None;
    }
    let saving = (e.switch?.set)(on);
    crate::telemetry::count(crate::telemetry::Counter::SettingChanged(e.key));
    Some(saving)
}

#[cfg(target_os = "linux")]
fn background_on() -> bool {
    crate::background::enabled()
}
#[cfg(not(target_os = "linux"))]
fn background_on() -> bool {
    false
}
#[cfg(target_os = "linux")]
fn set_background(on: bool) -> Saving {
    crate::background::set_enabled(on);
    Saving::done()
}
#[cfg(not(target_os = "linux"))]
fn set_background(_: bool) -> Saving {
    Saving::done()
}

#[cfg(feature = "voice")]
fn read_aloud() -> bool {
    crate::voice::settings().enabled
}

#[cfg(feature = "voice")]
fn set_read_aloud(on: bool) -> Saving {
    let mut s = crate::voice::settings();
    s.enabled = on;
    crate::voice::store(&s);
    if !on {
        crate::voice::stop();
    }
    Saving::done()
}

fn set_animated(on: bool) -> Saving {
    crate::mascot::set_animated(on);
    Saving::done()
}

use Section as S;

/// A switch no variable decides.
const fn sw(get: fn() -> bool, set: fn(bool) -> Saving) -> Option<Switch> {
    Some(Switch {
        get,
        set,
        forced: || None,
    })
}

/// A switch a variable can decide for the run.
const fn sw_env(
    get: fn() -> bool,
    set: fn(bool) -> Saving,
    forced: fn() -> Option<Forced>,
) -> Option<Switch> {
    Some(Switch { get, set, forced })
}

/// In the order the dialog shows them.
pub static ALL: &[Entry] = &[
    // General
    Entry {
        id: Id::Language,
        key: "set-language",
        label: Text::Key("settings-language-title"),
        hint: Text::Key("settings-language-description"),
        section: S::General,
        card: Text::Key("settings-language-title"),
        keywords: Text::Key("settings-row-language-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Arcade,
        key: "set-arcade",
        label: Text::Key("settings-row-arcade-title"),
        hint: Text::Key("settings-row-arcade-description"),
        section: S::General,
        card: Text::Key("settings-card-general-raccoon"),
        keywords: Text::Key("settings-row-arcade-keywords"),
        switch: sw(crate::mascot::chosen, set_animated),
    },
    Entry {
        id: Id::Island,
        key: "set-island",
        label: Text::Key("settings-row-island-title"),
        hint: Text::Key("settings-row-island-description"),
        section: S::General,
        card: Text::Key("settings-row-island-title"),
        keywords: Text::Key("settings-row-island-keywords"),
        // Three choices, so the palette opens Settings on it.
        switch: None,
    },
    Entry {
        id: Id::IslandStays,
        key: "set-island-stays",
        label: Text::Key("settings-row-island-stays-title"),
        hint: Text::Key("settings-row-island-stays-description"),
        section: S::General,
        card: Text::Key("settings-row-island-title"),
        keywords: Text::Key("settings-row-island-stays-keywords"),
        switch: sw(
            crate::settings::island_stays,
            crate::settings::set_island_stays,
        ),
    },
    Entry {
        id: Id::IslandSize,
        key: "set-island-size",
        label: Text::Key("settings-row-island-size-title"),
        hint: Text::Key("settings-row-island-size-description"),
        section: S::General,
        card: Text::Key("settings-row-island-title"),
        keywords: Text::Key("settings-row-island-size-keywords"),
        // Two sizes, neither of them off.
        switch: None,
    },
    Entry {
        id: Id::IslandPlace,
        key: "set-island-place",
        label: Text::Key("settings-row-island-place-title"),
        hint: Text::Key("settings-row-island-place-description"),
        section: S::General,
        card: Text::Key("settings-row-island-title"),
        keywords: Text::Key("settings-row-island-place-keywords"),
        switch: None,
    },
    Entry {
        id: Id::IslandFullScreen,
        key: "set-island-full-screen",
        label: Text::Key("settings-row-island-full-screen-title"),
        hint: Text::Key("settings-row-island-full-screen-description"),
        section: S::General,
        card: Text::Key("settings-row-island-title"),
        keywords: Text::Key("settings-row-island-full-screen-keywords"),
        switch: sw(
            crate::settings::island_hides_full_screen,
            crate::settings::set_island_hides_full_screen,
        ),
    },
    Entry {
        id: Id::IslandShrinks,
        key: "set-island-shrinks",
        label: Text::Key("settings-row-island-shrinks-title"),
        hint: Text::Key("settings-row-island-shrinks-description"),
        section: S::General,
        card: Text::Key("settings-row-island-title"),
        keywords: Text::Key("settings-row-island-shrinks-keywords"),
        switch: sw(
            crate::settings::island_shrinks,
            crate::settings::set_island_shrinks,
        ),
    },
    Entry {
        id: Id::Background,
        key: "set-background",
        label: Text::Key("settings-row-background-title"),
        hint: Text::Key("settings-row-background-description"),
        section: S::General,
        card: Text::Key("settings-card-general-window"),
        keywords: Text::Key("settings-row-background-keywords"),
        switch: sw(background_on, set_background),
    },
    Entry {
        id: Id::Notifications,
        key: "set-notifications",
        label: Text::Key("settings-row-notifications-title"),
        hint: Text::Key("settings-row-notifications-description"),
        section: S::General,
        card: Text::Key("settings-card-general-notices"),
        keywords: Text::Key("settings-row-notifications-keywords"),
        switch: sw_env(
            crate::settings::notifications,
            crate::settings::set_notifications,
            crate::settings::notifications_forced,
        ),
    },
    Entry {
        id: Id::Memory,
        key: "set-memory",
        label: Text::Key("settings-row-memory-title"),
        hint: Text::Key("settings-row-memory-description"),
        section: S::General,
        card: Text::Key("settings-card-general-agents"),
        keywords: Text::Key("settings-row-memory-keywords"),
        switch: sw_env(
            crate::settings::memory,
            crate::settings::set_memory,
            crate::settings::memory_forced,
        ),
    },
    Entry {
        id: Id::AgentNotes,
        key: "set-agent-notes",
        label: Text::Key("settings-row-agent-notes-title"),
        hint: Text::Key("settings-row-agent-notes-description"),
        section: S::General,
        card: Text::Key("settings-card-general-agents"),
        keywords: Text::Key("settings-row-agent-notes-keywords"),
        switch: sw_env(
            crate::settings::agent_notes,
            crate::settings::set_agent_notes,
            crate::settings::agent_notes_forced,
        ),
    },
    Entry {
        id: Id::Recaps,
        key: "set-recaps",
        label: Text::Key("settings-row-recaps-title"),
        hint: Text::Key("settings-row-recaps-description"),
        section: S::General,
        card: Text::Key("settings-card-general-agents"),
        keywords: Text::Key("settings-row-recaps-keywords"),
        switch: sw(crate::settings::recaps, crate::settings::set_recaps),
    },
    Entry {
        id: Id::SwarmAtOnce,
        key: "set-swarm-at-once",
        label: Text::Key("settings-row-swarm-at-once-title"),
        hint: Text::Key("settings-row-swarm-at-once-description"),
        section: S::General,
        card: Text::Key("settings-card-general-agents"),
        keywords: Text::Key("settings-row-swarm-at-once-keywords"),
        switch: None,
    },
    Entry {
        id: Id::SwarmInAll,
        key: "set-swarm-in-all",
        label: Text::Key("settings-row-swarm-in-all-title"),
        hint: Text::Key("settings-row-swarm-in-all-description"),
        section: S::General,
        card: Text::Key("settings-card-general-agents"),
        keywords: Text::Key("settings-row-swarm-in-all-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Checkpoints,
        key: "set-checkpoints",
        label: Text::Key("settings-row-checkpoints-title"),
        hint: Text::Key("settings-row-checkpoints-description"),
        section: S::General,
        card: Text::Key("settings-card-general-agents"),
        keywords: Text::Key("settings-row-checkpoints-keywords"),
        switch: sw(
            crate::settings::checkpoints,
            crate::settings::set_checkpoints,
        ),
    },
    Entry {
        id: Id::AutoUpdate,
        key: "set-auto-update",
        label: Text::Key("settings-row-auto-update-title"),
        hint: Text::Key("settings-row-auto-update-description"),
        section: S::General,
        card: Text::Key("settings-card-general-updates"),
        keywords: Text::Key("settings-row-auto-update-keywords"),
        switch: sw_env(
            crate::update::automatic,
            crate::update::set_automatic,
            crate::update::forced_off,
        ),
    },
    Entry {
        id: Id::Nightly,
        key: "set-nightly",
        label: Text::Key("settings-row-nightly-title"),
        hint: Text::Key("settings-row-nightly-description"),
        section: S::General,
        card: Text::Key("settings-card-general-updates"),
        keywords: Text::Key("settings-row-nightly-keywords"),
        // It asks first, so it is turned on in the dialog only.
        switch: None,
    },
    Entry {
        id: Id::Version,
        key: "set-update-check",
        label: Text::Key("settings-row-version-title"),
        hint: Text::Key("settings-row-version-description"),
        section: S::General,
        card: Text::Key("settings-card-general-updates"),
        keywords: Text::Key("settings-row-version-keywords"),
        switch: None,
    },
    Entry {
        id: Id::LinksInArakun,
        key: "set-links-in-arakun",
        label: Text::Key("settings-row-links-in-arakun-title"),
        hint: Text::Key("settings-row-links-in-arakun-description"),
        section: S::General,
        card: Text::Key("settings-card-general-links"),
        keywords: Text::Key("settings-row-links-in-arakun-keywords"),
        switch: sw(
            crate::browser::links_in_arakun,
            crate::browser::set_links_in_arakun,
        ),
    },
    Entry {
        id: Id::OpenImages,
        key: "set-open-images",
        label: Text::Key("settings-row-open-images-title"),
        hint: Text::Key("settings-row-open-images-description"),
        section: S::General,
        card: Text::Key("settings-card-general-images"),
        keywords: Text::Key("settings-row-open-images-keywords"),
        switch: None,
    },
    // Appearance
    Entry {
        id: Id::TabsPreset,
        key: "tabs-presets",
        label: Text::Key("settings-row-tabs-preset-title"),
        hint: Text::Key("settings-row-tabs-preset-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-tabs-preset-keywords"),
        switch: None,
    },
    Entry {
        id: Id::SessionsIn,
        key: "tabs-sessions-in",
        label: Text::Key("settings-row-sessions-in-title"),
        hint: Text::Key("settings-row-sessions-in-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-sessions-in-keywords"),
        switch: None,
    },
    Entry {
        id: Id::BarShows,
        key: "tabs-bar-shows",
        label: Text::Key("settings-row-bar-shows-title"),
        hint: Text::Key("settings-row-bar-shows-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-bar-shows-keywords"),
        switch: None,
    },
    Entry {
        id: Id::StateMark,
        key: "tabs-state",
        label: Text::Key("settings-row-state-mark-title"),
        hint: Text::Key("settings-row-state-mark-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-state-mark-keywords"),
        switch: None,
    },
    Entry {
        id: Id::GroupByProject,
        key: "tabs-group",
        label: Text::Key("settings-row-group-by-project-title"),
        hint: Text::Key("settings-row-group-by-project-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-group-by-project-keywords"),
        // Some layouts have no groups; the dialog says when.
        switch: None,
    },
    Entry {
        id: Id::SortSessions,
        key: "tabs-sort",
        label: Text::Key("settings-row-sort-sessions-title"),
        hint: Text::Key("settings-row-sort-sessions-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-sort-sessions-keywords"),
        switch: None,
    },
    Entry {
        id: Id::QuietProjects,
        key: "tabs-quiet",
        label: Text::Key("settings-row-quiet-projects-title"),
        hint: Text::Key("settings-row-quiet-projects-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-quiet-projects-keywords"),
        switch: None,
    },
    Entry {
        id: Id::LongTitles,
        key: "tabs-titles",
        label: Text::Key("settings-row-long-titles-title"),
        hint: Text::Key("settings-row-long-titles-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-long-titles-keywords"),
        switch: None,
    },
    Entry {
        id: Id::AgentSessions,
        key: "tabs-agent-sessions",
        label: Text::Key("settings-row-agent-sessions-title"),
        hint: Text::Key("settings-row-agent-sessions-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-agent-sessions-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Headlines,
        key: "tabs-headlines",
        label: Text::Key("settings-row-headlines-title"),
        hint: Text::Key("settings-row-headlines-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-headlines-keywords"),
        switch: sw(crate::headline::on, crate::headline::set),
    },
    Entry {
        id: Id::SessionsButton,
        key: "tabs-sessions-button",
        label: Text::Key("settings-row-sessions-button-title"),
        hint: Text::Key("settings-row-sessions-button-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-sessions-button-keywords"),
        switch: sw(
            crate::tab_layout::sessions_button,
            crate::tab_layout::set_sessions_button,
        ),
    },
    Entry {
        id: Id::TabEnvironments,
        key: "tabs-environments",
        label: Text::Key("settings-row-tab-environments-title"),
        hint: Text::Key("settings-row-tab-environments-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-tab-environments-keywords"),
        switch: sw(
            crate::tab_layout::environment_names,
            crate::tab_layout::set_environment_names,
        ),
    },
    Entry {
        id: Id::SidebarWidth,
        key: "tabs-sidebar-w",
        label: Text::Key("settings-row-sidebar-width-title"),
        hint: Text::Key("settings-row-sidebar-width-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-tabs-and-sessions"),
        keywords: Text::Key("settings-row-sidebar-width-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Colors,
        key: "set-customize-colors",
        label: Text::Key("settings-row-colors-title"),
        hint: Text::Key("settings-row-colors-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-customize"),
        keywords: Text::Key("settings-row-colors-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Shape,
        key: "set-customize-shape",
        label: Text::Key("settings-row-shape-title"),
        hint: Text::Key("settings-row-shape-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-customize"),
        keywords: Text::Key("settings-row-shape-keywords"),
        switch: None,
    },
    Entry {
        id: Id::SidebarLook,
        key: "set-customize-sidebar",
        label: Text::Key("settings-row-sidebar-look-title"),
        hint: Text::Key("settings-row-sidebar-look-description"),
        section: S::Appearance,
        card: Text::Key("settings-card-appearance-customize"),
        keywords: Text::Key("settings-row-sidebar-look-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Zoom,
        key: "set-zoom",
        label: Text::Key("settings-zoom-title"),
        hint: Text::Key("settings-zoom-description"),
        section: S::Appearance,
        card: Text::Key("settings-appearance-window"),
        keywords: Text::Key("settings-row-zoom-keywords"),
        switch: None,
    },
    Entry {
        id: Id::ReduceMotion,
        key: "set-reduce-motion",
        label: Text::Key("settings-row-reduce-motion-title"),
        hint: Text::Key("settings-row-reduce-motion-description"),
        section: S::Appearance,
        card: Text::Key("settings-appearance-window"),
        keywords: Text::Key("settings-row-reduce-motion-keywords"),
        switch: None,
    },
    // Project
    Entry {
        id: Id::SidebarViews,
        key: "set-sidebar-view",
        label: Text::Key("settings-row-sidebar-views-title"),
        hint: Text::Key("settings-row-sidebar-views-description"),
        section: S::Tabs,
        card: Plain("Arakun"),
        keywords: Text::Key("settings-row-sidebar-views-keywords"),
        switch: None,
    },
    #[cfg(feature = "bots")]
    Entry {
        id: Id::Bots,
        key: "set-bots",
        label: Text::Key("settings-row-bots-title"),
        hint: Text::Key("settings-row-bots-description"),
        section: S::Bots,
        card: Plain("Arakun"),
        keywords: Text::Key("settings-row-bots-keywords"),
        switch: sw(crate::settings::bots, crate::settings::set_bots),
    },
    Entry {
        id: Id::SetupScript,
        key: "set-project-setup",
        label: Text::Key("settings-row-setup-script-title"),
        hint: Text::Key("settings-row-setup-script-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-setup-script-keywords"),
        switch: None,
    },
    Entry {
        id: Id::CheckCommand,
        key: "set-project-check",
        label: Text::Key("settings-row-check-command-title"),
        hint: Text::Key("settings-row-check-command-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-check-command-keywords"),
        switch: None,
    },
    Entry {
        id: Id::BaseBranch,
        key: "set-project-base",
        label: Text::Key("settings-row-base-branch-title"),
        hint: Text::Key("settings-row-base-branch-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-base-branch-keywords"),
        switch: None,
    },
    Entry {
        id: Id::PassEnv,
        key: "set-project-pass-env",
        label: Text::Key("settings-row-pass-env-title"),
        hint: Text::Key("settings-row-pass-env-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-pass-env-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Sandbox,
        key: "set-project-sandbox",
        label: Text::Key("settings-row-sandbox-title"),
        hint: Text::Key("settings-row-sandbox-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-sandbox-keywords"),
        // It belongs to the open project, which the dialog knows.
        switch: None,
    },
    Entry {
        id: Id::ShareAuthorship,
        key: "set-project-share-authorship",
        label: Text::Key("settings-row-share-authorship-title"),
        hint: Text::Key("settings-row-share-authorship-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-share-authorship-keywords"),
        // It belongs to the open project's repository, which the dialog knows.
        switch: None,
    },
    Entry {
        id: Id::ProjectKeychain,
        key: "set-project-keychain",
        label: Text::Key("settings-row-project-keychain-title"),
        hint: Text::Key("settings-row-project-keychain-description"),
        section: S::Project,
        card: Text::Key("settings-card-project-this-project"),
        keywords: Text::Key("settings-row-project-keychain-keywords"),
        // It belongs to the open project, which the dialog knows.
        switch: None,
    },
    Entry {
        id: Id::SavedSecrets,
        key: "set-project-secrets",
        label: Text::Key("settings-row-saved-secrets-title"),
        hint: Text::Key("settings-row-saved-secrets-description"),
        section: S::Project,
        card: Text::Key("settings-row-saved-secrets-title"),
        keywords: Text::Key("settings-row-saved-secrets-keywords"),
        switch: None,
    },
    // Branches
    Entry {
        id: Id::NameBranches,
        key: "set-namer",
        label: Text::Key("settings-row-name-branches-title"),
        hint: Text::Key("settings-row-name-branches-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-naming"),
        keywords: Text::Key("settings-row-name-branches-keywords"),
        switch: None,
    },
    Entry {
        id: Id::NamingModel,
        key: "set-namer-model",
        label: Text::Key("settings-row-naming-model-title"),
        hint: Text::Key("settings-row-naming-model-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-naming"),
        keywords: Text::Key("settings-row-naming-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::ArchiveAfterMerge,
        key: "set-settle-after-merge",
        label: Text::Key("settings-row-archive-after-merge-title"),
        hint: Text::Key("settings-row-archive-after-merge-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-after-merge"),
        keywords: Text::Key("settings-row-archive-after-merge-keywords"),
        switch: sw(crate::settle::on, crate::settle::set),
    },
    Entry {
        id: Id::RemoveOldEnvironments,
        key: "set-env-cleanup",
        label: Text::Key("settings-row-remove-old-environments-title"),
        hint: Text::Key("settings-row-remove-old-environments-hint"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-after-merge"),
        keywords: Text::Key("settings-row-remove-old-environments-keywords"),
        switch: None,
    },
    Entry {
        id: Id::DeleteMergedBranches,
        key: "set-delete-merged-branches",
        label: Text::Key("settings-row-delete-merged-branches-title"),
        hint: Text::Key("settings-row-delete-merged-branches-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-after-merge"),
        keywords: Text::Key("settings-row-delete-merged-branches-keywords"),
        switch: sw(
            crate::cleanup::delete_branches,
            crate::cleanup::set_delete_branches,
        ),
    },
    Entry {
        id: Id::FreeBuildOutput,
        key: "set-free-build-output",
        label: Text::Key("settings-row-free-build-output-title"),
        hint: Text::Key("settings-row-free-build-output-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-after-merge"),
        keywords: Text::Key("settings-row-free-build-output-keywords"),
        switch: None,
    },
    Entry {
        id: Id::CleanUpNow,
        key: "set-clean-up-now",
        label: Text::Key("settings-row-clean-up-now-title"),
        hint: Text::Key("settings-row-clean-up-now-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-after-merge"),
        keywords: Text::Key("settings-row-clean-up-now-keywords"),
        switch: None,
    },
    Entry {
        id: Id::RemoveArchivedSessions,
        key: "set-session-cleanup",
        label: Text::Key("settings-row-remove-archived-sessions-title"),
        hint: Text::Key("settings-row-remove-archived-sessions-description"),
        section: S::Branches,
        card: Text::Key("settings-card-branches-after-merge"),
        keywords: Text::Key("settings-row-remove-archived-sessions-keywords"),
        switch: None,
    },
    // Privacy
    Entry {
        id: Id::HideSecrets,
        key: "set-hide-secrets",
        label: Text::Key("settings-row-hide-secrets-title"),
        hint: Text::Key("settings-row-hide-secrets-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-on-screen"),
        keywords: Text::Key("settings-row-hide-secrets-keywords"),
        switch: sw(
            crate::redact::hides_secrets,
            crate::redact::set_hides_secrets,
        ),
    },
    Entry {
        id: Id::Redacted,
        key: "set-redacted",
        label: Text::Key("settings-row-redacted-title"),
        hint: Text::Key("settings-row-redacted-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-on-screen"),
        keywords: Text::Key("settings-row-redacted-keywords"),
        switch: sw(crate::redact::on, crate::redact::set),
    },
    Entry {
        id: Id::DrivePages,
        key: "set-drive-pages",
        label: Text::Key("settings-row-drive-pages-title"),
        hint: Text::Key("settings-row-drive-pages-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-browser"),
        keywords: Text::Key("settings-row-drive-pages-keywords"),
        switch: sw(crate::page_drive::any_page, crate::page_drive::set_any_page),
    },
    Entry {
        id: Id::CrashReports,
        key: "set-crash-reports",
        label: Text::Key("settings-row-crash-reports-title"),
        hint: Text::Key("settings-row-crash-reports-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-sent-to-arakun"),
        keywords: Text::Key("settings-row-crash-reports-keywords"),
        // An environment variable can decide it; the dialog says which.
        switch: None,
    },
    Entry {
        id: Id::UsageCounts,
        key: "set-usage-counts",
        label: Text::Key("settings-row-usage-counts-title"),
        hint: Text::Key("settings-row-usage-counts-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-sent-to-arakun"),
        keywords: Text::Key("settings-row-usage-counts-keywords"),
        switch: None,
    },
    Entry {
        id: Id::SentLog,
        key: "set-sent-log",
        label: Text::Key("settings-row-sent-log-title"),
        hint: Text::Key("settings-row-sent-log-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-sent-to-arakun"),
        keywords: Text::Key("settings-row-sent-log-keywords"),
        switch: None,
    },
    Entry {
        id: Id::Feedback,
        key: "set-feedback",
        label: Text::Key("settings-row-feedback-title"),
        hint: Text::Key("settings-row-feedback-description"),
        section: S::Privacy,
        card: Text::Key("settings-card-privacy-sent-to-arakun"),
        keywords: Text::Key("settings-row-feedback-keywords"),
        switch: None,
    },
    // Account
    Entry {
        id: Id::Pilot,
        key: "set-pilot",
        label: Plain("arakun-pilot"),
        hint: Text::Key("settings-row-pilot-description"),
        section: S::Account,
        card: Text::Key("settings-card-account-pull-request-agent"),
        keywords: Text::Key("settings-row-pilot-keywords"),
        switch: None,
    },
    // Claude Code
    Entry {
        id: Id::DefaultModel(AgentKind::Claude),
        key: "set-default-model-claude",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::Claude,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::IdleCompaction,
        key: "set-claude-idle-compaction",
        label: Text::Key("settings-row-idle-compaction-title"),
        hint: Text::Key("settings-row-idle-compaction-description"),
        section: S::Claude,
        card: Text::Key("settings-card-claude-context"),
        keywords: Text::Key("settings-row-idle-compaction-keywords"),
        switch: sw(
            crate::settings::claude_idle_compaction,
            crate::settings::set_claude_idle_compaction,
        ),
    },
    // The other agents: only what their new sessions start on
    Entry {
        id: Id::DefaultModel(AgentKind::Codex),
        key: "set-default-model-codex",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::Codex,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::DefaultModel(AgentKind::OpenCode),
        key: "set-default-model-opencode",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::OpenCode,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::DefaultModel(AgentKind::Devin),
        key: "set-default-model-devin",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::Devin,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::DefaultModel(AgentKind::GrokBuild),
        key: "set-default-model-grok-build",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::GrokBuild,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::DefaultModel(AgentKind::Antigravity),
        key: "set-default-model-antigravity",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::Antigravity,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    Entry {
        id: Id::DefaultModel(AgentKind::Droid),
        key: "set-default-model-droid",
        label: Text::Key("settings-row-default-model-title"),
        hint: Text::Key("settings-row-default-model-description"),
        section: S::Droid,
        card: Text::Key("settings-card-agent-new-sessions"),
        keywords: Text::Key("settings-row-default-model-keywords"),
        switch: None,
    },
    // Droid: its questions read aloud (the `voice` feature)
    #[cfg(feature = "voice")]
    Entry {
        id: Id::ReadAloud,
        key: "set-voice",
        label: Text::Key("settings-row-read-aloud-title"),
        hint: Text::Key("settings-row-read-aloud-description"),
        section: S::Droid,
        card: Text::Key("settings-card-droid-read-aloud"),
        keywords: Text::Key("settings-row-read-aloud-keywords"),
        switch: sw(read_aloud, set_read_aloud),
    },
    #[cfg(feature = "voice")]
    Entry {
        id: Id::VoiceTone,
        key: "set-voice-tone",
        label: Text::Key("settings-row-voice-tone-title"),
        hint: Text::Key("settings-row-voice-tone-description"),
        section: S::Droid,
        card: Text::Key("settings-card-droid-read-aloud"),
        keywords: Text::Key("settings-row-voice-tone-keywords"),
        switch: None,
    },
    #[cfg(feature = "voice")]
    Entry {
        id: Id::VoiceKey,
        key: "set-voice-key",
        label: Text::Key("settings-row-voice-key-title"),
        hint: Text::Key("settings-row-voice-key-description"),
        section: S::Droid,
        card: Plain("ElevenLabs"),
        keywords: Text::Key("settings-row-voice-key-keywords"),
        switch: None,
    },
    #[cfg(feature = "voice")]
    Entry {
        id: Id::VoiceName,
        key: "set-voice-id",
        label: Text::Key("settings-row-voice-name-title"),
        hint: Text::Key("settings-row-voice-name-description"),
        section: S::Droid,
        card: Plain("ElevenLabs"),
        keywords: Text::Key("settings-row-voice-name-keywords"),
        switch: None,
    },
    #[cfg(feature = "voice")]
    Entry {
        id: Id::VoiceTest,
        key: "set-voice-test",
        label: Text::Key("settings-row-voice-test-title"),
        hint: Text::Key("settings-row-voice-test-description"),
        section: S::Droid,
        card: Plain("ElevenLabs"),
        keywords: Text::Key("settings-row-voice-test-keywords"),
        switch: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_has_one_entry_with_its_own_key() {
        let mut keys = std::collections::HashSet::new();
        for e in ALL {
            assert_eq!(ALL.iter().filter(|x| x.id == e.id).count(), 1, "{:?}", e.id);
            assert!(keys.insert(e.key), "{} twice", e.key);
            assert!(!e.card.get().is_empty(), "{:?} has no card", e.id);
        }
        // `entry` finds each one.
        for e in ALL {
            assert_eq!(entry(e.id).key, e.key);
        }
    }

    /// The dialog draws cards in registry order; a section's entries in one
    /// run each keep that order readable.
    #[test]
    fn a_section_s_rows_are_together() {
        let mut seen: Vec<Section> = Vec::new();
        for e in ALL {
            if seen.last() != Some(&e.section) {
                assert!(!seen.contains(&e.section), "{:?} split", e.section);
                seen.push(e.section);
            }
        }
    }

    #[test]
    fn paths_name_real_places() {
        assert_eq!(
            entry(Id::Island).path(),
            "Settings › General › Dynamic Island"
        );
        assert_eq!(entry(Id::Arcade).label.get(), "Raccoon animation");
        assert_eq!(entry(Id::DrivePages).section, Section::Privacy);
        #[cfg(feature = "voice")]
        assert_eq!(entry(Id::ReadAloud).section, Section::Droid);
    }

    #[test]
    fn search_finds_settings_where_they_moved() {
        let found = |q: &str| -> Vec<Section> {
            Section::ALL
                .iter()
                .copied()
                .filter(|s| s.matches(q))
                .collect()
        };
        assert!(found("open links").contains(&Section::General));
        assert!(found("external browser").contains(&Section::General));
        assert!(found("branch").contains(&Section::Branches));
        assert!(found("haiku").contains(&Section::Branches));
        assert!(found("archive after merge").contains(&Section::Branches));
        assert!(found("settle threads").contains(&Section::Branches));
        assert!(found("crash").contains(&Section::Privacy));
        assert!(!found("crash").contains(&Section::General));
        assert!(found("update").contains(&Section::General));
        assert!(found("automatic updates").contains(&Section::General));
        assert!(found("redacted").contains(&Section::Privacy));
        assert!(found("stream").contains(&Section::Privacy));
        assert!(found("secrets").contains(&Section::Privacy));
        assert!(found("drive").contains(&Section::Privacy));
        assert!(!found("drive any web page").contains(&Section::General));
        #[cfg(feature = "voice")]
        assert!(found("elevenlabs").contains(&Section::Droid));
        assert!(found("factory").contains(&Section::Droid));
        assert!(found("github").contains(&Section::Account));
        assert!(found("github").contains(&Section::General));
        assert!(found("teams").contains(&Section::Account));
        assert!(found("zoom").contains(&Section::Appearance));
        assert!(found("glass").contains(&Section::Appearance));
        assert!(found("check command").contains(&Section::Project));
        assert!(found("setup script").contains(&Section::Project));
        assert!(found("saved secrets").contains(&Section::Project));
        assert!(found("gh_token").contains(&Section::Project));
        assert!(found("replace").contains(&Section::Project));
        assert!(found("island").contains(&Section::General));
        assert!(found("posthog").contains(&Section::Tabs));
        assert!(found("optional tabs").contains(&Section::Tabs));
        assert!(!found("optional tabs").contains(&Section::General));
        assert!(found("notifications").contains(&Section::General));
        assert!(found("memory").contains(&Section::General));
        assert!(found("system prompt").contains(&Section::General));
        assert!(found("pilot").contains(&Section::Account));
        assert!(found("connections").contains(&Section::Connections));
        assert!(found("sign in").contains(&Section::Connections));
        assert!(found("install").contains(&Section::Connections));
        // A connection's name finds the section, with that row alone.
        assert!(found("cursor").contains(&Section::Connections));
        assert!(!Section::Connections.matches_itself("cursor"));
        assert!(found("grok").contains(&Section::Connections));
        assert!(!found("zzz-nothing").contains(&Section::Connections));
        assert_eq!(found("").len(), Section::ALL.len());
        assert!(found("zzz-nothing").is_empty());
    }

    /// Search narrows a section to its rows: "island" leaves the island's
    /// card in General, not the updates.
    #[test]
    fn search_filters_rows() {
        let rows: Vec<Id> = ALL
            .iter()
            .filter(|e| e.matches("island"))
            .map(|e| e.id)
            .collect();
        assert!(rows.contains(&Id::Island));
        assert!(!rows.contains(&Id::AutoUpdate));
        assert!(!Section::General.matches_itself("island"));
        assert!(!Section::Appearance.matches_itself("zoom"));
    }

    /// Keywords come from `locales/`, and their English counts whatever the
    /// language: an English word still finds a translated row or section.
    #[test]
    fn english_keywords_match() {
        assert!(both(entry(Id::Arcade).keywords).contains("mascot"));
        assert!(entry(Id::Arcade).matches("mascot"));
        assert!(entry(Id::Language).matches("locale"));
        assert!(Section::Claude.matches_itself("anthropic"));
        assert!(Section::Shortcuts.matches_itself("hotkeys"));
        assert!(Section::Shortcuts.matches_itself("keyboard shortcuts"));
        assert!(Section::General.keywords().is_none());
        // Every keyword key resolves, so none shows as its key.
        for e in ALL {
            if let Text::Key(k) = e.keywords {
                assert_ne!(e.keywords.english(), k, "{k} is not in en.arb");
            }
        }
    }
}
