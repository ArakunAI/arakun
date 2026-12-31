//! The sidebar's Profiles layout: All projects as an index of the profiles,
//! or one profile with what needs you in it and its projects, and the row of
//! icons that picks between them. The groups are in `crate::profiles`.

use super::super::project_order::DraggedProject;
use super::*;
use crate::actions::Refusal;
use crate::profiles::Profile;

/// Sessions a project lists before "Show N more".
const SHOWN: usize = 6;
/// Project icons a closed entry of the index shows.
const ICONS: usize = 7;

/// An entry of the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::shell) enum Entry {
    Profile(String),
    /// The projects in no profile.
    Others,
    /// The Chats space.
    Chats,
}

/// What is open in the index: one entry, and one project in it.
#[derive(Default)]
pub(in crate::shell) struct Index {
    entry: Option<Entry>,
    project: Option<std::path::PathBuf>,
}

impl Index {
    /// The Chats entry is open, in the sidebar's own list (`sidebar`).
    pub(super) fn is_chats(&self, sidebar: bool) -> bool {
        sidebar && self.entry == Some(Entry::Chats)
    }
}

/// What an entry's sessions are up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    needs: usize,
    failed: usize,
    working: usize,
    sessions: usize,
    /// Unix seconds of the last activity.
    updated: u64,
}

impl Tally {
    fn add(&mut self, state: RowState, updated: u64) {
        match state {
            RowState::NeedsYou => self.needs += 1,
            RowState::Failed | RowState::CiFailed => self.failed += 1,
            RowState::Working => self.working += 1,
            RowState::Passed | RowState::Idle => {}
        }
        self.sessions += 1;
        self.updated = self.updated.max(updated);
    }

    /// The most urgent state, for the mark.
    fn state(&self) -> Option<RowState> {
        if self.needs > 0 {
            Some(RowState::NeedsYou)
        } else if self.failed > 0 {
            Some(RowState::Failed)
        } else if self.working > 0 {
            Some(RowState::Working)
        } else {
            None
        }
    }

    /// "1 needs you, 2 working", or how long it has been quiet.
    fn line(&self) -> SharedString {
        let mut parts: Vec<SharedString> = Vec::new();
        if self.needs > 0 {
            parts.push(t!("profiles-needs", count = self.needs));
        }
        if self.failed > 0 {
            parts.push(t!("profiles-failed", count = self.failed));
        }
        if self.working > 0 {
            parts.push(t!("profiles-working", count = self.working));
        }
        if !parts.is_empty() {
            return parts.join(", ").into();
        }
        if self.updated == 0 {
            return t!("profiles-no-sessions");
        }
        t!("profiles-quiet", age = model::age(self.updated).to_string())
    }
}

/// How many of a project's rows show, given which must: the first `SHOWN`
/// and every one that must. All of them when that hides a single row, which
/// the "Show 1 more" line would take the place of.
fn cut(must: &[bool]) -> Vec<bool> {
    let shown: Vec<bool> = must
        .iter()
        .enumerate()
        .map(|(i, m)| i < SHOWN || *m)
        .collect();
    if shown.iter().filter(|s| !**s).count() <= 1 {
        return vec![true; must.len()];
    }
    shown
}

impl Shell {
    /// The sidebar groups its projects in profiles. Narrowed to icons it
    /// lists every project as a tile instead.
    pub(in crate::shell) fn profiles_on(&self) -> bool {
        self.sidebar.profiles() && !self.rail_narrow()
    }

    /// How the tree shows now. Profiles always list their projects under
    /// headings, whatever Group by project says. To change the layout, start
    /// from `tab_layout::current()`, which is what the person chose.
    pub(in crate::shell) fn tree_layout(&self) -> TabLayout {
        let layout = crate::tab_layout::current();
        if self.profiles_on() {
            layout.in_profiles()
        } else {
            layout
        }
    }

    /// All projects shows, not one profile.
    pub(super) fn index_shown(&self) -> bool {
        self.profiles_on() && self.profiles.active().is_none()
    }

    fn chats_project(&self) -> Option<usize> {
        let root = crate::model::chats_root();
        self.projects.iter().position(|p| p.path == root)
    }

    /// The projects of `profile` that are still here, in the profile's order.
    pub(in crate::shell) fn profile_projects(&self, profile: &Profile) -> Vec<usize> {
        profile
            .projects
            .iter()
            .filter_map(|path| self.projects.iter().position(|p| p.path == *path))
            .collect()
    }

    fn entry_projects(&self, entry: &Entry) -> Vec<usize> {
        match entry {
            Entry::Profile(id) => self
                .profiles
                .get(id)
                .map(|p| self.profile_projects(p))
                .unwrap_or_default(),
            Entry::Chats => self.chats_project().into_iter().collect(),
            Entry::Others => {
                let chats = self.chats_project();
                (0..self.projects.len())
                    .filter(|&pi| {
                        let path = &self.projects[pi].path;
                        chats != Some(pi)
                            && !crate::shell::is_bot_folder(path)
                            && self.profiles.of(path).is_none()
                    })
                    .collect()
            }
        }
    }

    /// The entry project `pi` is listed in.
    fn entry_of(&self, pi: usize) -> Entry {
        if self.chats_project() == Some(pi) {
            return Entry::Chats;
        }
        match self.profiles.of(&self.projects[pi].path) {
            Some(p) => Entry::Profile(p.id.clone()),
            None => Entry::Others,
        }
    }

    /// Project `pi` can be put in a profile: Chats and a bot's folder have a
    /// place of their own.
    pub(in crate::shell) fn can_group(&self, pi: usize) -> bool {
        self.profiles_on()
            && self.chats_project() != Some(pi)
            && !(self.projects.get(pi)).is_some_and(|p| crate::shell::is_bot_folder(&p.path))
    }

    /// Where project `pi` is among those listed with it, and how many they are.
    pub(in crate::shell) fn project_place(&self, pi: usize) -> (usize, usize) {
        if self.can_group(pi) && pi < self.projects.len() {
            let entry = self.entry_of(pi);
            // Those in no profile keep the order of all projects.
            if let Entry::Profile(_) = entry {
                let list = self.entry_projects(&entry);
                let at = list.iter().position(|&x| x == pi).unwrap_or(0);
                return (at, list.len());
            }
        }
        (pi, self.projects.len())
    }

    /// Moves project `pi` one place in its profile. False when it is in none.
    pub(in crate::shell) fn nudge_in_profile(&mut self, pi: usize, by: isize) -> bool {
        if !self.can_group(pi) {
            return false;
        }
        let Entry::Profile(id) = self.entry_of(pi) else {
            return false;
        };
        let list = self.entry_projects(&Entry::Profile(id.clone()));
        let next = list
            .iter()
            .position(|&x| x == pi)
            .and_then(|at| at.checked_add_signed(by))
            .and_then(|at| list.get(at));
        if let Some(&next) = next {
            let (path, at) = (
                self.projects[pi].path.clone(),
                self.projects[next].path.clone(),
            );
            self.profiles.move_to(&path, Some(&id), Some(&at));
            self.profiles.save();
        }
        true
    }

    /// The project at `path` was dropped on the one at `onto`: it takes its
    /// place, in its profile when it has one.
    pub(in crate::shell) fn place_project(
        &mut self,
        path: &std::path::Path,
        onto: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let Some(to) = self.projects.iter().position(|p| p.path == onto) else {
            return;
        };
        if self.profiles_on() && path != crate::model::chats_root() {
            match self.entry_of(to) {
                Entry::Profile(id) => {
                    self.profiles.move_to(path, Some(&id), Some(onto));
                    self.profiles.save();
                    return;
                }
                Entry::Others => {
                    self.profiles.move_to(path, None, None);
                    self.profiles.save();
                }
                Entry::Chats => return,
            }
        }
        self.move_project(path, to, cx);
    }

    /// Puts the project at `path` in profile `id`, or in none.
    pub(in crate::shell) fn group_project(
        &mut self,
        path: &std::path::Path,
        id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.lifted_project = None;
        if path != crate::model::chats_root() {
            self.profiles.move_to(path, id, None);
            self.profiles.save();
            self.hold_rows_anew(cx);
        }
        cx.notify();
    }

    /// Whether project `pi` is in the profile shown; every one is in All
    /// projects, and without profiles.
    pub(in crate::shell) fn in_shown_profile(&self, pi: usize) -> bool {
        if !self.profiles_on() {
            return true;
        }
        let Some(profile) = self.profiles.active() else {
            return true;
        };
        self.projects
            .get(pi)
            .is_some_and(|p| profile.projects.contains(&p.path))
    }

    /// The projects the tree lists and their order, while profiles are on:
    /// those of the profile shown, or of the entry open in the index. Before
    /// the first profile the index is the plain list of projects.
    pub(super) fn profile_listing(&self) -> Option<Vec<usize>> {
        if !self.profiles_on() {
            return None;
        }
        if let Some(profile) = self.profiles.active() {
            return Some(self.profile_projects(profile));
        }
        if self.profiles.list.is_empty() {
            let mut all = self.entry_projects(&Entry::Others);
            all.extend(self.chats_project());
            return Some(all);
        }
        let open = self.rail.index.entry.as_ref();
        Some(open.map(|e| self.entry_projects(e)).unwrap_or_default())
    }

    /// Whether project `pi` is open in the index; `None` where the tree's own
    /// folds decide.
    pub(super) fn index_open(&self, pi: usize) -> Option<bool> {
        if !self.index_shown() || self.profiles.list.is_empty() {
            return None;
        }
        // Chats is one project: its entry is its heading.
        Some(
            self.rail.index.entry == Some(Entry::Chats)
                || self.rail.index.project.as_deref() == self.projects.get(pi).map(|p| &*p.path),
        )
    }

    /// The rows of project `pi` that show, and how many "Show N more" hides.
    pub(super) fn shown_rows(&self, pi: Option<usize>, rows: Vec<Row>) -> (Vec<Row>, usize) {
        let path = pi.and_then(|pi| self.projects.get(pi)).map(|p| &p.path);
        if !self.profiles_on() || path.is_none_or(|p| self.rail.more.contains(p)) {
            return (rows, 0);
        }
        let open = self.active_session_id();
        let must: Vec<bool> = rows
            .iter()
            .map(|r| r.pinned || r.done || r.state.stays_lit() || open.as_ref() == Some(&r.id))
            .collect();
        let keep = cut(&must);
        let hidden = keep.iter().filter(|k| !**k).count();
        let rows = rows
            .into_iter()
            .zip(keep)
            .filter_map(|(r, k)| k.then_some(r))
            .collect();
        (rows, hidden)
    }

    /// A project was opened from anywhere: the sidebar goes where it is, so
    /// its row is in sight. All projects stays, with its entry open.
    pub(in crate::shell) fn follow_profile(&mut self, pi: usize) {
        if !self.profiles_on() || pi >= self.projects.len() {
            return;
        }
        // The Bots section is under every profile.
        if crate::shell::is_bot_folder(&self.projects[pi].path) {
            return;
        }
        let entry = self.entry_of(pi);
        if self.profiles.active().is_some() {
            if self.in_shown_profile(pi) {
                return;
            }
            let id = match &entry {
                Entry::Profile(id) => Some(id.clone()),
                _ => None,
            };
            self.profiles.show(id.as_deref());
            self.profiles.save();
            self.settle_look();
            if id.is_some() {
                return;
            }
        }
        self.rail.index = Index {
            project: Some(self.projects[pi].path.clone()),
            entry: Some(entry),
        };
    }

    /// Shows a profile, or All projects.
    pub(in crate::shell) fn show_profile(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.menu = None;
        self.drop_pick();
        self.rail.keys = None;
        self.profiles.show(id);
        self.profiles.save();
        self.settle_look();
        self.hold_rows_anew(cx);
        cx.notify();
    }

    /// The id of the profile a command names, by its id or its name. `None`
    /// is All projects, or no profile.
    pub(in crate::shell) fn profile_named(
        &self,
        name: Option<&str>,
    ) -> Result<Option<String>, Refusal> {
        if !self.sidebar.profiles() {
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            return Err(Refusal::NotNow("the sidebar shows no profiles".into()));
        }
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return Ok(None);
        };
        self.profiles
            .get(name)
            .or_else(|| {
                let same = |p: &&Profile| p.name.to_lowercase() == name.to_lowercase();
                self.profiles.list.iter().find(same)
            })
            .map(|p| Some(p.id.clone()))
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            .ok_or_else(|| Refusal::NotFound(format!("no profile {name}")))
    }

    /// Shows a profile without keeping it: the palette does, while the
    /// person goes over them.
    pub(in crate::shell) fn peek_profile(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.profiles.show(id);
        self.settle_look();
        self.hold_rows_anew(cx);
        cx.notify();
    }

    /// The pointer is over the sidebar while its list changes: hold the new
    /// rows, not those that left.
    fn hold_rows_anew(&mut self, cx: &App) {
        if self.rail.needs_held.is_some() {
            self.hold_rail_rows(true, cx);
        }
    }

    /// Opens `entry` in the index, with `project` open in it, or closes it.
    fn open_entry(
        &mut self,
        entry: Option<Entry>,
        project: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.rail.index = Index { entry, project };
        self.rail.keys = None;
        self.hold_rows_anew(cx);
        cx.notify();
    }

    /// A click on a project's heading in the index: opens it and closes the
    /// other one.
    pub(super) fn toggle_index_project(&mut self, pi: usize, open: bool) {
        self.rail.index.project = self
            .projects
            .get(pi)
            .filter(|_| open)
            .map(|p| p.path.clone());
    }

    fn tally(&self, projects: &[usize], cx: &App) -> Tally {
        let mut tally = Tally::default();
        for &pi in projects {
            for row in self.tree_rows(pi, cx) {
                tally.add(row.state, row.updated);
            }
        }
        for extra in self.needs_extras(cx) {
            if let super::super::needs_extras::Extra::RedBranch { project, .. } = extra
                && projects.contains(&project)
            {
                tally.failed += 1;
            }
        }
        tally
    }

    /// The projects piece of the Profiles layout.
    pub(in crate::shell) fn render_profiles(&self, cx: &mut Context<Self>) -> AnyElement {
        let (key, index) = match self.profiles.active() {
            Some(p) => (
                format!("profile-{}", p.id),
                1 + self
                    .profiles
                    .list
                    .iter()
                    .position(|x| x.id == p.id)
                    .unwrap_or(0),
            ),
            None => ("all".to_string(), 0),
        };
        let page = match self.profiles.active().cloned() {
            Some(profile) => self.render_profile(&profile, cx),
            None => self.render_index(cx),
        };
        crate::subnav::page(
            div().min_w_0().child(page),
            "rail-profiles",
            key,
            index,
            crate::subnav::Run::Across,
        )
    }

    /// The name at the top, with the amber mark of what is active, and a
    /// line under it.
    fn profile_title(
        &self,
        name: SharedString,
        line: SharedString,
        end: Option<AnyElement>,
    ) -> gpui::Div {
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(2.))
            .pt(crate::ui::sp(8.))
            .pb(crate::ui::sp(12.))
            .pl(crate::ui::sp(8.))
            .child(
                div()
                    .absolute()
                    .left(-crate::ui::sp(4.))
                    .top(crate::ui::sp(12.))
                    .w(px(2.))
                    .h(px(20.))
                    .bg(theme::accent()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(
                        div()
                            .id("profile-title")
                            .role(gpui::Role::Heading)
                            .aria_label(name.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Title)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(name),
                    )
                    .children(end),
            )
            .child(ui::text(Type::Label, theme::text_faint(), line).truncate())
    }

    fn render_profile(&self, profile: &Profile, cx: &mut Context<Self>) -> AnyElement {
        let projects = self.profile_projects(profile);
        let tally = self.tally(&projects, cx);
        let mut line = t!("profiles-projects", count = projects.len()).to_string();
        if tally.working > 0 {
            line = format!("{line}, {}", t!("profiles-working", count = tally.working));
        }
        let first = projects.first().copied();
        let end = first.map(|_| {
            ui::pointed_icon_button("profile-new", "add01", 14., t!("sidebar-piece-new-session"))
                // action: none, starts a session in the profile shown here.
                .on_click(cx.listener(|this, _, window, cx| {
                    let here = this.in_shown_profile(this.active_project);
                    let first = this
                        .profiles
                        .active()
                        .and_then(|p| this.profile_projects(p).first().copied());
                    // In the open project when it is in this profile.
                    if let Some(pi) = if here {
                        Some(this.active_project)
                    } else {
                        first
                    } {
                        this.new_session_in(pi, window, cx)
                    }
                }))
                .into_any_element()
        });
        let id = profile.id.clone();
        let add = if projects.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(crate::ui::sp(12.))
                .p(crate::ui::sp(8.))
                .child(ui::text(
                    Type::Body,
                    theme::text_subtle(),
                    t!("profiles-none-yet"),
                ))
                .child(
                    ui::button(
                        "profile-add-projects",
                        t!("profiles-add-projects"),
                        ui::ButtonKind::Outline,
                        true,
                    )
                    // action: none, opens this layout's dialog.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_profile_editor(Some(&id), Vec::new(), window, cx)
                    })),
                )
                .into_any_element()
        } else {
            self.quiet_row("profile-add-projects", t!("profiles-add-projects"))
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_profile_editor(Some(&id), Vec::new(), window, cx)
                }))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .child(self.profile_title(profile.name.clone().into(), line.into(), end))
            .children(self.render_needs_you(cx))
            .child(self.render_session_tree(false, false, cx))
            .child(add)
            .into_any_element()
    }

    /// A faint row that starts with a plus, in line with the projects.
    fn quiet_row(&self, id: &'static str, label: SharedString) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(self.sidebar.style.list_row_h()))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .ty(Type::Body)
            .text_color(theme::text_faint())
            .hover(|s| s.bg(theme::fill_hover()).text_color(theme::text_muted()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(16.))
                    .child(icon("add01", 14.).text_color(theme::text_faint())),
            )
            .child(div().min_w_0().truncate().child(label))
    }

    /// All projects: the profiles by number, then the projects in none and
    /// Chats. One entry opens at a time; the others close to a line.
    fn render_index(&self, cx: &mut Context<Self>) -> AnyElement {
        let all: Vec<usize> = (0..self.projects.len()).collect();
        let total = self.tally(&all, cx);
        let wants = total.needs + total.failed;
        let profiles = &self.profiles.list;
        let mut line = if profiles.is_empty() {
            t!("profiles-projects", count = all.len())
        } else {
            t!("profiles-count", count = profiles.len())
        }
        .to_string();
        if wants > 0 {
            line = format!("{line}, {}", t!("profiles-want-you", count = wants));
        }
        let title = self.profile_title(t!("profiles-all"), line.into(), None);
        let body = div().flex().flex_col();
        if profiles.is_empty() {
            // Nothing to group yet: the projects as they are, and a way in.
            return body
                .child(title)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(crate::ui::sp(8.))
                        .px(crate::ui::sp(8.))
                        .pb(crate::ui::sp(12.))
                        .child(ui::text(
                            Type::Label,
                            theme::text_subtle(),
                            t!("profiles-intro"),
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(crate::ui::sp(6.))
                                .child(
                                    ui::button(
                                        "profiles-suggest",
                                        t!("profiles-suggest"),
                                        ui::ButtonKind::Outline,
                                        true,
                                    )
                                    // action: none, opens this layout's dialog.
                                    .on_click(cx.listener(
                                        |this, _, window, cx| this.suggest_profiles(window, cx),
                                    )),
                                )
                                .child(
                                    ui::button(
                                        "profiles-first",
                                        t!("profiles-new"),
                                        ui::ButtonKind::Ghost,
                                        true,
                                    )
                                    // action: none, opens this layout's dialog.
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.open_profile_editor(None, Vec::new(), window, cx)
                                        },
                                    )),
                                ),
                        ),
                )
                .child(self.render_session_tree(false, false, cx))
                .into_any_element();
        }
        let mut entries: Vec<(Entry, Option<usize>, SharedString)> = profiles
            .iter()
            .enumerate()
            .map(|(i, p)| (Entry::Profile(p.id.clone()), Some(i), p.name.clone().into()))
            .collect();
        let loose = self.entry_projects(&Entry::Others).len();
        if loose > 0 {
            entries.push((Entry::Others, None, t!("profiles-others")));
        }
        if self.chats_project().is_some() {
            entries.push((Entry::Chats, None, t!("sidebar-tab-chats")));
        }
        let mut list = body
            .id("profiles-index")
            .role(gpui::Role::Tree)
            .aria_label(t!("profiles-all"))
            .child(title);
        for (entry, at, name) in entries {
            list = list.child(self.render_entry(entry, at, name, cx));
        }
        list.child(div().h(px(1.)).bg(theme::border_subtle()))
            .when(loose > 1, |d| {
                d.child(
                    self.quiet_row("profiles-suggest", t!("profiles-suggest"))
                        .mt(crate::ui::sp(4.))
                        // action: none, opens this layout's dialog.
                        .on_click(
                            cx.listener(|this, _, window, cx| this.suggest_profiles(window, cx)),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_entry(
        &self,
        entry: Entry,
        at: Option<usize>,
        name: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let projects = self.entry_projects(&entry);
        let tally = self.tally(&projects, cx);
        let open = self.rail.index.entry.as_ref() == Some(&entry);
        // With one open, the rest step back to their name and mark.
        let small = !open && self.rail.index.entry.is_some();
        let id = SharedString::from(match &entry {
            Entry::Profile(id) => format!("profile-entry-{id}"),
            Entry::Others => "profile-entry-others".into(),
            Entry::Chats => "profile-entry-chats".into(),
        });
        let toggles = entry.clone();
        let line = tally.line();
        let head = div()
            .id(id.clone())
            .map(|d| ui::labelled(d, gpui::Role::TreeItem, name.clone()))
            .map(ui::focusable)
            .aria_description(line.clone())
            .aria_expanded(open)
            .relative()
            .flex()
            .flex_col()
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .child(ui::hover_fill(
                ui::motion::Fills::hover(theme::fill_hover()),
                crate::ui::rad(8.),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(NUMBER_W))
                            .ty(Type::Mono)
                            .text_color(theme::text_faint())
                            .children(at.map(|i| format!("{:02}", i + 1))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Subtitle)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if small {
                                theme::text_subtle()
                            } else {
                                theme::text()
                            })
                            .child(name),
                    )
                    .children(tally.state().and_then(|s| s.mark(StateMark::Icon)))
                    .child(row_end(tally.sessions.to_string())),
            )
            .when(!small, |d| {
                d.child(
                    ui::text(Type::Label, theme::text_faint(), line)
                        .pl(crate::ui::sp(24.))
                        .truncate(),
                )
            })
            // action: none, opens a profile in place in this list.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_entry((!open).then(|| toggles.clone()), None, cx)
            }))
            .when_some(at, |d, i| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = Some(ContextMenu {
                            target: MenuTarget::Profile(i),
                            at: ev.position,
                        });
                        cx.notify();
                    }),
                )
            });
        let icons = (!open && !small && entry != Entry::Chats).then(|| {
            self.render_entry_icons(&entry, &projects, cx)
                .into_any_element()
        });
        let tree = if open {
            Some(ui::motion::enter(
                div()
                    .when(entry != Entry::Chats, |d| d.pl(crate::ui::sp(24.)))
                    .pb(crate::ui::sp(8.))
                    .child(self.render_session_tree(false, false, cx)),
                SharedString::from(format!("{id}-tree")),
                ui::motion::From::Above,
                6.,
                ui::motion::BASE,
            ))
        } else {
            None
        };
        let onto = match &entry {
            Entry::Profile(id) => Some(Some(id.clone())),
            Entry::Others => Some(None),
            Entry::Chats => None,
        };
        div()
            .flex()
            .flex_col()
            .when_some(onto, |d, onto| {
                d.drag_over::<DraggedProject>(|s, _, _, _| s.bg(theme::fill_hover()))
                    .on_drop(cx.listener(move |this, d: &DraggedProject, _, cx| {
                        this.group_project(&d.path, onto.as_deref(), cx)
                    }))
            })
            .border_t_1()
            .border_color(theme::border_subtle())
            .py(crate::ui::sp(if small { 0. } else { 4. }))
            .child(head)
            .children(icons)
            .children(tree)
    }

    /// The icons of a closed entry's projects. Each opens the entry with
    /// that project open in it.
    fn render_entry_icons(
        &self,
        entry: &Entry,
        projects: &[usize],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut row = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(2.))
            // The first icon lines up with the name, its button's padding out.
            .pl(crate::ui::sp(24.) + crate::ui::sp(4.))
            .pb(crate::ui::sp(6.));
        for &pi in projects.iter().take(ICONS) {
            let p = &self.projects[pi];
            let (entry, path) = (entry.clone(), p.path.clone());
            row = row.child(
                div()
                    .id(("profile-project", pi))
                    .map(|d| ui::labelled(d, gpui::Role::Button, p.name.clone()))
                    .map(ui::focusable)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fill_hover()))
                    .when(self.menu.is_none(), |d| ui::pointed_name(d, p.name.clone()))
                    .child(ui::project_badge(
                        p.icon_file(),
                        p.icon,
                        2.,
                        gpui::rgb(p.logo).into(),
                    ))
                    // action: none, opens a project in place in this list.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_entry(Some(entry.clone()), Some(path.clone()), cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.menu = Some(ContextMenu {
                                target: MenuTarget::Project(pi),
                                at: ev.position,
                            });
                            cx.notify();
                        }),
                    )
                    .map(|d| self.project_lift(d, pi, cx)),
            );
        }
        let rest = projects.len().saturating_sub(ICONS);
        row.when(rest > 0, |d| {
            d.child(
                ui::text(Type::Caption, theme::text_faint(), format!("+{rest}"))
                    .pl(crate::ui::sp(4.)),
            )
        })
    }

    /// "Show N more" after a long project's first sessions.
    pub(super) fn render_more_rows(
        &self,
        pi: usize,
        hidden: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let path = self.projects[pi].path.clone();
        let label = t!("profiles-more", count = hidden);
        div()
            .id(("tree-more", pi))
            .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
            .map(ui::focusable)
            .flex()
            .items_center()
            .h(px(self.sidebar.style.list_row_h()))
            .pl(crate::ui::sp(SESSION_INDENT))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .ty(Type::Body)
            .text_color(theme::text_faint())
            .hover(|s| s.bg(theme::fill_hover()).text_color(theme::text_muted()))
            .child(label)
            // action: none, shows the rest of this list.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.rail.more.insert(path.clone());
                cx.notify();
            }))
    }

    /// The row of icons: All projects, each profile, and + for a new one. A
    /// dot marks a profile out of sight where something runs or needs you.
    pub(in crate::shell) fn render_profile_bar(
        &self,
        item: &crate::sidebar::Item,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::sidebar::Opt;
        let named = item.shows(Opt::Names);
        let shown = self.profiles.active().map(|p| p.id.clone());
        let mut bar = div()
            .id("profile-bar")
            .role(gpui::Role::TabList)
            .aria_label(t!("sidebar-segment-profiles"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(6.))
            .py(crate::ui::sp(4.));
        let round =
            |id: SharedString, name: SharedString, on: bool, color: Hsla, glyph: AnyElement| {
                div()
                    .id(id)
                    .map(|d| ui::labelled(d, gpui::Role::Tab, name.clone()))
                    .map(ui::focusable)
                    .aria_selected(on)
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .h(px(28.))
                    .when(!named, |d| d.w(px(28.)))
                    .when(named, |d| {
                        d.max_w_full()
                            .gap(crate::ui::sp(6.))
                            .px(crate::ui::sp(8.))
                            .ty(Type::Label)
                            .text_color(if on {
                                theme::text()
                            } else {
                                theme::text_subtle()
                            })
                    })
                    .rounded_full()
                    .border_1()
                    .border_color(if on { color } else { gpui::transparent_black() })
                    .bg(theme::fill_raised())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fill_selected()))
                    // It would cover the right-click menu.
                    .when(self.menu.is_none() && !named, |d| {
                        ui::pointed_name(d, name.clone())
                    })
                    .child(glyph)
                    .when(named, |d| d.child(div().min_w_0().truncate().child(name)))
            };
        // While All projects shows, its icon stays: nothing else would be marked.
        if item.shows(Opt::AllProjects) || shown.is_none() {
            bar = bar.child(
                round(
                    "profile-all".into(),
                    t!("profiles-all"),
                    shown.is_none(),
                    theme::text(),
                    icon("dashboard-square01", 14.)
                        .text_color(theme::text_muted())
                        .into_any_element(),
                )
                // action: none, switches what this list shows.
                .on_click(cx.listener(|this, _, _, cx| this.show_profile(None, cx))),
            );
        }
        let ground = self.rail_ground();
        for (i, p) in self.profiles.list.iter().enumerate() {
            let projects = self.profile_projects(p);
            let on = shown.as_ref() == Some(&p.id);
            let first = projects.first().map(|&pi| &self.projects[pi]);
            let color: Hsla = first.map_or(theme::text_subtle(), |p| gpui::rgb(p.logo).into());
            let glyph = match first {
                Some(p) => ui::project_badge(p.icon_file(), p.icon, 1.75, color).into_any_element(),
                None => icon("folder01", 14.)
                    .text_color(theme::text_faint())
                    .into_any_element(),
            };
            let tally = self.tally(&projects, cx);
            let dot = tally.state().filter(|_| !on).map(|s| s.color());
            let (id, onto) = (p.id.clone(), p.id.clone());
            bar = bar.child(
                round(
                    format!("profile-{}", p.id).into(),
                    p.name.clone().into(),
                    on,
                    color,
                    glyph,
                )
                .aria_description(tally.line())
                .children(dot.map(|color| {
                    div()
                        .absolute()
                        .top(px(-2.))
                        .right(px(-2.))
                        .size(px(9.))
                        .rounded_full()
                        .border_2()
                        .border_color(ground)
                        .bg(color)
                }))
                // action: none, switches what this list shows.
                .on_click(cx.listener(move |this, _, _, cx| this.show_profile(Some(&id), cx)))
                .drag_over::<DraggedProject>(|s, _, _, _| {
                    s.bg(theme::fill_selected()).border_color(theme::active())
                })
                .on_drop(cx.listener(move |this, d: &DraggedProject, _, cx| {
                    this.group_project(&d.path, Some(&onto), cx)
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = Some(ContextMenu {
                            target: MenuTarget::Profile(i),
                            at: ev.position,
                        });
                        cx.notify();
                    }),
                ),
            );
        }
        bar.child(
            ui::pointed_icon_button("profile-add", "add01", 14., t!("profiles-new"))
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_profile_editor(None, Vec::new(), window, cx)
                }))
                .drag_over::<DraggedProject>(|s, _, _, _| s.bg(theme::fill_selected()))
                .on_drop(cx.listener(|this, d: &DraggedProject, window, cx| {
                    this.lifted_project = None;
                    this.open_profile_editor(None, vec![d.path.clone()], window, cx)
                })),
        )
        .into_any_element()
    }

    /// Right-click on the empty part of the sidebar's list: what the page
    /// shown can do.
    pub(in crate::shell) fn open_page_menu(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.arranging() {
            return;
        }
        let shown = self.profiles.active().map(|p| p.id.clone());
        let place = shown.and_then(|id| self.profiles.list.iter().position(|p| p.id == id));
        let target = match place {
            _ if !self.profiles_on() => MenuTarget::RailSection,
            Some(i) => MenuTarget::Profile(i),
            None => MenuTarget::ProfilesPage,
        };
        self.menu = Some(ContextMenu { target, at });
        cx.notify();
    }

    /// The menu of All projects.
    pub(in crate::shell) fn render_profiles_page_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::menu_panel("profiles-page-menu", 220.)
            .child(
                ui::menu_item(
                    "profiles-page-new",
                    "add01",
                    t!("profiles-new"),
                    false,
                    true,
                )
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_profile_editor(None, Vec::new(), window, cx)
                })),
            )
            .child(
                ui::menu_item(
                    "profiles-page-suggest",
                    "dashboard-square01",
                    t!("profiles-suggest"),
                    false,
                    self.entry_projects(&Entry::Others).len() > 1,
                )
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(|this, _, window, cx| this.suggest_profiles(window, cx))),
            )
            .child(ui::menu_divider())
            .children(self.rail_menu_rows(cx))
            .into_any_element()
    }

    /// The profiles project `pi` can move to, with a check on its own.
    pub(in crate::shell) fn render_project_profile_menu(
        &self,
        pi: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut panel = ui::menu_panel("project-profile-menu", 220.);
        let Some(path) = self.projects.get(pi).map(|p| p.path.clone()) else {
            return panel.into_any_element();
        };
        let own = self.profiles.of(&path).map(|p| p.id.clone());
        for (i, p) in self.profiles.list.iter().enumerate() {
            let (path, id) = (path.clone(), p.id.clone());
            let here = own.as_ref() == Some(&p.id);
            panel = panel.child(
                ui::menu_item(
                    ("project-profile", i),
                    if here { "tick02" } else { "folder01" },
                    p.name.clone(),
                    false,
                    !here,
                )
                // action: none, groups this list.
                .on_click(
                    cx.listener(move |this, _, _, cx| this.group_project(&path, Some(&id), cx)),
                ),
            );
        }
        if !self.profiles.list.is_empty() {
            panel = panel.child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()));
        }
        let out = path.clone();
        panel
            .child(
                ui::menu_item(
                    "project-profile-new",
                    "add01",
                    t!("profiles-new"),
                    false,
                    true,
                )
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_profile_editor(None, vec![path.clone()], window, cx)
                })),
            )
            .when(own.is_some(), |d| {
                d.child(
                    ui::menu_item(
                        "project-profile-out",
                        "cancel-circle",
                        t!("profiles-take-out"),
                        false,
                        true,
                    )
                    // action: none, groups this list.
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.group_project(&out, None, cx)),
                    ),
                )
            })
            .into_any_element()
    }

    /// The right-click menu of a profile.
    pub(in crate::shell) fn render_profile_menu(
        &self,
        i: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = ui::menu_panel("profile-menu", 220.);
        let Some(profile) = self.profiles.list.get(i) else {
            return panel.into_any_element();
        };
        let (edit, remove) = (profile.id.clone(), profile.id.clone());
        let add = profile.id.clone();
        panel
            .child(
                ui::menu_item(
                    "profile-add-to",
                    "add01",
                    t!("profiles-add-projects"),
                    false,
                    true,
                )
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_profile_editor(Some(&add), Vec::new(), window, cx)
                })),
            )
            .child(
                ui::menu_item(
                    "profile-edit",
                    "pencil-edit02",
                    t!("profiles-edit"),
                    false,
                    true,
                )
                // action: none, opens this layout's dialog.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_profile_editor(Some(&edit), Vec::new(), window, cx)
                })),
            )
            .child(
                ui::menu_item(
                    "profile-remove",
                    "delete02",
                    t!("profiles-remove"),
                    false,
                    true,
                )
                .tooltip(ui::tip_text(t!("profiles-remove-tip")))
                // action: none, removes a group of this list, its projects stay.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.profiles.remove(&remove);
                    this.profiles.save();
                    this.settle_look();
                    this.rail.index = Index::default();
                    this.hold_rows_anew(cx);
                    cx.notify();
                })),
            )
            .child(ui::menu_divider())
            .children(self.rail_menu_rows(cx))
            .into_any_element()
    }
}

/// Width of the numbers before the names in the index.
const NUMBER_W: f32 = 16.;
/// Where a session's title starts under its project's name.
pub(super) const SESSION_INDENT: f32 = 32.;

/// A count or an age at the end of a row, all as wide so they line up.
pub(super) fn row_end(text: String) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .min_w(px(24.))
        .font_family(theme::FONT_MONO)
        .ty(Type::Caption)
        .text_color(theme::text_faint())
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_marks_the_most_urgent_thing() {
        let mut t = Tally::default();
        assert_eq!(t.state(), None);
        t.add(RowState::Working, 5);
        assert_eq!(t.state(), Some(RowState::Working));
        t.add(RowState::CiFailed, 9);
        assert_eq!(t.state(), Some(RowState::Failed));
        t.add(RowState::NeedsYou, 2);
        assert_eq!(t.state(), Some(RowState::NeedsYou));
        assert_eq!((t.sessions, t.updated), (3, 9));
        assert_eq!(t.line(), "1 needs you, 1 failed, 1 working");
    }

    #[test]
    fn a_long_project_shows_its_first_sessions_and_those_that_must() {
        let mut must = vec![false; 10];
        must[8] = true;
        let shown = cut(&must);
        assert_eq!(shown.iter().filter(|s| **s).count(), SHOWN + 1);
        assert!(shown[8] && !shown[9]);
    }

    #[test]
    fn a_single_session_is_never_hidden_behind_show_more() {
        assert_eq!(cut(&[false; SHOWN + 1]), vec![true; SHOWN + 1]);
    }
}
