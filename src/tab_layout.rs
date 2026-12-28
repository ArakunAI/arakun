//! How sessions and tabs show: in the sidebar as a tree, in the title bar as
//! tabs, or both (Settings › Appearance › Tabs and sessions). Three presets
//! set every option at once; each option can then be changed alone. Kept in
//! `state.json` as `tabs`.

use std::sync::{Mutex, PoisonError};

use gpui::SharedString;
use serde::{Deserialize, Serialize};

use crate::t;

/// Where every session of every project is listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionsIn {
    /// A tree in the sidebar, grouped by project.
    #[default]
    Sidebar,
    /// Only the tabs in the title bar, with the sidebar's projects and
    /// environments as they were before the tree.
    TitleBar,
    Both,
}

/// Which tabs the title bar holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarShows {
    /// Only the sessions pinned to it, from any project.
    #[default]
    Pinned,
    /// The open tabs of the project on screen.
    Project,
    /// Every open tab, of every project, in one row.
    AllOpen,
}

/// How a working, waiting or failed session shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateMark {
    /// A mark of its own shape for each state.
    #[default]
    Icon,
    /// A colored dot.
    Dot,
    /// The state in a word.
    Word,
}

/// What the sidebar tree does with a project that has nothing running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quiet {
    Open,
    #[default]
    Folded,
    Hidden,
}

impl Quiet {
    /// The same in a profile, whose projects the person picked: none hides.
    pub fn in_profile(self) -> Self {
        match self {
            Self::Hidden => Self::Folded,
            other => other,
        }
    }
}

/// The order of the sessions in the sidebar tree, within each project or,
/// without project headings, across all of them. The state file keeps the
/// names these orders had first: a build that meets a name it doesn't know
/// can't read the file at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    /// The session that moved last on top, whether its agent or the user
    /// moved it.
    #[default]
    #[serde(rename = "latest")]
    Recent,
    /// By title, A to Z.
    #[serde(rename = "title")]
    Name,
    /// The order the user drags the sessions into (`Project::session_order`).
    /// It starts as the projects list shows them, environment by environment,
    /// which is what this order was before it could be dragged.
    #[serde(rename = "environment")]
    Manual,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Recent, Sort::Name, Sort::Manual];

    pub fn label(self) -> SharedString {
        match self {
            Sort::Recent => t!("tab-layout-sort-recent"),
            Sort::Name => t!("tab-layout-sort-name"),
            Sort::Manual => t!("tab-layout-sort-manual"),
        }
    }

    /// What the order does, beside its name in the tree's menu.
    pub fn hint(self) -> SharedString {
        match self {
            Sort::Recent => t!("tab-layout-sort-recent-hint"),
            Sort::Name => t!("tab-layout-sort-name-hint"),
            Sort::Manual => t!("tab-layout-sort-manual-hint"),
        }
    }

    /// Whether the sessions with an open tab go above the rest, a rule
    /// between them. Manual leaves every session where the user put it.
    pub fn open_tabs_first(self) -> bool {
        match self {
            Sort::Recent | Sort::Name => true,
            Sort::Manual => false,
        }
    }
}

/// How a title too long for its row shows in the sidebar. Tabs always cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LongTitles {
    #[default]
    Cut,
    TwoLines,
}

/// A starting point that sets every option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Sessions in the sidebar, pinned tabs in the bar.
    Focused,
    /// Every open tab in one row, as before the sidebar tree.
    Classic,
    /// Every project open, every tab in the bar.
    Everything,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Focused, Preset::Classic, Preset::Everything];

    pub fn label(self) -> SharedString {
        match self {
            Preset::Focused => t!("tab-layout-preset-focused"),
            Preset::Classic => t!("tab-layout-preset-classic"),
            Preset::Everything => t!("tab-layout-preset-everything"),
        }
    }

    pub fn blurb(self) -> SharedString {
        match self {
            Preset::Focused => t!("tab-layout-preset-focused-blurb"),
            Preset::Classic => t!("tab-layout-preset-classic-blurb"),
            Preset::Everything => t!("tab-layout-preset-everything-blurb"),
        }
    }

    pub fn layout(self) -> TabLayout {
        match self {
            Preset::Focused => TabLayout {
                sessions_in: SessionsIn::Sidebar,
                bar_shows: BarShows::Pinned,
                state: StateMark::Icon,
                group: true,
                quiet: Quiet::Folded,
                titles: LongTitles::Cut,
                sort: Sort::Recent,
            },
            Preset::Classic => TabLayout {
                sessions_in: SessionsIn::TitleBar,
                bar_shows: BarShows::AllOpen,
                state: StateMark::Icon,
                group: true,
                quiet: Quiet::Open,
                titles: LongTitles::Cut,
                sort: Sort::Recent,
            },
            Preset::Everything => TabLayout {
                sessions_in: SessionsIn::Both,
                bar_shows: BarShows::AllOpen,
                state: StateMark::Icon,
                group: true,
                quiet: Quiet::Open,
                titles: LongTitles::Cut,
                sort: Sort::Recent,
            },
        }
    }

    /// The sidebar width a preset asks for at least, in points: the tree
    /// needs about 240 to show a title and its state. `None` leaves the
    /// width as it is.
    pub fn min_sidebar_w(self) -> Option<f32> {
        match self {
            Preset::Focused | Preset::Everything => Some(SIDEBAR_W),
            Preset::Classic => None,
        }
    }
}

/// The sidebar width the tree is drawn for.
pub const SIDEBAR_W: f32 = 248.;

/// An option of the Tabs and sessions settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opt {
    Group,
    Sort,
    Quiet,
    Titles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabLayout {
    pub sessions_in: SessionsIn,
    pub bar_shows: BarShows,
    pub state: StateMark,
    /// Each project heads its own sessions in the tree.
    pub group: bool,
    pub quiet: Quiet,
    pub titles: LongTitles,
    pub sort: Sort,
}

impl Default for TabLayout {
    fn default() -> Self {
        Preset::Focused.layout()
    }
}

impl TabLayout {
    /// The layout for a state without this setting. A new install (no state
    /// file) starts on Focused. Someone who already used Arakun keeps the
    /// one row of tabs they know, and finds Focused in Settings.
    pub fn for_state_without_it(existing: bool) -> Self {
        if existing {
            Preset::Classic.layout()
        } else {
            Preset::Focused.layout()
        }
    }

    /// The preset this layout is, if it is one.
    pub fn preset(&self) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.layout() == *self)
    }

    /// Whether the sidebar shows the tree of sessions.
    pub fn tree(&self) -> bool {
        self.sessions_in != SessionsIn::TitleBar
    }

    /// Whether the title bar holds only pinned sessions.
    pub fn pinned_bar(&self) -> bool {
        self.bar_shows == BarShows::Pinned
    }

    /// Whether `opt` means something with the other options as they are.
    /// With sessions only in the title bar there is no tree to group, fold
    /// or wrap, and nothing to pin from; without groups nothing folds.
    pub fn applies(&self, opt: Opt) -> bool {
        match opt {
            Opt::Group | Opt::Sort | Opt::Titles => self.tree(),
            Opt::Quiet => self.tree() && self.group,
        }
    }

    /// This layout where the sidebar groups the projects in profiles: each
    /// project heads its own sessions, and none hides.
    pub fn in_profiles(mut self) -> Self {
        self.group = true;
        self.quiet = self.quiet.in_profile();
        self
    }

    /// Whether `bar` can be chosen with the other options as they are.
    pub fn allows_bar(&self, bar: BarShows) -> bool {
        bar != BarShows::Pinned || self.tree()
    }

    /// This layout with one option changed, kept sensible: moving sessions
    /// out of the sidebar can't leave a bar of pinned tabs nobody can pin to.
    pub fn with(mut self, change: impl FnOnce(&mut TabLayout)) -> Self {
        change(&mut self);
        if !self.allows_bar(self.bar_shows) {
            self.bar_shows = BarShows::AllOpen;
        }
        self
    }
}

static CURRENT: Mutex<Option<TabLayout>> = Mutex::new(None);

/// The layout in use.
pub fn current() -> TabLayout {
    CURRENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .unwrap_or_default()
}

/// Uses `layout`, made sensible first: a file edited by hand, or written by
/// another version, may hold a combination the settings rule out.
pub fn set(layout: TabLayout) {
    *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = Some(layout.with(|_| {}));
}

/// Whether the title bar has the Sessions button while the sidebar is
/// hidden. Not part of a preset: it lives in `settings.json`, beside the
/// options no preset sets.
pub fn sessions_button() -> bool {
    crate::settings::read(|s| s.general.sessions_button)
}

pub fn set_sessions_button(on: bool) -> crate::settings::Saving {
    crate::settings::change(|s| s.general.sessions_button = on)
}

/// Whether the title bar names the environment before the first of its tabs,
/// when it has tabs of several.
pub fn environment_names() -> bool {
    crate::settings::read(|s| s.general.tab_environments)
}

pub fn set_environment_names(on: bool) -> crate::settings::Saving {
    crate::settings::change(|s| s.general.tab_environments = on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_preset_is_found_again() {
        for p in Preset::ALL {
            assert_eq!(p.layout().preset(), Some(p));
        }
        let mine = Preset::Focused.layout().with(|l| l.state = StateMark::Word);
        assert_eq!(mine.preset(), None);
    }

    #[test]
    fn classic_is_the_strip_from_before() {
        let c = Preset::Classic.layout();
        assert!(!c.tree());
        assert_eq!(c.bar_shows, BarShows::AllOpen);
        assert!(Preset::Focused.layout().tree());
        assert!(Preset::Everything.layout().tree());
    }

    #[test]
    fn old_state_files_keep_the_strip_and_new_ones_get_focused() {
        assert_eq!(
            TabLayout::for_state_without_it(true).preset(),
            Some(Preset::Classic)
        );
        assert_eq!(
            TabLayout::for_state_without_it(false).preset(),
            Some(Preset::Focused)
        );
        // Set by hand to a pinned bar with nothing to pin from: `set` makes
        // it sensible the way `with` does, so the bar shows every open tab.
        let by_hand = TabLayout {
            sessions_in: SessionsIn::TitleBar,
            ..Preset::Focused.layout()
        };
        assert_eq!(by_hand.with(|_| {}).bar_shows, BarShows::AllOpen);
        // A file that has the setting reads it; a field it lacks takes Focused's.
        let read: TabLayout = serde_json::from_str(r#"{"bar_shows":"project"}"#).unwrap();
        assert_eq!(read.bar_shows, BarShows::Project);
        assert_eq!(read.sessions_in, SessionsIn::Sidebar);
        // A file from before sorting puts the latest session on top.
        assert_eq!(read.sort, Sort::Recent);
    }

    #[test]
    fn options_without_a_tree_are_off() {
        let bar_only = Preset::Focused
            .layout()
            .with(|l| l.sessions_in = SessionsIn::TitleBar);
        // Nothing to pin from: the bar shows every open tab instead.
        assert_eq!(bar_only.bar_shows, BarShows::AllOpen);
        assert!(!bar_only.allows_bar(BarShows::Pinned));
        assert!(!bar_only.applies(Opt::Group));
        assert!(!bar_only.applies(Opt::Quiet));
        assert!(!bar_only.applies(Opt::Titles));
        assert!(!bar_only.applies(Opt::Sort));

        let flat = Preset::Focused.layout().with(|l| l.group = false);
        assert!(flat.applies(Opt::Titles));
        assert!(!flat.applies(Opt::Quiet));
        assert!(Preset::Focused.layout().applies(Opt::Quiet));
    }

    #[test]
    fn projects_in_profiles_have_headings_and_none_hides() {
        let flat = Preset::Focused.layout().with(|l| {
            l.group = false;
            l.quiet = Quiet::Hidden;
            l.sort = Sort::Name;
        });
        let shown = flat.in_profiles();
        assert!(shown.group && shown.applies(Opt::Quiet));
        assert_eq!((shown.quiet, shown.sort), (Quiet::Folded, Sort::Name));
        let open = flat.with(|l| l.quiet = Quiet::Open).in_profiles();
        assert_eq!(open.quiet, Quiet::Open);
    }

    #[test]
    fn the_orders_keep_the_names_the_state_file_already_holds() {
        let read = |name: &str| -> Sort {
            serde_json::from_str::<TabLayout>(&format!(r#"{{"sort":"{name}"}}"#))
                .unwrap()
                .sort
        };
        assert_eq!(read("latest"), Sort::Recent);
        assert_eq!(read("title"), Sort::Name);
        assert_eq!(read("environment"), Sort::Manual);
        // And writes them back the same, for a build from before the menu.
        for (sort, name) in [
            (Sort::Recent, "latest"),
            (Sort::Name, "title"),
            (Sort::Manual, "environment"),
        ] {
            assert_eq!(serde_json::to_value(sort).unwrap(), name);
        }
        assert_eq!(Sort::default(), Sort::Recent);
    }

    #[test]
    fn every_order_has_a_name_and_a_hint_for_the_menu() {
        let labels: Vec<_> = Sort::ALL.into_iter().map(Sort::label).collect();
        assert_eq!(labels, ["Recent", "Name", "Manual"]);
        assert!(Sort::ALL.into_iter().all(|s| !s.hint().is_empty()));
    }

    #[test]
    fn only_the_orders_that_move_sessions_put_open_tabs_first() {
        assert!(Sort::Recent.open_tabs_first());
        assert!(Sort::Name.open_tabs_first());
        assert!(!Sort::Manual.open_tabs_first());
    }
}
