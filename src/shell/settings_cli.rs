//! `arakun settings`: the rows of Settings by name, so an agent or a script
//! reads and changes them as the dialog does. A row's name is its key in the
//! registry without `set-`, which is also what the palette calls it. The look
//! (Customize) is in [`super::settings_look`].
//!
//! A change goes the way a click in the dialog goes, so the window follows at
//! once. The rows that limit what agents do or see, or record what the user
//! agreed to, are read here and changed only in the dialog ([`guarded`]).

use std::path::Path;

use gpui::{Context, Window};

use super::Shell;
use super::settings_look::LookRow;
use crate::control::{Reply, Request};
use crate::settings_registry::{self as reg, Id};
use crate::sidebar::View;
use crate::tab_layout::{
    self, BarShows, LongTitles, Opt, Preset, Quiet, SessionsIn, Sort, StateMark,
};
use crate::ui::motion::Reduce;

/// What a switch takes.
const SWITCH: &str = "on | off";
/// What a row of free text takes.
const TEXT: &str = "text, \"\" for none";
/// The name of a tab's row is this and the tab's name.
const VIEW: &str = "sidebar-view-";
/// The sidebar widths the dialog's slider reaches, in points.
const SIDEBAR_W: (u32, u32) = (160, 320);

const PRESETS: &[(&str, Preset)] = &[
    ("focused", Preset::Focused),
    ("classic", Preset::Classic),
    ("everything", Preset::Everything),
];
const SESSIONS_IN: &[(&str, SessionsIn)] = &[
    ("sidebar", SessionsIn::Sidebar),
    ("title-bar", SessionsIn::TitleBar),
    ("both", SessionsIn::Both),
];
const BAR_SHOWS: &[(&str, BarShows)] = &[
    ("pinned", BarShows::Pinned),
    ("project", BarShows::Project),
    ("all-open", BarShows::AllOpen),
];
const STATE: &[(&str, StateMark)] = &[
    ("icon", StateMark::Icon),
    ("dot", StateMark::Dot),
    ("word", StateMark::Word),
];
const SORT: &[(&str, Sort)] = &[
    ("recent", Sort::Recent),
    ("name", Sort::Name),
    ("manual", Sort::Manual),
];
const QUIET: &[(&str, Quiet)] = &[
    ("open", Quiet::Open),
    ("folded", Quiet::Folded),
    ("hidden", Quiet::Hidden),
];
const TITLES: &[(&str, LongTitles)] = &[
    ("cut", LongTitles::Cut),
    ("two-lines", LongTitles::TwoLines),
];
const MOTION: &[(&str, Reduce)] = &[
    ("system", Reduce::System),
    ("on", Reduce::On),
    ("off", Reduce::Off),
];
const NAMERS: &[(&str, crate::env_name::Choice)] = &[
    ("session", crate::env_name::Choice::Session),
    ("off", crate::env_name::Choice::Off),
    ("claude", crate::env_name::Choice::Claude),
    ("droid", crate::env_name::Choice::Droid),
];
#[cfg(feature = "voice")]
const TONES: &[(&str, crate::voice::Tone)] = &[
    ("expressive", crate::voice::Tone::Expressive),
    ("balanced", crate::voice::Tone::Balanced),
    ("calm", crate::voice::Tone::Calm),
];

/// A row as `arakun settings ls` prints it.
struct Row {
    name: String,
    value: String,
    takes: String,
    /// "Appearance: Zoom", in English like the rest of the command line.
    place: String,
    guarded: bool,
}

/// What a name stands for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Row(Id),
    /// One of the optional tabs, which share a registry row.
    View(View),
    /// A choice in Customize.
    Look(LookRow),
}

/// The rows only the user changes: they limit what agents do or see, or
/// record what the user agreed to send. The dialog also asks before it turns
/// nightly builds on.
fn guarded(id: Id) -> bool {
    matches!(
        id,
        Id::Sandbox
            | Id::PassEnv
            | Id::DrivePages
            | Id::HideSecrets
            | Id::Redacted
            | Id::CrashReports
            | Id::UsageCounts
            | Id::Nightly
    )
}

fn name_of(id: Id) -> &'static str {
    let key = reg::entry(id).key;
    key.strip_prefix("set-").unwrap_or(key)
}

fn view_name(view: View) -> String {
    format!("{VIEW}{}", view.id().to_lowercase().replace(' ', "-"))
}

/// The row or tab `name` stands for; the registry's own key works too.
fn target(name: &str) -> Option<Target> {
    let name = name.strip_prefix("set-").unwrap_or(name);
    if let Some(view) = View::OPTIONAL.iter().find(|v| view_name(**v) == name) {
        return Some(Target::View(*view));
    }
    if let Some(row) = LookRow::named(name) {
        return Some(Target::Look(row));
    }
    reg::ALL
        .iter()
        .find(|e| e.available() && e.id != Id::SidebarViews && name_of(e.id) == name)
        .map(|e| Target::Row(e.id))
}

pub(super) fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

pub(super) fn switch(value: &str) -> Result<bool, String> {
    match value {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        _ => Err(format!("takes {SWITCH}, not {value:?}")),
    }
}

pub(super) fn words<T>(all: &[(&'static str, T)]) -> String {
    all.iter().map(|(w, _)| *w).collect::<Vec<_>>().join(" | ")
}

pub(super) fn word<T: PartialEq>(all: &[(&'static str, T)], value: &T) -> String {
    all.iter()
        .find(|(_, v)| v == value)
        .map_or_else(String::new, |(w, _)| (*w).to_string())
}

pub(super) fn pick<T: Copy>(all: &[(&'static str, T)], value: &str) -> Result<T, String> {
    all.iter()
        .find(|(w, _)| *w == value)
        .map(|(_, v)| *v)
        .ok_or_else(|| format!("takes {}, not {value:?}", words(all)))
}

/// A whole number from `min` to `max`; a `%` or `px` after it is fine.
pub(super) fn number(value: &str, (min, max): (u32, u32)) -> Result<u32, String> {
    value
        .trim_end_matches('%')
        .trim_end_matches("px")
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("takes a number from {min} to {max}, not {value:?}"))
}

fn days_takes(choices: &[u16]) -> String {
    let days: Vec<String> = choices
        .iter()
        .map(|d| if *d == 0 { "off".into() } else { d.to_string() })
        .collect();
    format!("{} (days)", days.join(" | "))
}

/// One of the dialog's choices of days; `off` is 0.
fn days(value: &str, choices: &[u16]) -> Result<u16, String> {
    let n = match value {
        "off" => Some(0),
        _ => value.trim_end_matches('d').parse::<u16>().ok(),
    };
    n.filter(|n| choices.contains(n))
        .ok_or_else(|| format!("takes {}, not {value:?}", days_takes(choices)))
}

fn days_word(days: Option<u16>) -> String {
    days.map_or_else(|| "off".into(), |d| d.to_string())
}

fn env_cleanup_choices() -> Vec<u16> {
    crate::cleanup::CHOICES
        .iter()
        .map(|d| u16::from(*d))
        .collect()
}

fn languages() -> Vec<String> {
    std::iter::once("system".to_string())
        .chain(crate::l10n::languages())
        .collect()
}

/// Why `opt` can't be set with the other options as they are, as the dialog
/// dims it.
fn applies(layout: &tab_layout::TabLayout, opt: Opt) -> Result<(), String> {
    if layout.applies(opt) {
        return Ok(());
    }
    Err(if layout.tree() {
        "it does nothing while tabs-group is off"
    } else {
        "it does nothing while tabs-sessions-in is title-bar"
    }
    .into())
}

impl Shell {
    /// `arakun settings ls|get|set`.
    pub(super) fn settings_command(
        &mut self,
        req: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let env = self.command_env(req);
        let arg = |i: usize| req.args.get(i).map_or("", String::as_str);
        match arg(0) {
            "ls" => {
                let query = req.args[1..].join(" ").to_lowercase();
                let rows = self.setting_rows(env.as_deref(), &query, cx);
                if rows.is_empty() {
                    return Reply::err(format!("no setting matches {query:?}"));
                }
                Reply::ok(table(&rows))
            }
            "get" => match self.setting_row(arg(1), env.as_deref(), cx) {
                Ok(row) => Reply::ok(row.value),
                Err(e) => Reply::err(e),
            },
            "set" => {
                let name = arg(1);
                match self.set_setting(name, arg(2), env.as_deref(), window, cx) {
                    Ok(()) => {
                        self.settings_dialog_follows(cx);
                        cx.notify();
                        match self.setting_row(name, env.as_deref(), cx) {
                            Ok(row) => {
                                Reply::ok(format!("{} = {}", row.name, clipped(shown(&row.value))))
                            }
                            Err(e) => Reply::err(e),
                        }
                    }
                    Err(e) => Reply::err(format!("{name}: {e}")),
                }
            }
            other => Reply::err(format!("unknown settings command {other:?}")),
        }
    }

    /// The rows `query` finds, in the dialog's order; all of them without one.
    fn setting_rows(&self, env: Option<&Path>, query: &str, cx: &gpui::App) -> Vec<Row> {
        let found = |name: &str, e: &reg::Entry| {
            query.is_empty()
                || query.split_whitespace().all(|w| name.contains(w))
                || e.matches(query)
        };
        let mut rows = Vec::new();
        for e in reg::ALL.iter().filter(|e| e.available()) {
            if e.id == Id::SidebarViews {
                rows.extend(
                    View::OPTIONAL
                        .iter()
                        .filter(|v| found(&view_name(**v), e))
                        .map(|v| self.view_row(*v, cx)),
                );
            } else if found(name_of(e.id), e)
                && let Some(row) = self.entry_row(e.id, env, cx)
            {
                rows.push(row);
            }
            rows.extend(
                LookRow::ALL
                    .into_iter()
                    .filter(|r| r.under() == e.id)
                    .filter(|r| {
                        query.is_empty()
                            || query.split_whitespace().all(|w| {
                                r.name().contains(w) || r.place().to_lowercase().contains(w)
                            })
                    })
                    .map(|r| self.look_row(r, cx)),
            );
        }
        rows
    }

    fn setting_row(&self, name: &str, env: Option<&Path>, cx: &gpui::App) -> Result<Row, String> {
        let unknown = || format!("no setting is named {name:?}; arakun settings ls lists them");
        match target(name).ok_or_else(unknown)? {
            Target::View(view) => Ok(self.view_row(view, cx)),
            Target::Look(row) => Ok(self.look_row(row, cx)),
            Target::Row(id) => self.entry_row(id, env, cx).ok_or_else(|| {
                if reg::entry(id).section == reg::Section::Project {
                    format!("{name} is a project's, and this folder is in none Arakun keeps here")
                } else {
                    unknown()
                }
            }),
        }
    }

    fn view_row(&self, view: View, cx: &gpui::App) -> Row {
        Row {
            name: view_name(view),
            value: on_off(self.views.extensions.read(cx).shows(view)),
            takes: SWITCH.into(),
            place: format!("Tabs: {}", view.id()),
            guarded: false,
        }
    }

    fn look_row(&self, row: LookRow, cx: &gpui::App) -> Row {
        let (value, takes) = self.look_value(row, cx);
        Row {
            name: row.name().into(),
            value,
            takes,
            place: row.place().into(),
            guarded: false,
        }
    }

    fn entry_row(&self, id: Id, env: Option<&Path>, cx: &gpui::App) -> Option<Row> {
        let e = reg::entry(id);
        let (value, takes) = self.setting_value(id, env, cx)?;
        Some(Row {
            name: name_of(id).into(),
            value,
            takes,
            place: format!("{}: {}", e.section.english(), e.label.english()),
            guarded: guarded(id),
        })
    }

    /// The project a command's folder is in, when its commands are kept here:
    /// a project on a server keeps its own.
    fn local_project(&self, env: Option<&Path>) -> Option<&crate::model::Project> {
        self.project_of_env(env?).filter(|p| !p.is_remote())
    }

    /// What a row holds and what it takes; `None` for a row that holds
    /// nothing (a button), and for a project's row outside a project.
    fn setting_value(
        &self,
        id: Id,
        env: Option<&Path>,
        _cx: &gpui::App,
    ) -> Option<(String, String)> {
        let layout = tab_layout::current();
        let text = |t: Option<&String>| (t.cloned().unwrap_or_default(), TEXT.to_string());
        Some(match id {
            Id::Language => (
                crate::l10n::choice().unwrap_or_else(|| "system".into()),
                languages().join(" | "),
            ),
            Id::Nightly => (
                on_off(crate::update::channel() == crate::settings::Channel::Nightly),
                SWITCH.into(),
            ),
            Id::TabsPreset => (
                layout
                    .preset()
                    .map_or_else(|| "custom".into(), |p| word(PRESETS, &p)),
                words(PRESETS),
            ),
            Id::SessionsIn => (word(SESSIONS_IN, &layout.sessions_in), words(SESSIONS_IN)),
            Id::BarShows => (word(BAR_SHOWS, &layout.bar_shows), words(BAR_SHOWS)),
            Id::StateMark => (word(STATE, &layout.state), words(STATE)),
            Id::GroupByProject => (on_off(layout.group), SWITCH.into()),
            Id::SortSessions => (word(SORT, &layout.sort), words(SORT)),
            Id::QuietProjects => (word(QUIET, &layout.quiet), words(QUIET)),
            Id::LongTitles => (word(TITLES, &layout.titles), words(TITLES)),
            Id::SidebarWidth => (
                format!("{:.0}", self.rail.width),
                format!("{} to {}", SIDEBAR_W.0, SIDEBAR_W.1),
            ),
            Id::Zoom => (
                crate::ui_zoom::pct().to_string(),
                format!(
                    "{} to {} (percent)",
                    crate::ui_zoom::MIN,
                    crate::ui_zoom::MAX
                ),
            ),
            Id::ReduceMotion => (word(MOTION, &crate::ui::motion::choice()), words(MOTION)),
            Id::SetupScript => text(self.local_project(env)?.setup.as_ref()),
            Id::CheckCommand => text(self.local_project(env)?.check.as_ref()),
            Id::BaseBranch => text(self.local_project(env)?.base.as_ref()),
            Id::PassEnv => (
                self.local_project(env)?.pass_env.join(" "),
                "names, separated by spaces".into(),
            ),
            Id::Sandbox => (on_off(self.local_project(env)?.sandbox), SWITCH.into()),
            Id::NameBranches => (
                word(NAMERS, &crate::env_name::namer().choice),
                words(NAMERS),
            ),
            Id::NamingModel => (crate::env_name::namer().model, "a model's id".into()),
            Id::RemoveOldEnvironments => (
                days_word(crate::cleanup::days().map(u16::from)),
                days_takes(&env_cleanup_choices()),
            ),
            Id::RemoveArchivedSessions => (
                days_word(crate::cleanup::session_days()),
                days_takes(&crate::cleanup::SESSION_CHOICES),
            ),
            Id::CrashReports => (on_off(crate::telemetry::effective().crashes), SWITCH.into()),
            Id::UsageCounts => (on_off(crate::telemetry::effective().usage), SWITCH.into()),
            #[cfg(feature = "voice")]
            Id::VoiceTone => (word(TONES, &crate::voice::settings().tone), words(TONES)),
            #[cfg(feature = "voice")]
            Id::VoiceName => (
                crate::voice::settings().voice_id,
                "an ElevenLabs voice id, \"\" for the default".into(),
            ),
            _ => (on_off(reg::entry(id).on()?), SWITCH.into()),
        })
    }

    fn set_setting(
        &mut self,
        name: &str,
        value: &str,
        env: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let id = match target(name) {
            Some(Target::View(view)) => {
                let on = switch(value)?;
                self.views
                    .extensions
                    .update(cx, |v, cx| v.set_view(view, on, cx));
                return Ok(());
            }
            Some(Target::Look(row)) => return self.set_look(row, value, window, cx),
            Some(Target::Row(id)) => id,
            None => return Err("no setting has that name; arakun settings ls lists them".into()),
        };
        let e = reg::entry(id);
        // Before the value is read: what it would take says nothing here.
        if self.setting_value(id, env, cx).is_none() {
            return Err(if e.section == reg::Section::Project {
                "it is a project's, and this folder is in none Arakun keeps here".into()
            } else {
                "it holds no value to set".into()
            });
        }
        if guarded(id) {
            return Err(format!(
                "only the user changes it, in Settings › {} › {}",
                e.section.english(),
                e.label.english()
            ));
        }
        if e.switch.is_some() {
            let on = switch(value)?;
            if let Some(forced) = e.forced() {
                return Err(format!("{} decides it for this run", forced.var));
            }
            // A failed save is logged; the value is in use either way.
            drop(reg::set(id, on));
            self.after_setting(id, window, cx);
            return Ok(());
        }
        let layout = tab_layout::current();
        match id {
            Id::Language => {
                let all = languages();
                if !all.iter().any(|l| l == value) {
                    return Err(format!("takes {}, not {value:?}", all.join(" | ")));
                }
                drop(crate::l10n::set_choice(
                    (value != "system").then(|| value.to_string()),
                ));
                cx.refresh_windows();
            }
            Id::TabsPreset => {
                let p = pick(PRESETS, value)?;
                self.apply_tab_layout(p.layout(), Some(p), cx);
            }
            Id::SessionsIn => {
                let v = pick(SESSIONS_IN, value)?;
                self.apply_tab_layout(layout.with(|t| t.sessions_in = v), None, cx);
            }
            Id::BarShows => {
                let v = pick(BAR_SHOWS, value)?;
                if !layout.allows_bar(v) {
                    return Err(
                        "pinned needs the sessions in the sidebar; set tabs-sessions-in first"
                            .into(),
                    );
                }
                self.apply_tab_layout(layout.with(|t| t.bar_shows = v), None, cx);
            }
            Id::StateMark => {
                let v = pick(STATE, value)?;
                self.apply_tab_layout(layout.with(|t| t.state = v), None, cx);
            }
            Id::GroupByProject => {
                let v = switch(value)?;
                applies(&layout, Opt::Group)?;
                self.apply_tab_layout(layout.with(|t| t.group = v), None, cx);
            }
            Id::SortSessions => {
                let v = pick(SORT, value)?;
                applies(&layout, Opt::Sort)?;
                self.apply_tab_layout(layout.with(|t| t.sort = v), None, cx);
            }
            Id::QuietProjects => {
                let v = pick(QUIET, value)?;
                applies(&layout, Opt::Quiet)?;
                self.apply_tab_layout(layout.with(|t| t.quiet = v), None, cx);
            }
            Id::LongTitles => {
                let v = pick(TITLES, value)?;
                applies(&layout, Opt::Titles)?;
                self.apply_tab_layout(layout.with(|t| t.titles = v), None, cx);
            }
            Id::SidebarWidth => {
                self.rail.width = number(value, SIDEBAR_W)? as f32;
                self.save(cx);
            }
            Id::Zoom => {
                let pct = number(value, (crate::ui_zoom::MIN, crate::ui_zoom::MAX))?;
                self.zoom_to(pct, window, cx);
            }
            Id::ReduceMotion => {
                crate::ui::motion::set_choice(pick(MOTION, value)?, cx);
                self.save(cx);
            }
            Id::SetupScript | Id::CheckCommand | Id::BaseBranch => {
                let text = (!value.trim().is_empty()).then(|| value.trim().to_string());
                let project = env
                    .and_then(|env| {
                        self.projects
                            .iter_mut()
                            .find(|p| p.env_index(env).is_some())
                    })
                    .ok_or("this folder is in no project")?;
                match id {
                    Id::SetupScript => project.setup = text,
                    Id::BaseBranch => project.base = text,
                    _ => {
                        // A check that was set is one the user wants.
                        if text.is_some() {
                            project.check_declined = false;
                        }
                        project.check = text;
                    }
                }
                self.save(cx);
            }
            Id::NameBranches => {
                let choice = pick(NAMERS, value)?;
                let mut namer = crate::env_name::namer();
                if namer.choice != choice {
                    namer.choice = choice;
                    // Each agent has models of its own, as in the dialog.
                    if let Some(agent) = choice.agent() {
                        namer.model = crate::env_name::default_model(agent).to_string();
                    }
                    crate::env_name::set_namer(&namer);
                }
            }
            Id::NamingModel => {
                let mut namer = crate::env_name::namer();
                if namer.choice.agent().is_none() {
                    return Err(
                        "only a namer of claude or droid takes a model; set namer first".into(),
                    );
                }
                if value.trim().is_empty() {
                    return Err("takes a model's id".into());
                }
                namer.model = value.trim().to_string();
                crate::env_name::set_namer(&namer);
            }
            Id::RemoveOldEnvironments => {
                let d = days(value, &env_cleanup_choices())?;
                crate::cleanup::set_days(u8::try_from(d).unwrap_or(u8::MAX));
            }
            Id::RemoveArchivedSessions => {
                crate::cleanup::set_session_days(days(value, &crate::cleanup::SESSION_CHOICES)?);
            }
            #[cfg(feature = "voice")]
            Id::VoiceTone => {
                let mut s = crate::voice::settings();
                s.tone = pick(TONES, value)?;
                crate::voice::store(&s);
            }
            #[cfg(feature = "voice")]
            Id::VoiceName => {
                let id = value.trim();
                if !id.is_empty() && !crate::voice::valid_voice_id(id) {
                    return Err("takes an ElevenLabs voice id: letters and digits".into());
                }
                let mut s = crate::voice::settings();
                s.voice_id = id.to_string();
                crate::voice::store(&s);
            }
            _ => return Err("it holds no value to set".into()),
        }
        Ok(())
    }

    /// An open Settings dialog shows what it read when it opened; hand it
    /// what a command changed since.
    fn settings_dialog_follows(&mut self, cx: &mut Context<Self>) {
        let Some((super::Modal::Settings(dialog), _)) = &self.modal else {
            return;
        };
        let dialog = dialog.clone();
        let views_on = self.optional_views_on(cx);
        let rail_w = self.rail.width;
        let project = self
            .has_projects()
            .then(|| Self::project_settings(self.project()));
        let look = crate::customize_view::Summary::of(&self.palettes_now(cx), &self.sidebar);
        dialog.update(cx, |d, cx| d.follow(views_on, rail_w, project, look, cx));
    }
}

/// A value as a line shows it: an empty text as `""`, which is also how to
/// set one.
fn shown(value: &str) -> &str {
    if value.is_empty() { "\"\"" } else { value }
}

/// A value too long for a line (a look line, a setup script), cut;
/// `get` prints it whole.
fn clipped(value: &str) -> String {
    const MOST: usize = 48;
    if value.chars().count() <= MOST {
        return value.to_string();
    }
    let cut: String = value.chars().take(MOST - 1).collect();
    format!("{cut}…")
}

/// The rows in columns: name, value, what it takes, where it is in Settings.
fn table(rows: &[Row]) -> String {
    // A long value (a setup script) doesn't push the other columns away.
    let width = |of: fn(&Row) -> &str, most: usize| {
        rows.iter()
            .map(|r| of(r).chars().count())
            .filter(|n| *n <= most)
            .max()
            .unwrap_or(0)
    };
    let (name_w, value_w) = (width(|r| &r.name, 40), width(|r| &r.value, 24));
    let takes: Vec<String> = rows
        .iter()
        .map(|r| {
            if r.guarded {
                format!("{}, in Settings only", r.takes)
            } else {
                r.takes.clone()
            }
        })
        .collect();
    let takes_w = takes
        .iter()
        .map(|t| t.chars().count())
        .filter(|n| *n <= 44)
        .max()
        .unwrap_or(0);
    rows.iter()
        .zip(&takes)
        .map(|(r, takes)| {
            let value = clipped(shown(&r.value));
            format!(
                "{:name_w$}  {value:value_w$}  {takes:takes_w$}  {}",
                r.name, r.place
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_has_a_name_of_its_own() {
        let mut names: Vec<String> = reg::ALL
            .iter()
            .filter(|e| e.id != Id::SidebarViews)
            .map(|e| name_of(e.id).to_string())
            .chain(View::OPTIONAL.iter().map(|v| view_name(*v)))
            .chain(LookRow::ALL.iter().map(|r| r.name().to_string()))
            .collect();
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all);
        for name in &names {
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{name}"
            );
        }
    }

    #[test]
    fn a_name_finds_its_row_with_or_without_the_registry_prefix() {
        assert_eq!(target("zoom"), Some(Target::Row(Id::Zoom)));
        assert_eq!(target("set-zoom"), Some(Target::Row(Id::Zoom)));
        assert_eq!(target("tabs-sort"), Some(Target::Row(Id::SortSessions)));
        assert_eq!(
            target("sidebar-view-github"),
            Some(Target::View(View::GitHub))
        );
        // The tabs' shared row is not one to set.
        assert_eq!(target("sidebar-view"), None);
        assert_eq!(target("nothing"), None);
        assert_eq!(target("look-grays"), Some(Target::Look(LookRow::Grays)));
    }

    #[test]
    fn rows_that_guard_against_agents_are_the_users() {
        for id in [Id::Sandbox, Id::PassEnv, Id::DrivePages, Id::CrashReports] {
            assert!(guarded(id), "{id:?}");
        }
        for id in [Id::Zoom, Id::Notifications, Id::CheckCommand] {
            assert!(!guarded(id), "{id:?}");
        }
    }

    #[test]
    fn a_switch_takes_on_and_off() {
        assert_eq!(switch("on"), Ok(true));
        assert_eq!(switch("false"), Ok(false));
        assert!(switch("maybe").unwrap_err().contains("on | off"));
    }

    #[test]
    fn a_choice_names_what_it_takes() {
        assert_eq!(pick(SORT, "name"), Ok(Sort::Name));
        assert_eq!(
            pick(SORT, "latest").unwrap_err(),
            "takes recent | name | manual, not \"latest\""
        );
        assert_eq!(word(SESSIONS_IN, &SessionsIn::TitleBar), "title-bar");
    }

    #[test]
    fn a_number_stays_in_its_range() {
        assert_eq!(number("120%", (50, 200)), Ok(120));
        assert_eq!(number("240px", SIDEBAR_W), Ok(240));
        assert!(number("20", (50, 200)).is_err());
        assert!(number("wide", SIDEBAR_W).is_err());
    }

    #[test]
    fn days_are_the_dialogs_choices() {
        let choices = env_cleanup_choices();
        assert_eq!(days("off", &choices), Ok(0));
        assert_eq!(days("14", &choices), Ok(14));
        assert_eq!(days("14d", &choices), Ok(14));
        assert!(
            days("3", &choices)
                .unwrap_err()
                .contains("off | 7 | 14 | 30")
        );
        assert_eq!(days_word(None), "off");
    }

    #[test]
    fn an_option_the_layout_rules_out_says_why() {
        let bar = Preset::Classic.layout();
        assert!(
            applies(&bar, Opt::Sort)
                .unwrap_err()
                .contains("tabs-sessions-in is title-bar")
        );
        let flat = Preset::Focused.layout().with(|t| t.group = false);
        assert!(
            applies(&flat, Opt::Quiet)
                .unwrap_err()
                .contains("tabs-group is off")
        );
        assert_eq!(applies(&Preset::Focused.layout(), Opt::Sort), Ok(()));
    }

    #[test]
    fn the_table_lines_up_and_marks_the_users_rows() {
        let row = |name: &str, value: &str, guarded| Row {
            name: name.into(),
            value: value.into(),
            takes: SWITCH.into(),
            place: "General: Row".into(),
            guarded,
        };
        let out = table(&[row("island", "on", false), row("drive-pages", "", true)]);
        assert_eq!(
            out,
            "island       on  on | off                    General: Row\n\
             drive-pages  \"\"  on | off, in Settings only  General: Row"
        );
    }
}
