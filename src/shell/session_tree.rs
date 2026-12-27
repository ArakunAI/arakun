//! The sidebar's tree of sessions (`tab_layout::SessionsIn::Sidebar`): every
//! session of every project, under its project, each with a mark for its
//! state. It takes the place of the projects and environments list.

mod archived;
pub(super) mod folded;
pub(super) mod keys;
pub(super) mod profiles;

use super::*;
use crate::t;
use crate::tab_layout::{LongTitles, Quiet, Sort, StateMark, TabLayout};
use crate::ui::Type;

/// How long after a switch the Work and Chats fill still slides. Longer
/// than its slide, so a late first frame still plays it whole; after it, a
/// sidebar drawn again (hidden, then shown) doesn't replay it.
const FILL_HOLD: Duration = Duration::from_millis(crate::ui::motion::FAST.as_millis() as u64 * 2);

/// The fill under the Work and Chats tabs: which tab it was last drawn
/// under, and its slide from the last switch. 0 is under Work, 1 under Chats.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TabsFill {
    /// The tab picked when last drawn; none before the first draw.
    chats: Option<bool>,
    /// Where the slide started.
    from: f32,
    since: Option<Instant>,
    /// Counts switches, so each one starts its animation over.
    turn: usize,
}

impl TabsFill {
    /// Notes that the Chats tab is picked (or not) at `now`. Returns the
    /// slide to draw, its turn and where it starts, while one plays. The
    /// first draw doesn't slide: the sidebar arrives with the fill in place.
    pub(super) fn note(&mut self, chats: bool, now: Instant) -> Option<(usize, f32)> {
        match self.chats {
            Some(was) if was != chats => {
                // Switched back midway, it starts from where it is.
                self.from = self.at(was, now);
                self.since = Some(now);
                self.turn += 1;
            }
            _ => {}
        }
        self.chats = Some(chats);
        let since = self.since?;
        (now.saturating_duration_since(since) < FILL_HOLD).then_some((self.turn, self.from))
    }

    /// Where the fill is at `now` on its way to the Chats tab, or to Work.
    fn at(&self, chats: bool, now: Instant) -> f32 {
        let to = fill_place(chats);
        let Some(since) = self.since else {
            return to;
        };
        let t = now.saturating_duration_since(since).as_secs_f32()
            / crate::ui::motion::FAST.as_secs_f32();
        self.from + (to - self.from) * crate::ui::motion::ease_out(t.clamp(0., 1.))
    }
}

/// Where the fill rests under the Chats tab, or under Work.
fn fill_place(chats: bool) -> f32 {
    if chats { 1. } else { 0. }
}

/// The gap between the tree's rows, as a step of `ui::sp`: the one its lists
/// have, for the rows that move in them.
const ROW_GAP: f32 = 1.;

/// How strong the title and mark of a session with no tab open are drawn,
/// over the faint gray: about a quarter of full text, so the sessions in
/// use stand out. The theme has no gray that far back.
const DIMMED: f32 = 0.67;

/// What a row says about its session, the session's own state first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum RowState {
    Idle,
    Working,
    NeedsYou,
    /// The agent failed.
    Failed,
    /// The checks on its branch failed.
    CiFailed,
    /// The checks on its branch passed.
    Passed,
}

impl RowState {
    /// From the session's state and, for a session in a git worktree of its
    /// own, the checks on that branch.
    pub(super) fn of(status: Status, ci: Option<ci::State>) -> Self {
        match status {
            Status::NeedsInput => Self::NeedsYou,
            Status::Working => Self::Working,
            Status::Error => Self::Failed,
            Status::Idle => match ci {
                Some(ci::State::Failed) => Self::CiFailed,
                Some(ci::State::Passed) => Self::Passed,
                _ => Self::Idle,
            },
        }
    }

    /// Something runs or waits: the project it is in counts as busy.
    pub(super) fn busy(self) -> bool {
        matches!(self, Self::Working | Self::NeedsYou)
    }

    /// The most urgent first, for a folded project's one mark.
    fn rank(self) -> u8 {
        match self {
            Self::NeedsYou => 0,
            Self::Failed => 1,
            Self::CiFailed => 2,
            Self::Working => 3,
            Self::Passed => 4,
            Self::Idle => 5,
        }
    }

    /// The state in a word, where one is worth showing.
    pub(super) fn word(self) -> Option<SharedString> {
        match self {
            Self::NeedsYou => Some(t!("session-state-needs-you")),
            Self::Failed => Some(t!("session-state-failed")),
            Self::CiFailed => Some(t!("session-state-ci-failed")),
            Self::Working => Some(t!("session-state-working")),
            Self::Passed => Some(t!("session-state-passed")),
            Self::Idle => None,
        }
    }

    fn color(self) -> Hsla {
        match self {
            Self::Idle => theme::mix(0.25),
            Self::Working => theme::working(),
            Self::NeedsYou => theme::needs_you(),
            Self::Failed | Self::CiFailed => theme::failed().into(),
            Self::Passed => theme::passed().into(),
        }
    }

    /// The word's color at the end of a row: only what wants the user stands out.
    fn word_color(self) -> Hsla {
        match self {
            Self::NeedsYou => theme::needs_you(),
            Self::Failed | Self::CiFailed => theme::error().into(),
            _ => theme::text_faint(),
        }
    }

    /// The mark before a title, as the setting asks. A word has no mark:
    /// the word at the end says it.
    pub(super) fn mark(self, style: StateMark) -> Option<AnyElement> {
        match style {
            StateMark::Word => None,
            StateMark::Dot => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(10.))
                    .child(div().size(px(6.)).rounded_full().bg(self.color()))
                    .into_any_element(),
            ),
            StateMark::Icon => Some(match self {
                Self::Idle => status_dot(Status::Idle).into_any_element(),
                Self::Working => status_dot(Status::Working).into_any_element(),
                Self::NeedsYou => status_dot(Status::NeedsInput).into_any_element(),
                Self::Failed => status_dot(Status::Error).into_any_element(),
                Self::CiFailed => ci_mark(ci::State::Failed).into_any_element(),
                Self::Passed => ci_mark(ci::State::Passed).into_any_element(),
            }),
        }
    }

    /// Something the user has to see to: it stays lit and keeps its word
    /// whatever else the row would do.
    fn wants(self) -> bool {
        matches!(self, Self::NeedsYou | Self::Failed | Self::CiFailed)
    }

    /// Whether a row in this state is drawn at full strength even when its
    /// session has no tab open: the state wins over the dimming.
    fn stays_lit(self) -> bool {
        self.wants() || self == Self::Working
    }

    /// What the end of a row says: the state when it wants the user (or
    /// always, when states show as words); else, under the pointer, how
    /// long ago the session moved (`age`); else the pull request.
    fn end(self, style: StateMark, pr: Option<u64>, age: Option<&str>) -> Option<String> {
        if (self.wants() || style == StateMark::Word)
            && let Some(word) = self.word()
        {
            return Some(word.to_string());
        }
        if let Some(age) = age {
            return Some(age.into());
        }
        pr.map(|n| format!("#{n}"))
    }
}

/// Whether a project's sessions show under it: `Some(open)`, or `None` when
/// the project is left out. A project with something running, or the one on
/// screen, always shows. `user` is the user's own fold, which wins.
pub(super) fn project_open(
    quiet: Quiet,
    busy: bool,
    here: bool,
    user: Option<bool>,
) -> Option<bool> {
    if busy || here {
        return Some(user.unwrap_or(true));
    }
    match quiet {
        Quiet::Open => Some(user.unwrap_or(true)),
        Quiet::Folded => Some(user.unwrap_or(false)),
        Quiet::Hidden => None,
    }
}

/// Whether a session's row goes under its project's "N done" line: its pull
/// request was merged or closed, its agent is not busy, waiting or failed,
/// and it is neither pinned nor the one on screen. Passed checks alone
/// don't make it done: the pull request may still be in review.
fn folds_as_done(state: RowState, pr_ended: bool, pinned: bool, on_screen: bool) -> bool {
    let quiet = matches!(
        state,
        RowState::Idle | RowState::Passed | RowState::CiFailed
    );
    pr_ended && quiet && !pinned && !on_screen
}

/// A project in the tree, as `Shell::tree_listing` lays it out. Without
/// project headings, one of these with no project holds every row.
struct TreeProject {
    pi: Option<usize>,
    rows: Vec<Row>,
    /// Its rows show under it.
    open: bool,
    urgent: Option<RowState>,
}

/// The ids from `anchor` to `to`, both included, in the order `order` lists
/// them. Without the anchor in the list, `to` alone.
fn pick_range(
    order: &[SharedString],
    anchor: Option<&SharedString>,
    to: &SharedString,
) -> Vec<SharedString> {
    let end = order.iter().position(|p| p == to);
    let start = anchor.and_then(|a| order.iter().position(|p| p == a));
    match (start, end) {
        (Some(a), Some(b)) => order[a.min(b)..=a.max(b)].to_vec(),
        _ => vec![to.clone()],
    }
}

/// What a session's row says: the identifier of the Linear issue it was
/// started for, if any, then its title. The first title is
/// `ENG-412: <issue title>`; with the identifier before it, the title drops
/// its own copy so the row doesn't say it twice.
pub(super) fn row_title(title: &str, linear: Option<&str>) -> (Option<String>, String) {
    let Some(issue) = linear.filter(|l| !l.is_empty()) else {
        return (None, title.to_string());
    };
    let rest = title
        .strip_prefix(issue)
        .and_then(|r| r.strip_prefix(": ").or_else(|| r.strip_prefix(' ')))
        .map(str::trim_start)
        .filter(|r| !r.is_empty());
    (Some(issue.to_string()), rest.unwrap_or(title).to_string())
}

/// What a row says to screen readers: its issue and title, then its state.
pub(super) fn row_label(title: &str, linear: Option<&str>, state: RowState) -> String {
    let untitled = t!("session-untitled");
    let title = if title.is_empty() { &*untitled } else { title };
    let named = match row_title(title, linear) {
        (Some(issue), title) => format!("{issue} {title}"),
        (None, title) => title,
    };
    match state.word() {
        Some(word) => format!("{named}, {word}"),
        None => named,
    }
}

/// The list of Needs you, as the rail's rows know it.
const NEEDS_LIST: &str = "needs-you";

/// One session in the tree.
#[derive(Clone)]
pub(super) struct Row {
    pi: usize,
    ei: usize,
    /// Its place in its environment's list.
    si: usize,
    id: SharedString,
    title: SharedString,
    /// The Linear issue it was started for.
    linear: Option<SharedString>,
    agent: crate::agent::AgentKind,
    state: RowState,
    pr: Option<u64>,
    /// Its branch's pull request was merged or closed.
    pr_ended: bool,
    /// Unix seconds of its last activity.
    updated: u64,
    /// Not working and not archived yet: the same rule as
    /// the context menu's Archive.
    can_archive: bool,
    /// Archived: it never goes up to Needs you.
    settled: bool,
    /// It has a tab open. Without one the row is drawn dimmed.
    tab: bool,
    /// Its tab is pinned to the title bar: the row goes first in its
    /// project and shows a pin.
    pinned: bool,
    /// The part of the tree it sits in, a rule between one and the next
    /// (`sort_rows` sets it).
    band: Band,
    /// Its place in the order the user dragged its project's sessions into;
    /// `None` for a session that came since.
    manual: Option<usize>,
    /// Finished: it goes under its project's "N done" line
    /// (`tree_listing` sets it).
    done: bool,
    /// Sessions its agent opened fold under it (`crate::family`): its end
    /// shows how many, and shows or hides them.
    family: bool,
    /// Folded under its opener's row, and drawn there.
    kid: bool,
    /// It leads a swarm (`Shell::leads`): its end shows the helm.
    captain: bool,
    /// The line under its title (`Shell::row_headline`).
    headline: Option<SharedString>,
}

/// The parts of a project's sessions in the tree, top to bottom, with a rule
/// between one part and the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Band {
    /// Pinned to the title bar, in every order.
    Pinned,
    /// With a tab open, in the orders that set them apart.
    Open,
    #[default]
    Rest,
    /// Finished, folded into the "N done" line at the end of its project.
    Done,
}

/// Where each session sat when the pointer came over the tree: its place in
/// its list, and the part of the tree it was in.
pub(super) type HeldRows = std::collections::HashMap<SharedString, (usize, Band)>;

/// Puts `rows` in the order `sort` asks for. The sort is stable, so rows
/// that tie keep the environments' order. Pinned sessions go first in every
/// order; an order that moves sessions puts the ones with an open tab next,
/// each part in that order. Finished sessions (`Row::done`) go last. With
/// the pointer over the tree (`held`), every row stays where it was
/// instead: a row never leaves from under the pointer. A session that came
/// since goes first.
fn sort_rows(rows: &mut [Row], sort: Sort, held: Option<&HeldRows>) {
    match sort {
        Sort::Recent => rows.sort_by_key(|r| std::cmp::Reverse(r.updated)),
        Sort::Name => rows.sort_by_cached_key(|r| r.title.to_lowercase()),
        // Project by project without project headings; a session that
        // came since goes first, where the user sees it.
        Sort::Manual => rows.sort_by_key(|r| (r.pi, r.manual.map_or(0, |m| m + 1))),
    }
    let split = sort.open_tabs_first();
    for r in rows.iter_mut() {
        r.band = if r.done {
            Band::Done
        } else if r.pinned {
            Band::Pinned
        } else if split && r.tab {
            Band::Open
        } else {
            Band::Rest
        };
    }
    rows.sort_by_key(|r| r.band);
    if let Some(held) = held {
        for r in rows.iter_mut() {
            if let Some((_, band)) = held.get(&r.id) {
                r.band = *band;
            }
        }
        rows.sort_by_key(|r| held.get(&r.id).map_or(0, |(place, _)| place + 1));
    }
}

/// `order` with `moved` put in `target`'s place: the rows between them move
/// up or down one to make room, as when a card is put down on another.
fn move_onto(order: &mut Vec<SharedString>, moved: &SharedString, target: &SharedString) {
    let (Some(from), Some(to)) = (
        order.iter().position(|id| id == moved),
        order.iter().position(|id| id == target),
    ) else {
        return;
    };
    let id = order.remove(from);
    order.insert(to, id);
}

/// The orders after a drag in the tree: the project's own, and the one for
/// every project when that changes. With project headings only the project
/// dragged in goes to Manual; without them there is one order for all.
fn order_after_drag(grouped: bool, all: Sort, own: Option<Sort>) -> (Option<Sort>, Option<Sort>) {
    if !grouped {
        return (own, (all != Sort::Manual).then_some(Sort::Manual));
    }
    match own.unwrap_or(all) {
        Sort::Manual => (own, None),
        _ => (Some(Sort::Manual), None),
    }
}

/// The heading of Needs you, with how many wait.
fn needs_heading(n: usize) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .h(px(28.))
        .px(crate::ui::sp(8.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(div().flex_1().min_w_0().child(t!("session-needs-you")))
        .child(
            div()
                .flex_none()
                .ty(Type::Caption)
                .text_color(theme::needs_you())
                .child(n.to_string()),
        )
}

/// The rule between the sessions with an open tab and the rest.
fn tree_rule(grouped: bool) -> gpui::Div {
    div()
        .flex_none()
        .h(px(1.))
        .my(crate::ui::sp(4.))
        .mr(crate::ui::sp(8.))
        .ml(if grouped {
            px(14.) + crate::ui::sp(8.)
        } else {
            crate::ui::sp(8.)
        })
        .bg(theme::border_subtle())
}

/// The order of the Needs you list, as indices into `rows`, given as
/// `(id, state, last activity)`: what waits on the user, then what failed,
/// then failed checks, the newest first in each. While the pointer is over
/// the sidebar (`held`), the sessions listed when it came stay in their
/// places whatever their state now, and none joins: no row moves from under
/// the pointer.
pub(super) fn needs_order(
    rows: &[(SharedString, RowState, u64)],
    held: Option<&[SharedString]>,
) -> Vec<usize> {
    if let Some(held) = held {
        return held
            .iter()
            .filter_map(|id| rows.iter().position(|r| r.0 == *id))
            .collect();
    }
    let mut ix: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].1.wants()).collect();
    ix.sort_by_key(|&i| (rows[i].1.rank(), std::cmp::Reverse(rows[i].2)));
    ix
}

/// Whether project `pi` belongs in the picked tab, `chats` being the Chats
/// space while the Work and Chats tabs set it apart.
fn in_tab(pi: usize, chats: Option<usize>, chats_tab: bool) -> bool {
    chats.is_none_or(|chats| (pi == chats) == chats_tab)
}

impl Shell {
    /// The sessions of project `pi` the tree lists, in the projects list's
    /// order: archived ones only while archived sessions are shown, and
    /// none folded under its opener's row.
    fn tree_rows(&self, pi: usize, cx: &App) -> Vec<Row> {
        self.tree_rows_with(pi, false, cx)
    }

    fn ids_on_screen(&self) -> Vec<SharedString> {
        self.sessions_on_screen()
            .into_iter()
            .map(|(_, id)| id)
            .collect()
    }

    /// `tree_rows`, with the folded sessions as rows of their own when
    /// `kids` is set, for a search.
    fn tree_rows_with(&self, pi: usize, kids: bool, cx: &App) -> Vec<Row> {
        let Some(project) = self.projects.get(pi) else {
            return Vec::new();
        };
        let on_screen = self.ids_on_screen();
        let mut rows = Vec::new();
        for (ei, env) in project.environments.iter().enumerate() {
            let checks = self.env_checks(pi, ei, cx);
            for (si, s) in env.sessions.iter().enumerate() {
                // An archived session still on screen keeps its row.
                if s.settled && !self.show_settled && !on_screen.contains(&s.id) {
                    continue;
                }
                let Some(status) = self.row_status(s).or(kids.then(|| Shell::kid_status(s))) else {
                    continue;
                };
                let mut row = self.tree_row_of((pi, ei, si), status, checks, cx);
                row.family = !kids && self.family(&s.id).is_some();
                rows.push(row);
            }
        }
        rows
    }

    /// The row of session `si` of environment `ei` in project `pi`, in
    /// `status`, its environment's `checks` as `env_checks` gives them.
    fn tree_row_of(
        &self,
        (pi, ei, si): (usize, usize, usize),
        status: Status,
        (ci, pr, pr_ended): (Option<ci::State>, Option<u64>, bool),
        cx: &App,
    ) -> Row {
        let project = &self.projects[pi];
        let s = &project.environments[ei].sessions[si];
        Row {
            pi,
            ei,
            si,
            id: s.id.clone(),
            title: s.title.clone(),
            linear: s.issue_key(),
            agent: s.agent,
            state: RowState::of(status, ci),
            pr,
            pr_ended,
            updated: s.updated,
            can_archive: !s.settled && s.status != Status::Working,
            settled: s.settled,
            tab: self.strip.session_tab(&s.id).is_some(),
            pinned: self.is_pinned(&s.id),
            band: Band::Rest,
            manual: project.session_order.iter().position(|id| *id == s.id),
            done: false,
            family: false,
            kid: false,
            captain: self.leads(s),
            headline: self.row_headline(s, cx),
        }
    }

    /// The rows of the sessions folded under `root`'s row, for when they
    /// show under it.
    fn kid_rows(&self, root: &str, cx: &App) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .family_members(root)
            .into_iter()
            .filter_map(|(pi, ei, s)| {
                let si = self.projects[pi].environments[ei].session_index(&s.id)?;
                let mut row = self.tree_row_of(
                    (pi, ei, si),
                    Shell::kid_status(s),
                    self.env_checks(pi, ei, cx),
                    cx,
                );
                row.kid = true;
                Some(row)
            })
            .collect();
        // What asks or works first, then the newest.
        rows.sort_by_key(|r| (r.state.rank(), std::cmp::Reverse(r.updated)));
        rows
    }

    /// What the tree shows, project by project: each project's rows in the
    /// chosen order, whether they show under it, and the most urgent state
    /// among them. Without project headings, every row in one list. `query`
    /// narrows to the titles it matches and opens every project.
    fn tree_listing(&self, query: Option<&str>, cx: &App) -> Vec<TreeProject> {
        let layout = crate::tab_layout::current();
        let held = self.rail.tree_held.as_ref();
        // Listed in Needs you instead, so each session shows once. The
        // Sessions menu, which searches, has them all.
        let above: Vec<SharedString> = if query.is_none() {
            self.needs_rows(cx).into_iter().map(|r| r.id).collect()
        } else {
            Vec::new()
        };
        // Finished sessions fold into one line per project, but not in a
        // search, nor the one on screen, which would vanish from under the
        // user, nor a pinned one, which says why it is first.
        // In the Profiles layout, only the projects of what it shows, always
        // under their headings.
        let listing = self.profile_listing().filter(|_| query.is_none());
        let group = layout.group || listing.is_some();
        let quiet = if listing.is_some() {
            layout.quiet.in_profile()
        } else {
            layout.quiet
        };
        let fold_done = group && query.is_none();
        let active = self.active_session_id();
        // Listed in the Chats tab instead (`render_chats`); a search
        // still finds them here.
        let chats = self.chats_apart().filter(|_| query.is_none());
        // A profile lists its archived sessions under their own line.
        let apart = listing.is_some() && !self.index_shown();
        let on_screen = self.ids_on_screen();
        let rows_of = |pi: usize| {
            if chats == Some(pi) {
                return Vec::new();
            }
            let mut rows = self.tree_rows_with(pi, query.is_some(), cx);
            rows.retain(|r| !above.contains(&r.id));
            if apart {
                rows.retain(|r| !r.settled || on_screen.contains(&r.id));
            }
            if fold_done {
                for r in &mut rows {
                    r.done = folds_as_done(
                        r.state,
                        r.pr_ended,
                        r.pinned,
                        active.as_ref() == Some(&r.id),
                    );
                }
            }
            if let Some(q) = query {
                // The issue too: the agent may have retitled the session.
                rows.retain(|r| {
                    r.title.to_lowercase().contains(q)
                        || r.linear
                            .as_ref()
                            .is_some_and(|l| l.to_lowercase().contains(q))
                });
            }
            rows
        };
        if !group {
            let mut rows: Vec<Row> = (0..self.projects.len()).flat_map(rows_of).collect();
            sort_rows(&mut rows, layout.sort, held);
            return vec![TreeProject {
                pi: None,
                rows,
                open: true,
                urgent: None,
            }];
        }
        let mut out = Vec::new();
        let listed = listing.unwrap_or_else(|| (0..self.projects.len()).collect());
        for pi in listed {
            let project = &self.projects[pi];
            if chats == Some(pi) {
                continue;
            }
            let mut rows = rows_of(pi);
            if query.is_some() && rows.is_empty() {
                continue;
            }
            sort_rows(&mut rows, project.sort.unwrap_or(layout.sort), held);
            let busy = rows.iter().any(|r| r.state.busy());
            let here = pi == self.active_project;
            let user = self.rail.tree_open.get(&project.path).copied();
            let index_open = self.index_open(pi).filter(|_| query.is_none());
            let open = if let Some(open) = index_open {
                open
            } else if query.is_some() {
                true
            } else {
                match project_open(quiet, busy, here, user) {
                    Some(open) => open,
                    None => continue,
                }
            };
            let urgent = rows
                .iter()
                .map(|r| r.state)
                .filter(|s| *s != RowState::Idle)
                .min_by_key(|s| s.rank());
            out.push(TreeProject {
                pi: Some(pi),
                rows,
                open,
                urgent,
            });
        }
        out
    }

    /// Where every session sits now, to hold it there while the pointer is
    /// over the tree.
    fn tree_places(&self, cx: &App) -> HeldRows {
        self.tree_listing(None, cx)
            .into_iter()
            .flat_map(|p| {
                p.rows
                    .into_iter()
                    .enumerate()
                    .map(|(place, r)| (r.id, (place, r.band)))
            })
            .collect()
    }

    /// Every session as a Needs you dismissal of it now would be, in every
    /// project.
    pub(super) fn session_dismissals<'a>(
        &'a self,
        cx: &'a App,
    ) -> impl Iterator<Item = super::needs_extras::Dismissal> + 'a {
        (0..self.projects.len())
            .flat_map(move |pi| self.tree_rows(pi, cx))
            .map(|r| super::needs_extras::Dismissal::session(&r.id, r.state, r.updated))
    }

    /// The sessions in Needs you, in its order. None while the sidebar
    /// doesn't show the list: the tree keeps them then.
    fn needs_rows(&self, cx: &App) -> Vec<Row> {
        // All projects keeps every session in its project.
        if !self.needs_list_shown() || self.index_shown() {
            return Vec::new();
        }
        let mut rows: Vec<Row> = (0..self.projects.len())
            .filter(|&pi| self.in_picked_tab(pi) && self.in_shown_profile(pi))
            .flat_map(|pi| self.tree_rows(pi, cx))
            .filter(|r| !r.settled)
            .filter(|r| {
                let d = super::needs_extras::Dismissal::session(&r.id, r.state, r.updated);
                !self.rail.needs_dismissed.contains(&d)
            })
            .collect();
        let keys: Vec<_> = rows
            .iter()
            .map(|r| (r.id.clone(), r.state, r.updated))
            .collect();
        let order = needs_order(&keys, self.rail.needs_held.as_deref());
        let mut picked: Vec<Option<Row>> = rows.drain(..).map(Some).collect();
        order.into_iter().filter_map(|i| picked[i].take()).collect()
    }

    /// The pointer came over the sidebar (`over`) or left it: hold Needs you
    /// and the tree as they are until it leaves, so no row moves from under
    /// it, or let them go.
    pub(super) fn hold_rail_rows(&mut self, over: bool, cx: &App) {
        if !crate::tab_layout::current().tree() && !self.profiles_on() {
            return;
        }
        // Needs you first: what it lists is what the tree leaves out.
        self.rail.needs_held = None;
        self.rail.tree_held = None;
        if over {
            self.rail.needs_held = Some(self.needs_rows(cx).into_iter().map(|r| r.id).collect());
            self.rail.tree_held = Some(self.tree_places(cx));
        }
    }

    /// The projects with an order of their own, ticked in the tree menu's
    /// Select projects list.
    pub(super) fn tree_sort_picked(&self) -> Vec<usize> {
        (0..self.projects.len())
            .filter(|&pi| self.projects[pi].sort.is_some())
            .collect()
    }

    /// The order the tree menu shows picked: the one for every project, or,
    /// on Select projects, the one the ticked projects share. `None` when
    /// they have different ones.
    pub(super) fn tree_menu_sort(&self) -> Option<Sort> {
        let all = crate::tab_layout::current().sort;
        let picked = self.tree_sort_picked();
        if !self.rail.tree_sort_select || picked.is_empty() {
            return Some(all);
        }
        let first = self.projects[picked[0]].sort;
        picked
            .iter()
            .all(|&pi| self.projects[pi].sort == first)
            .then_some(first)
            .flatten()
    }

    /// An order picked in the tree menu: for the ticked projects on Select
    /// projects, else for every project.
    pub(super) fn set_tree_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.drop_pick();
        let picked = self.tree_sort_picked();
        if self.rail.tree_sort_select && !picked.is_empty() {
            for pi in picked {
                self.projects[pi].sort = Some(sort);
            }
            self.save(cx);
        } else {
            let layout = crate::tab_layout::current().with(|l| l.sort = sort);
            self.apply_tab_layout(layout, None, cx);
        }
    }

    /// The tree menu's Applies to. All projects takes every project back to
    /// the one order; what was dragged by hand stays for Manual.
    pub(super) fn set_tree_sort_scope(&mut self, select: bool, cx: &mut Context<Self>) {
        self.rail.tree_sort_select = select;
        if !select && !self.tree_sort_picked().is_empty() {
            for p in &mut self.projects {
                p.sort = None;
            }
            self.save(cx);
        }
        cx.notify();
    }

    /// Ticks project `pi` in the Select projects list, giving it the order
    /// the menu shows, or unticks it back to the order for every project.
    pub(super) fn toggle_tree_sort_project(&mut self, pi: usize, cx: &mut Context<Self>) {
        let shown = self
            .tree_menu_sort()
            .unwrap_or(crate::tab_layout::current().sort);
        if let Some(p) = self.projects.get_mut(pi) {
            p.sort = match p.sort {
                Some(_) => None,
                None => Some(shown),
            };
            self.save(cx);
            cx.notify();
        }
    }

    /// The sessions the tree shows, top to bottom: what Shift+click picks
    /// a range of.
    fn tree_order(&self, cx: &App) -> Vec<SharedString> {
        let needs = self.needs_rows(cx).into_iter().map(|r| r.id);
        let done_open = |pi: Option<usize>| {
            pi.and_then(|pi| self.projects.get(pi))
                .is_some_and(|p| p.done_open)
        };
        let tree = self
            .tree_listing(None, cx)
            .into_iter()
            .filter(|p| p.open)
            .flat_map(|p| {
                let shown = done_open(p.pi);
                p.rows
                    .into_iter()
                    .filter(move |r| shown || r.band != Band::Done)
                    .map(|r| r.id)
            });
        let archived = self.archived_rows(cx).0.into_iter().map(|r| r.id);
        needs.chain(tree).chain(archived).collect()
    }

    /// Session `d` dropped on the tree's row of session `target`, in the
    /// same project: it takes that row's place. That project's order becomes
    /// Manual, starting from what the tree shows, so no other row jumps; the
    /// other projects keep theirs. Without project headings there is one
    /// order for every project, and it becomes Manual.
    fn drop_session_on_tree_row(
        &mut self,
        d: &super::drag::DraggedSession,
        target: SharedString,
        cx: &mut Context<Self>,
    ) {
        self.lifted = None;
        let place = |id: &SharedString| self.session_place(id).map(|(pi, _)| pi);
        let pi = match (place(&d.id), place(&target)) {
            (Some(a), Some(b)) if a == b && d.id != target => a,
            _ => return cx.notify(),
        };
        // What the tree shows now, rows held under the pointer and all.
        let mut order: Vec<SharedString> = self
            .tree_listing(None, cx)
            .into_iter()
            .flat_map(|p| p.rows)
            .filter(|r| r.pi == pi)
            .map(|r| r.id)
            .collect();
        move_onto(&mut order, &d.id, &target);
        // Sessions the tree doesn't show now, archived ones, keep their
        // places after the rest.
        let project = &mut self.projects[pi];
        let rest: Vec<SharedString> = project
            .session_order
            .iter()
            .filter(|id| !order.contains(id))
            .cloned()
            .collect();
        order.extend(rest);
        project.session_order = order;
        let layout = crate::tab_layout::current();
        let (own, all) = order_after_drag(layout.group, layout.sort, project.sort);
        project.sort = own;
        match all {
            Some(sort) => self.apply_tab_layout(layout.with(|l| l.sort = sort), None, cx),
            None => self.save(cx),
        }
        // The pointer is still over the tree: hold the rows where they are now.
        if self.rail.tree_held.take().is_some() {
            self.rail.tree_held = Some(self.tree_places(cx));
        }
        cx.notify();
    }

    /// A tree row clicked with Ctrl (Cmd) or Shift: Ctrl adds the session to
    /// the pick or takes it out, Shift picks the rows from the last one
    /// clicked. Picking here drops a pick made in the projects list.
    fn click_tree_pick(&mut self, id: SharedString, shift: bool, cx: &mut Context<Self>) {
        self.rail.pick.clear();
        self.rail.pick_anchor = None;
        if shift {
            let order = self.tree_order(cx);
            // From the open session when nothing was clicked yet.
            let anchor = self
                .rail
                .tree_pick_anchor
                .clone()
                .or_else(|| self.active_session_id());
            // Without a listed anchor the row is picked alone and anchors
            // the next Shift+click.
            let anchor = anchor.filter(|a| order.contains(a));
            for id in pick_range(&order, anchor.as_ref(), &id) {
                if !self.rail.tree_pick.contains(&id) {
                    self.rail.tree_pick.push(id);
                }
            }
            self.rail.tree_pick_anchor = anchor.or(Some(id));
        } else {
            match self.rail.tree_pick.iter().position(|p| *p == id) {
                Some(i) => {
                    self.rail.tree_pick.remove(i);
                }
                None => self.rail.tree_pick.push(id.clone()),
            }
            self.rail.tree_pick_anchor = Some(id);
        }
        cx.notify();
    }

    /// The picked sessions that still exist: their project, environment and id.
    fn tree_picked(&self) -> Vec<(usize, usize, SharedString)> {
        self.rail
            .tree_pick
            .iter()
            .filter_map(|id| {
                let (pi, ei) = self.session_place(id)?;
                Some((pi, ei, id.clone()))
            })
            .collect()
    }

    /// Pins every picked session to the title bar, or unpins them all when
    /// they all are.
    fn pin_tree_picked(&mut self, cx: &mut Context<Self>) {
        let picked = self.tree_picked();
        let pin = !picked.iter().all(|(_, _, id)| self.is_pinned(id));
        for (pi, ei, id) in picked {
            if self.is_pinned(&id) != pin {
                self.set_pinned(pi, ei, id, pin, None, cx);
            }
        }
        self.drop_pick();
        cx.notify();
    }

    /// Archives the picked sessions that are not working.
    fn archive_tree_picked(&mut self, cx: &mut Context<Self>) {
        for (path, ids) in self.picked_by_env() {
            self.archive_sessions(&path, &ids, cx);
        }
        self.drop_pick();
        cx.notify();
    }

    /// Closes the tabs of the picked sessions; the sessions stay in the tree.
    fn close_tree_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (path, ids) in self.picked_by_env() {
            for id in ids {
                while let Some(i) = self.strip.session_tab(&id) {
                    self.discard_tab(i, window, cx);
                }
                self.retire_if_hidden(&path, &id, cx);
            }
        }
        self.drop_pick();
        self.save(cx);
        cx.notify();
    }

    /// The picked sessions, grouped by the environment that holds them.
    fn picked_by_env(&self) -> Vec<(std::path::PathBuf, Vec<String>)> {
        let mut out: Vec<(std::path::PathBuf, Vec<String>)> = Vec::new();
        for (pi, ei, id) in self.tree_picked() {
            let path = &self.projects[pi].environments[ei].path;
            match out.iter_mut().find(|(p, _)| p == path) {
                Some((_, ids)) => ids.push(id.to_string()),
                None => out.push((path.clone(), vec![id.to_string()])),
            }
        }
        out
    }

    /// What the picked sessions allow: archive and close.
    fn tree_pick_allows(&self, picked: &[(usize, usize, SharedString)]) -> (bool, bool) {
        let can_archive = picked.iter().any(|(pi, ei, id)| {
            let env = &self.projects[*pi].environments[*ei];
            env.session_index(id)
                .and_then(|i| env.sessions.get(i))
                .is_some_and(|s| !s.settled && s.status != Status::Working)
        });
        let can_close = picked
            .iter()
            .any(|(_, _, id)| self.strip.session_tab(id).is_some());
        (can_archive, can_close)
    }

    /// A right-click on session `si` of the tree. On a picked session, while
    /// more than one is picked, the menu acts on all of them, as the bar
    /// does. Another session drops the pick.
    fn open_tree_menu(
        &mut self,
        pi: usize,
        ei: usize,
        si: usize,
        at: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let on_pick = self
            .projects
            .get(pi)
            .and_then(|p| p.environments.get(ei))
            .and_then(|e| e.sessions.get(si))
            .is_some_and(|s| self.rail.tree_pick.contains(&s.id));
        let target = if on_pick && self.tree_picked().len() > 1 {
            MenuTarget::TreePicked
        } else {
            self.drop_pick();
            MenuTarget::TreeSession(pi, ei, si)
        };
        self.menu = Some(ContextMenu { target, at });
        cx.notify();
    }

    /// The menu of a right-click on one of several picked sessions: the
    /// bar's actions, on all of them.
    pub(super) fn render_tree_pick_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let picked = self.tree_picked();
        let n = picked.len();
        let (can_archive, can_close) = self.tree_pick_allows(&picked);
        let all_pinned = picked.iter().all(|(_, _, id)| self.is_pinned(id));
        let removable = self.picked_archived();
        ui::menu_panel("tree-pick-menu", 240.)
            .child(
                div()
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(t!("session-pick-count", count = n)),
            )
            .when(crate::tab_layout::current().pinned_bar(), |d| {
                d.child(
                    ui::menu_item(
                        "tpm-pin",
                        if all_pinned { "pin-off" } else { "pin" },
                        if all_pinned {
                            t!("session-pick-unpin")
                        } else {
                            t!("session-pick-pin")
                        },
                        false,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.pin_tree_picked(cx);
                    })),
                )
            })
            .child(
                ui::menu_item(
                    "tpm-archive",
                    "archive02",
                    t!("session-pick-archive"),
                    false,
                    can_archive,
                )
                .when(can_archive, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.archive_tree_picked(cx);
                    }))
                }),
            )
            .child(
                ui::menu_item(
                    "tpm-close",
                    "cancel-circle",
                    t!("session-pick-close"),
                    false,
                    can_close,
                )
                .when(can_close, |d| {
                    d.on_click(cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.close_tree_picked(window, cx);
                    }))
                }),
            )
            .when(!removable.is_empty(), |d| {
                d.child(
                    ui::menu_item(
                        "tpm-remove",
                        "delete02",
                        t!("session-pick-remove"),
                        true,
                        true,
                    )
                    // action: none, asks first about the picked sessions.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_remove_archived(removable.clone(), window, cx)
                    })),
                )
            })
            .into_any_element()
    }

    /// "N selected" and what to do with the picked sessions, under the tree.
    fn render_tree_pick_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picked = self.tree_picked();
        if picked.is_empty() {
            return None;
        }
        let n = picked.len();
        let (can_archive, can_close) = self.tree_pick_allows(&picked);
        let removable = self.picked_archived();
        let pin_bar = crate::tab_layout::current().pinned_bar();
        let all_pinned = picked.iter().all(|(_, _, id)| self.is_pinned(id));
        let action = |id: &'static str, icon_name: &'static str, tip: SharedString, on: bool| {
            // gpui has no disabled state to give screen readers: without a
            // click handler the button offers no action, and this says why.
            ui::icon_button(id, icon_name, 14., tip).when(!on, |d| {
                d.opacity(0.4)
                    .cursor_default()
                    .aria_description(t!("session-pick-unavailable"))
            })
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(4.))
                .mt(crate::ui::sp(4.))
                .h(px(28.))
                .pl(crate::ui::sp(8.))
                .pr(crate::ui::sp(4.))
                .rounded(crate::ui::rad(8.))
                .bg(theme::selection_strong())
                .ty(Type::Label)
                .text_color(theme::content())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(t!("session-pick-selected", count = n)),
                )
                .when(pin_bar, |d| {
                    d.child(
                        action(
                            "tree-pick-pin",
                            if all_pinned { "pin-off" } else { "pin" },
                            if all_pinned {
                                t!("session-pick-unpin")
                            } else {
                                t!("session-pick-pin")
                            },
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.pin_tree_picked(cx))),
                    )
                })
                .child(
                    action(
                        "tree-pick-archive",
                        "archive02",
                        t!("session-pick-archive-tip"),
                        can_archive,
                    )
                    .when(can_archive, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.archive_tree_picked(cx)))
                    }),
                )
                .child(
                    action(
                        "tree-pick-close",
                        "cancel-circle",
                        t!("session-pick-close-tip"),
                        can_close,
                    )
                    .when(can_close, |d| {
                        d.on_click(
                            cx.listener(|this, _, window, cx| this.close_tree_picked(window, cx)),
                        )
                    }),
                )
                .when(!removable.is_empty(), |d| {
                    d.child(
                        ui::icon_button(
                            "tree-pick-remove",
                            "delete02",
                            14.,
                            t!("session-pick-remove"),
                        )
                        // action: none, asks first about the picked sessions.
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.ask_remove_archived(removable.clone(), window, cx)
                            },
                        )),
                    )
                })
                .child(
                    ui::icon_button("tree-pick-clear", "cancel01", 14., t!("session-pick-clear"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drop_pick();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The checks and the pull request of environment `ei`'s branch, for a
    /// git worktree; the main checkout's branch is no one session's.
    fn env_checks(&self, pi: usize, ei: usize, cx: &App) -> (Option<ci::State>, Option<u64>, bool) {
        let Some(project) = self.projects.get(pi) else {
            return (None, None, false);
        };
        let Some(env) = project.environments.get(ei).filter(|e| !e.is_checkout) else {
            return (None, None, false);
        };
        let Some(repo) = self.ci.read(cx).repo(&project.path) else {
            return (None, None, false);
        };
        (
            repo.branch_state(&env.branch).map(|(s, _)| s),
            repo.pr_of(&env.branch).map(|p| p.number),
            repo.pr_ended(&env.branch),
        )
    }

    /// What session `id` of environment `ei` in project `pi` is doing, as its
    /// row says it.
    pub(super) fn session_state(&self, pi: usize, ei: usize, id: &str, cx: &App) -> RowState {
        let status = self
            .projects
            .get(pi)
            .and_then(|p| p.environments.get(ei))
            .and_then(|e| e.sessions.get(e.session_index(id)?))
            .map_or(Status::Idle, |s| {
                self.row_status(s).unwrap_or_else(|| Shell::kid_status(s))
            });
        RowState::of(status, self.env_checks(pi, ei, cx).0)
    }

    /// The tree; in the Sessions menu (`menu`), narrowed to the titles its
    /// search matches. `heading` puts "Sessions" and its + above it.
    pub(super) fn render_session_tree(
        &self,
        menu: bool,
        heading: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = crate::tab_layout::current();
        // The Profiles layout, where a row has its mark at the end.
        let plain = !menu && self.profiles_on();
        let query = menu
            .then(|| self.rail.tree_filter.read(cx).text().trim().to_lowercase())
            .filter(|q| !q.is_empty());
        let mut list = div()
            .id("session-tree")
            .role(gpui::Role::Tree)
            .aria_label(t!("session-tree-label"))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(1.))
            // A pinned tab dragged back down unpins.
            .drag_over::<super::drag::DraggedTab>(|s, _, _, _| s.bg(theme::fill_hover()))
            .on_drop(cx.listener(|this, d: &super::drag::DraggedTab, _, cx| {
                this.lifted_tab = None;
                this.unpin_tab(d.id, cx)
            }))
            // The rows hold their places while the pointer is over the
            // tree, and take the order's again once it leaves. In the
            // sidebar the whole rail holds them (`hold_rail_rows`).
            .when(menu, |d| {
                d.on_hover(cx.listener(|this, over: &bool, _, cx| {
                    this.rail.tree_held = over.then(|| this.tree_places(cx));
                    cx.notify();
                }))
            });
        if heading {
            list = list.child(self.render_tree_heading(cx));
        }
        let mut listed = self.tree_listing(query.as_deref(), cx);
        if layout.group {
            let projects = listed.iter().filter_map(|p| p.pi).map(|pi| {
                let path = self.projects[pi].path.display();
                (path.to_string().into(), RailRow::Project(pi))
            });
            for line in self.rail.motion.rows("tree", projects.collect()) {
                // A project that went has nothing left to draw.
                let parts = match line.row {
                    RailRow::Project(pi) if !line.leaving => {
                        let project = listed.iter_mut().find(|p| p.pi == Some(pi));
                        let project =
                            project.map(|p| (p.open, p.urgent, std::mem::take(&mut p.rows)));
                        project.map_or_else(Vec::new, |(open, urgent, rows)| {
                            self.render_tree_group(pi, open, urgent, rows, (&layout, plain), cx)
                        })
                    }
                    _ => Vec::new(),
                };
                list = list.child(line.draw(ROW_GAP, parts));
            }
        } else {
            for project in listed {
                let lines = self.tree_lines(project.rows, 0, plain);
                list = list.children(self.render_rail_rows("tree-flat", lines, None, &layout, cx));
            }
        }
        if !menu {
            list = list.children(self.render_archived(&layout, cx));
        }
        // Sessions picked with Ctrl or Shift get the bar that acts on them;
        // not in the Sessions menu, which closes on the first click.
        list.when(!menu, |d| d.children(self.render_tree_pick_bar(cx)))
            .into_any_element()
    }

    /// The lines a list of sessions shows: the live ones with a rule between
    /// their bands, then the line for the `done` finished ones. The Profiles
    /// layout, `plain`, has no rules.
    fn tree_lines(&self, rows: Vec<Row>, done: usize, plain: bool) -> Vec<(SharedString, RailRow)> {
        let open_id = self.active_session_id();
        let mut lines = Vec::with_capacity(rows.len());
        let mut band = None;
        for row in rows {
            if !plain && band.is_some_and(|b| b != row.band) {
                lines.push((format!("rule-{:?}", row.band).into(), RailRow::Rule));
            }
            band = Some(row.band);
            let selected = open_id.as_ref() == Some(&row.id);
            let key = format!("session-{}", row.id).into();
            lines.push((key, RailRow::Session(Box::new(row), selected)));
        }
        if done > 0 {
            lines.push(("done".into(), RailRow::Done(done)));
        }
        lines
    }

    /// Project `pi` of the tree: its heading and, while it is open, its
    /// sessions, the finished ones folded into one line.
    fn render_tree_group(
        &self,
        pi: usize,
        open: bool,
        urgent: Option<RowState>,
        rows: Vec<Row>,
        (layout, plain): (&TabLayout, bool),
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let path = self.projects[pi].path.display();
        let fold = self.rail.motion.fold(format!("tree-{path}"), open);
        let urgent = urgent.filter(|_| !open);
        let mut out = Vec::new();
        // The Chats entry of All projects is its project's heading.
        if !self.rail.index.is_chats(plain) {
            let head = self.render_tree_project(pi, rows.len(), (open, fold.t), urgent, layout, cx);
            out.push(head.into_any_element());
        }
        if fold.drawn() {
            let (rows, hidden) = if plain {
                self.shown_rows(Some(pi), rows)
            } else {
                (rows, 0)
            };
            let (done, live): (Vec<Row>, Vec<Row>) =
                rows.into_iter().partition(|r| r.band == Band::Done);
            let mut lines = self.tree_lines(live, done.len(), plain);
            if hidden > 0 {
                let at = lines.len() - usize::from(!done.is_empty());
                lines.insert(at, ("more".into(), RailRow::More(pi, hidden)));
            }
            let list = format!("tree-{path}");
            let rows = self.render_rail_rows(&list, lines, Some((pi, done)), layout, cx);
            out.extend(fold.rows(ROW_GAP, rows));
        }
        out
    }

    /// The rail's list `list` as it draws now, with the rows on their way
    /// out. `done` is the project whose finished sessions fold under its Done
    /// line, and those sessions.
    fn render_rail_rows(
        &self,
        list: &str,
        lines: Vec<(SharedString, RailRow)>,
        mut done: Option<(usize, Vec<Row>)>,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let needs = list == NEEDS_LIST;
        let mut out = Vec::with_capacity(lines.len());
        for line in self.rail.motion.rows(list.to_string(), lines) {
            let parts = match &line.row {
                RailRow::Session(row, selected) if line.leaving => self
                    .render_gone_row(row, *selected, needs, layout, cx)
                    .into_iter()
                    .collect(),
                RailRow::Session(row, selected) => {
                    self.render_tree_row((**row).clone(), *selected, needs, layout, cx)
                }
                RailRow::Rule => vec![tree_rule(layout.group).into_any_element()],
                RailRow::Done(n) if !line.leaving => match done.take() {
                    Some((pi, rows)) => self.render_tree_done_group(pi, *n, rows, layout, cx),
                    None => Vec::new(),
                },
                RailRow::More(pi, n) if !line.leaving => {
                    vec![self.render_more_rows(*pi, *n, cx).into_any_element()]
                }
                RailRow::NeedsYou(n) => vec![needs_heading(*n).into_any_element()],
                RailRow::Extra(i, extra) => vec![self.render_needs_extra(*i, extra.clone(), cx)],
                // With the gap above it, 8.
                RailRow::Space => {
                    let h = crate::ui::sp(8.) - crate::ui::sp(ROW_GAP);
                    vec![div().h(h).into_any_element()]
                }
                _ => Vec::new(),
            };
            out.push(line.draw(ROW_GAP, parts));
        }
        out
    }

    /// A session's row on its way out, as it was drawn last. Nothing when
    /// its environment went with it.
    fn render_gone_row(
        &self,
        row: &Row,
        selected: bool,
        needs: bool,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.projects.get(row.pi)?.environments.get(row.ei)?;
        let id = SharedString::from(format!("gone-{}", row.id));
        let row = self.render_tree_row_alone(row.clone(), selected, needs, None, layout, cx);
        // Under a name of its own: the session may show elsewhere already.
        Some(div().id(id).child(row).into_any_element())
    }

    /// Project `pi`'s "N done" line and, while it is open, those sessions.
    fn render_tree_done_group(
        &self,
        pi: usize,
        n: usize,
        rows: Vec<Row>,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.projects[pi].done_open;
        let list = format!("done-{}", self.projects[pi].path.display());
        let fold = self.rail.motion.fold(list.clone(), shown);
        let head = self.render_tree_done(pi, n, (shown, fold.t), cx);
        let mut out = vec![head.into_any_element()];
        if fold.drawn() {
            let open_id = self.active_session_id();
            let lines = rows.into_iter().map(|row| {
                let selected = open_id.as_ref() == Some(&row.id);
                let key = format!("session-{}", row.id).into();
                (key, RailRow::Session(Box::new(row), selected))
            });
            let rows = self.render_rail_rows(&list, lines.collect(), None, layout, cx);
            out.extend(fold.rows(ROW_GAP, rows));
        }
        out
    }

    /// Needs you: the sessions of every project that wait on the user or
    /// failed, the worst first, with their count. Nothing while none does.
    pub(super) fn render_needs_you(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.needs_rows(cx);
        let extras = self.needs_extras(cx);
        let layout = crate::tab_layout::current();
        let n = rows.len() + extras.len();
        let mut lines = Vec::new();
        if n > 0 {
            lines.push(("heading".into(), RailRow::NeedsYou(n)));
            let open_id = self.active_session_id();
            lines.extend(rows.into_iter().map(|row| {
                let selected = open_id.as_ref() == Some(&row.id);
                let key = format!("session-{}", row.id).into();
                (key, RailRow::Session(Box::new(row), selected))
            }));
            lines.extend(super::needs_extras::rail_rows(extras));
            lines.push(("space".into(), RailRow::Space));
        }
        // Tracked while it is empty too, so the first row to come grows in.
        let rows = self.render_rail_rows(NEEDS_LIST, lines, None, &layout, cx);
        if rows.is_empty() {
            return None;
        }
        Some(
            div()
                .id("needs-you")
                .role(gpui::Role::Tree)
                .aria_label(t!("session-needs-you-label", count = n))
                .flex()
                .flex_col()
                .gap(crate::ui::sp(1.))
                .children(rows)
                .into_any_element(),
        )
    }

    /// The Chats space, while the Work and Chats tabs keep it out of the
    /// projects. Narrowed, the tabs hide and it stays a project tile.
    pub(super) fn chats_apart(&self) -> Option<usize> {
        if !self.work_chats_tabs_drawn() {
            return None;
        }
        let root = crate::model::chats_root();
        self.projects.iter().position(|p| p.path == root)
    }

    /// Whether project `pi`'s sessions belong in the picked tab: Chats in the
    /// Chats tab, the others in Work. Without the tabs, every project does.
    pub(super) fn in_picked_tab(&self, pi: usize) -> bool {
        in_tab(pi, self.chats_apart(), self.rail.chats_tab)
    }

    /// The projects piece lists the chats: the Chats tab is picked and the
    /// tabs are in the sidebar to switch back.
    pub(super) fn chats_tab_shown(&self) -> bool {
        self.rail.chats_tab && self.work_chats_tabs_drawn()
    }

    /// The tabs are on screen to switch with: not narrowed to icons, in the
    /// strip, which draws a piece as its icon alone, or in a folded segment.
    /// Otherwise Chats stays among the projects, so it can't be lost.
    pub(super) fn work_chats_tabs_drawn(&self) -> bool {
        let Some((si, _)) = self.sidebar.find(&crate::sidebar::Piece::WorkChats) else {
            return false;
        };
        let section = &self.sidebar.sections[si];
        !self.rail_narrow()
            && section.mode != crate::sidebar::Mode::Strip
            && !(section.collapsible && section.collapsed)
    }

    /// Picks the Chats tab, or Work. Needs you lists the new tab's sessions
    /// at once, held again if the pointer holds it.
    pub(super) fn pick_chats_tab(&mut self, chats: bool, cx: &mut Context<Self>) {
        self.rail.chats_tab = chats;
        if self.rail.needs_held.is_some() {
            self.hold_rail_rows(true, cx);
        }
        cx.notify();
    }

    /// Work and Chats, as two tabs the width of the sidebar. One fill sits
    /// under both and slides to the tab picked, as the tab bar's does.
    pub(super) fn render_work_chats_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let chats = self.rail.chats_tab;
        let mut fill = self.rail.chats_fill.get();
        let slide = fill.note(chats, Instant::now());
        self.rail.chats_fill.set(fill);
        let to = fill_place(chats);
        let place = |d: gpui::Div, at: f32| d.left(relative(at * 0.5));
        let under = div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(relative(0.5))
            .rounded(crate::ui::rad(ui::RADIUS_SM))
            .bg(theme::fill_selected());
        let under = match slide {
            Some((turn, from)) => under
                .with_animation(
                    ("rail-work-chats-fill", turn),
                    gpui::Animation::new(ui::motion::FAST).with_easing(ui::motion::ease_out),
                    move |d, t| place(d, from + (to - from) * t),
                )
                .into_any_element(),
            None => place(under, to).into_any_element(),
        };
        let tab = |id: &'static str, icon: &'static str, label: SharedString, on: bool| {
            ui::segment(id, Some(icon), label, on)
                .flex_1()
                .justify_center()
                // The fill under both tabs shows which is picked.
                .bg(gpui::transparent_black())
        };
        ui::segmented()
            .id("rail-work-chats")
            .w_full()
            .my(px(2.))
            .role(gpui::Role::RadioGroup)
            .aria_label(t!("sidebar-piece-work-chats"))
            .child(
                // No gap between the tabs: the fill moves by halves.
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .child(under)
                    .child(
                        // action: none, switches which list the sidebar shows.
                        tab("rail-tab-work", "folder01", t!("sidebar-tab-work"), !chats)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_chats_tab(false, cx))),
                    )
                    .child(
                        // action: none, switches which list the sidebar shows.
                        tab(
                            "rail-tab-chats",
                            "chatting01",
                            t!("sidebar-tab-chats"),
                            chats,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.pick_chats_tab(true, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The Chats tab's list: the sessions of the Chats space, without
    /// environments, and a heading with a + when the segment has no title to
    /// carry it. Those in Needs you show there only, as in the tree.
    pub(super) fn render_chats(&self, heading: bool, cx: &mut Context<Self>) -> AnyElement {
        let layout = crate::tab_layout::current();
        let open_id = self.active_session_id();
        let chats = self.chats_apart();
        let rows = match chats {
            Some(pi) => {
                let above: Vec<SharedString> =
                    self.needs_rows(cx).into_iter().map(|r| r.id).collect();
                let mut rows = self.tree_rows(pi, cx);
                rows.retain(|r| !above.contains(&r.id));
                let sort = self.projects[pi].sort.unwrap_or(layout.sort);
                sort_rows(&mut rows, sort, self.rail.tree_held.as_ref());
                rows
            }
            None => Vec::new(),
        };
        let new_chat = |id: &'static str| {
            icon_button(id, "add01", 14., t!("sidebar-new-chat")).on_click(cx.listener(
                |this, _, window, cx| {
                    let _ = this.run_action(Act::NewChat, Caller::Person, None, window, cx);
                },
            ))
        };
        let mut list = div()
            .id("chats")
            .role(gpui::Role::Tree)
            .aria_label(t!("sidebar-tab-chats"))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(1.))
            .when(heading, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .pl(crate::ui::sp(8.))
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(div().flex_1().min_w_0().child(t!("sidebar-tab-chats")))
                        .child(new_chat("chats-new")),
                )
            });
        if rows.is_empty() {
            // Nothing to list yet: the way to start one, where the rows go.
            list = list.child(
                div()
                    .id("chats-empty-new")
                    .map(|d| ui::labelled(d, gpui::Role::Button, t!("sidebar-new-chat")))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .h(px(self.sidebar.style.list_row_h()))
                    .px(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(8.))
                    .cursor_pointer()
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .hover(|s| s.bg(theme::fill_hover()).text_color(theme::content()))
                    .child(icon("add01", 14.))
                    .child(t!("sidebar-new-chat"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let _ = this.run_action(Act::NewChat, Caller::Person, None, window, cx);
                    })),
            );
        }
        let lines = rows.into_iter().map(|row| {
            let selected = open_id.as_ref() == Some(&row.id);
            let key = format!("session-{}", row.id).into();
            (key, RailRow::Session(Box::new(row), selected))
        });
        list = list.children(self.render_rail_rows("chats", lines.collect(), None, &layout, cx));
        // Archived chats are a click away, as in the tree.
        let archived = chats
            .map(|pi| &self.projects[pi])
            .into_iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .filter(|s| s.settled)
            .count();
        if archived > 0 {
            list = list.child(
                super::panel::archived_toggle("chats-archived", archived, "", self.show_settled)
                    // action: none, shows or hides rows in this list.
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_settled = !this.show_settled;
                        this.drop_pick();
                        cx.notify();
                    })),
            );
        }
        list.into_any_element()
    }

    /// Starts a session in project `pi`, which comes on screen first, and
    /// opens its sessions in the tree so the new one shows.
    fn new_session_in(&mut self, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.projects.get(pi).map(|p| p.path.clone()) else {
            return;
        };
        self.menu = None;
        self.drop_pick();
        self.rail.tree_open.insert(path, true);
        if pi != self.active_project {
            self.select_project(pi, window, cx);
        }
        self.new_session(window, cx);
    }

    /// "Sessions", and the + for a new session or project.
    fn render_tree_heading(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .h(px(28.))
            .pl(crate::ui::sp(8.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .child(div().flex_1().min_w_0().child(t!("session-tree-label")))
            .child(self.tree_sort_button("tree-sort", cx))
            // As the titled segment's +: with the tree in place of the
            // project switcher, this is where a project is added too.
            .child(
                icon_button("tree-new", "add01", 14., t!("session-tree-new"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_dialog(window, cx))),
            )
    }

    /// The order in use, which the icon alone can't say, and the button
    /// that opens the menu to pick another (`render_tree_sort_menu`).
    pub(super) fn tree_sort_button(&self, id: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        let sort = crate::tab_layout::current().sort;
        let open = matches!(
            self.menu.as_ref().map(|m| m.target),
            Some(MenuTarget::TreeSort)
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(4.))
            .child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(sort.label()),
            )
            .child(
                super::rail::heading_icon_button(
                    id,
                    "preference-horizontal",
                    t!("session-tree-sort", order = sort.label().to_string()),
                )
                .when(open, |d| d.bg(theme::fill_selected()))
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    // The pointer is on the tree's own heading: let go of
                    // the rows, or the order picked would wait for it to leave.
                    this.rail.tree_held = None;
                    // On Select projects while any project has its own order.
                    this.rail.tree_sort_select = !this.tree_sort_picked().is_empty();
                    this.open_composer_menu(MenuTarget::TreeSort, ev.position(), cx)
                })),
            )
    }

    fn render_tree_project(
        &self,
        pi: usize,
        count: usize,
        (open, turn): (bool, f32),
        urgent: Option<RowState>,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let project = &self.projects[pi];
        let logo: Hsla = gpui::rgb(project.logo).into();
        let path = project.path.clone();
        let keyed = self.keys_on(pi, &keys::KeyRow::Project);
        let plain = self.profiles_on();
        // In the index only one project is open, and its rows are the tree's.
        let in_index = self.index_open(pi).is_some();
        let label = t!(
            "session-tree-project-label",
            project = &*project.name,
            count = count
        );
        div()
            .id(("tree-project", pi))
            .group("tree-project")
            .map(|d| ui::labelled(d, gpui::Role::TreeItem, label))
            .aria_expanded(open)
            .aria_selected(keyed)
            .child(ui::hover_fill(
                ui::motion::Fills::hover(theme::fill_hover()),
                crate::ui::rad(8.),
            ))
            .when(keyed, |d| d.child(keys::key_ring()))
            .relative()
            .flex()
            .items_center()
            .gap(crate::ui::sp(if plain { 8. } else { 6. }))
            .h(px(self.sidebar.style.list_row_h()))
            .px(crate::ui::sp(if plain { 8. } else { 4. }))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .ty(Type::Body)
            .when(!plain || open, |d| d.font_weight(FontWeight::MEDIUM))
            .text_color(theme::text())
            .when(!plain, |d| {
                d.child(ui::fold_arrow(turn, 12.).text_color(theme::text_faint()))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .child(ui::project_badge(
                        project.icon_file(),
                        project.icon,
                        1.5,
                        logo,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(project.name.clone()),
            )
            .children(
                urgent.and_then(|s| s.mark(if plain { StateMark::Icon } else { layout.state })),
            )
            .child(
                if plain {
                    profiles::row_end(count.to_string())
                } else {
                    div()
                        .flex_none()
                        .pr(crate::ui::sp(4.))
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(count.to_string())
                }
                .group_hover("tree-project", |s| s.invisible()),
            )
            // On hover, the count gives way to a + for a session in this project.
            .child(
                div()
                    .absolute()
                    .right(crate::ui::sp(2.))
                    .invisible()
                    .group_hover("tree-project", |s| s.visible())
                    .child(
                        icon_button(
                            ("tree-project-new", pi),
                            "add01",
                            14.,
                            t!("session-new-in", project = &*project.name),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.new_session_in(pi, window, cx)
                            },
                        )),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if in_index {
                    this.toggle_index_project(pi, !open);
                } else {
                    this.rail.tree_open.insert(path.clone(), !open);
                }
                cx.notify();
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
            .map(|d| self.project_drag(d, pi, cx))
    }

    /// The quiet line after project `pi`'s live sessions: a check and
    /// "N done". It opens the finished sessions under it, or folds them.
    fn render_tree_done(
        &self,
        pi: usize,
        n: usize,
        (shown, turn): (bool, f32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = t!(
            "session-tree-done-label",
            count = n,
            project = &*self.projects[pi].name
        );
        div()
            .id(("tree-done", pi))
            .map(|d| ui::labelled(d, gpui::Role::TreeItem, label))
            .map(ui::focusable)
            .aria_expanded(shown)
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(self.sidebar.style.list_row_h()))
            .ml(px(14.))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .ty(Type::Label)
            .text_color(theme::text_faint())
            .hover(|s| s.text_color(theme::text_muted()))
            .child(ui::hover_fill(
                ui::motion::Fills::hover(theme::fill_hover()),
                crate::ui::rad(8.),
            ))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .opacity(DIMMED)
                    .child(ci_mark(ci::State::Passed)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(t!("session-tree-done", count = n)),
            )
            .child(ui::fold_arrow(turn, 12.))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.projects.get_mut(pi) {
                    p.done_open = !p.done_open;
                    this.save(cx);
                    cx.notify();
                }
            }))
    }

    /// A session's row: in the tree, or in Needs you (`needs`), where it
    /// says its project with the project's icon instead of a state mark,
    /// and how long it has waited or why it failed instead of the state.
    /// The sessions folded under it follow it while they show.
    fn render_tree_row(
        &self,
        row: Row,
        selected: bool,
        needs: bool,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let family = (row.family)
            .then(|| self.family(&row.id))
            .flatten()
            .map(|f| {
                let key = format!("{}-family-{}", if needs { "needs" } else { "tree" }, row.id);
                let fold = self.rail.motion.fold(key, self.family_open(&row.id));
                (f.clone(), fold)
            });
        let kids = match &family {
            Some((_, fold)) if fold.drawn() => self.kid_rows(&row.id, cx),
            _ => Vec::new(),
        };
        let fold = family.as_ref().map(|(_, fold)| fold.clone());
        let family = family.map(|(f, fold)| (f, fold.t));
        let open_id = self.active_session_id();
        let mut out = vec![self.render_tree_row_alone(row, selected, needs, family, layout, cx)];
        if let Some(fold) = fold {
            let mut under = Vec::new();
            for kid in kids {
                let selected = open_id.as_ref() == Some(&kid.id);
                under.push(self.render_tree_row_alone(kid, selected, false, None, layout, cx));
            }
            out.extend(fold.rows(ROW_GAP, under));
        }
        out
    }

    /// One row of `render_tree_row`, without the sessions folded under it;
    /// `family` is what folds under it and how far that is open.
    fn render_tree_row_alone(
        &self,
        row: Row,
        selected: bool,
        needs: bool,
        family: Option<(super::family::Family, f32)>,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Row {
            pi,
            ei,
            si,
            id,
            title,
            linear,
            agent,
            state,
            pr,
            pr_ended: _,
            updated,
            can_archive,
            settled,
            tab,
            pinned,
            band: _,
            manual: _,
            done: _,
            family: _,
            kid,
            captain,
            headline,
        } = row;
        let env_path = self.projects[pi].environments[ei].path.clone();
        let plain = self.profiles_on();
        let picked = self.rail.tree_pick.contains(&id);
        let dragged =
            super::drag::DraggedSession::row(env_path.clone(), id.clone(), title.clone(), agent);
        let shell = cx.entity();
        // From the shell's state, not `group_hover`: that one only paints, and
        // the title needs the room the end of the row gives up.
        let under_pointer = self.rail.tree_hover.as_ref().is_some_and(|h| h.2 == id);
        // On the open session too: a New session then takes its place. Not
        // while a session is dragged over the row.
        let archive_shown = can_archive && under_pointer && !cx.has_active_drag();
        // In Needs you, a dismiss button too: the row goes back to the tree.
        let dismiss_shown = needs && under_pointer && !cx.has_active_drag();
        // An archived one can go for good, but not a server's: it keeps its own.
        let remove_shown = settled
            && under_pointer
            && !cx.has_active_drag()
            && self.projects[pi].environments[ei].remote.is_none();
        let buttons =
            usize::from(archive_shown) + usize::from(dismiss_shown) + usize::from(remove_shown);
        let remove = remove_shown.then(|| {
            let session = (env_path.clone(), id.to_string());
            ui::pointed_icon_button(
                SharedString::from(format!("tree-remove-{id}")),
                "delete02",
                14.,
                t!("session-row-remove"),
            )
            // action: none, asks first, as the row's menu does.
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.ask_remove_archived(vec![session.clone()], window, cx);
            }))
        });
        let dismiss = dismiss_shown.then(|| {
            let dismissal = super::needs_extras::Dismissal::session(&id, state, updated);
            ui::pointed_icon_button(
                SharedString::from(format!("needs-dismiss-{id}")),
                "cancel01",
                14.,
                t!("needs-you-dismiss"),
            )
            // action: none, hides this one row from the sidebar's Needs you.
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.dismiss_needs([dismissal.clone()], cx);
            }))
        });
        let hovered = id.clone();
        let title: SharedString = if title.is_empty() {
            t!("session-untitled")
        } else {
            title
        };
        let mut label = row_label(&title, linear.as_deref(), state);
        let (issue, title) = row_title(&title, linear.as_deref());
        // The age shows only under the pointer, so the title has the row's
        // whole width the rest of the time.
        let age = (under_pointer || plain).then(|| model::age(updated));
        // An opener's row ends with its folded sessions' toggle instead.
        let end = if family.is_some() {
            None
        } else if plain {
            // The mark beside it says the state.
            age.clone().map(|a| a.to_string())
        } else if needs {
            match state {
                RowState::NeedsYou => Some(model::age(updated).to_string()),
                _ => state.word().map(|w| w.to_string()),
            }
        } else {
            state.end(layout.state, pr, age.as_deref())
        };
        // In Needs you the project's icon leads instead of a mark.
        let mark = if needs || plain {
            None
        } else {
            state.mark(layout.state)
        };
        let end_mark = (plain && state != RowState::Idle)
            .then(|| state.mark(StateMark::Icon))
            .flatten();
        let project_icon = !plain && (needs || !layout.group);
        // A session with no tab open is a click away, not in use: its row
        // steps back, unless something runs in it or it wants the user. It
        // comes back under the pointer, to be read before it is opened.
        let dimmed = !tab && !selected && !under_pointer && !state.stays_lit();
        let two_lines = layout.titles == LongTitles::TwoLines;
        let lined = headline.is_some();
        let project = &self.projects[pi];
        if project_icon || (plain && needs) {
            label = format!("{label}, {}", project.name);
        }
        if let Some(line) = &headline {
            label = format!("{label}, {line}");
        }
        let logo: Hsla = gpui::rgb(project.logo).into();
        let opens = id.clone();
        let picks = id.clone();
        let archives = id.clone();
        let onto = id.clone();
        let lifted = self.lifted_session(cx) == Some(&id);
        // Needs you lists the row again: the ring goes on the project's own.
        let keyed = !needs && self.keys_on(pi, &keys::KeyRow::Session(id.clone()));
        let actions = (buttons > 0).then(|| {
            div()
                .absolute()
                .flex()
                .items_center()
                .when(archive_shown, |d| {
                    d.child(
                        ui::pointed_icon_button(
                            SharedString::from(format!("tree-archive-{id}")),
                            "archive02",
                            14.,
                            t!("session-row-archive"),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.archive_from_row(&env_path, &archives, window, cx);
                            },
                        )),
                    )
                })
                .children(dismiss)
                .children(remove)
        });
        // In Profiles the buttons take the place of the age and the mark, in
        // room kept for them, so the title never wraps anew under the pointer.
        let (slot, actions) = if plain {
            let room = ui::ICON_BUTTON * if needs { 2. } else { 1. };
            let slot = div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .min_w(px(room))
                .min_h(px(ui::ICON_BUTTON))
                // The button is taller than the text: the row must not grow for it.
                .my(px(-4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .when(buttons > 0, |d| d.opacity(0.))
                        .children(end_mark)
                        .children(end.clone().map(profiles::row_end)),
                )
                .children(actions.map(|d| d.right_0()));
            (Some(slot), None)
        } else {
            (None, actions)
        };
        let end = end.filter(|_| !plain);
        div()
            .id(SharedString::from(if needs {
                format!("needs-session-{id}")
            } else {
                format!("tree-session-{id}")
            }))
            .relative()
            .map(|d| ui::labelled(d, gpui::Role::TreeItem, label))
            .aria_selected(selected || picked || keyed)
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .min_h(px(self.sidebar.style.list_row_h()))
            .when(two_lines || lined, |d| d.py(crate::ui::sp(4.)))
            .ml(px(match (kid, layout.group && !needs) {
                _ if plain => {
                    if kid && !needs {
                        12.
                    } else {
                        0.
                    }
                }
                (true, true) => 28.,
                (true, false) | (false, true) => 14.,
                (false, false) => 0.,
            }))
            .px(crate::ui::sp(8.))
            .when(plain && !needs, |d| {
                d.pl(crate::ui::sp(profiles::SESSION_INDENT))
            })
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .ty(Type::Body)
            .text_color(if selected || state == RowState::NeedsYou {
                theme::content()
            } else if dimmed {
                theme::text_faint()
            } else {
                theme::text_muted()
            })
            .when(selected, |d| d.bg(theme::fill_selected()))
            .when(!selected, |d| {
                d.hover(|s| s.text_color(theme::content()))
                    .child(ui::hover_fill(
                        ui::motion::Fills::hover(theme::fill_hover()),
                        crate::ui::rad(8.),
                    ))
            })
            .children(mark.map(|mark| {
                div()
                    .flex()
                    .flex_none()
                    .when(dimmed, |d| d.opacity(DIMMED))
                    .child(mark)
            }))
            // Without project headings, each row says its project.
            .when(project_icon, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(14.))
                        .child(ui::project_badge(
                            project.icon_file(),
                            project.icon,
                            1.25,
                            logo,
                        )),
                )
            })
            // The issue a session from Linear was started for, before its
            // title: the agent may have replaced the title that said so.
            .children(issue.map(|issue| {
                div()
                    .flex_none()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .when(dimmed, |d| d.opacity(DIMMED))
                    .child(issue)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(dimmed, |d| d.opacity(DIMMED))
                    .child(
                        div()
                            .map(|d| {
                                if two_lines {
                                    d.line_clamp(2)
                                } else {
                                    d.truncate()
                                }
                            })
                            .child(title),
                    )
                    .children(headline.map(|line| {
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .truncate()
                            .child(line)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    // Room for the buttons, so they never cover the end of
                    // the row.
                    .when(buttons > 0 && !plain, |d| {
                        d.mr(px(ui::ICON_BUTTON * buttons as f32))
                    })
                    .children(slot)
                    .children(end.map(|text| {
                        div()
                            .ty(Type::Caption)
                            .text_color(state.word_color())
                            .child(text)
                    }))
                    .children(family.as_ref().map(|(f, turn)| {
                        let prefix = if needs { "needs" } else { "tree" };
                        self.render_family_toggle(prefix, &id, f, *turn, cx)
                    }))
                    .when(captain && family.is_none(), |d| {
                        d.child(Shell::captain_mark(
                            if needs { "needs" } else { "tree" },
                            &id,
                        ))
                    })
                    // In the full text color so pinned rows stand out, not
                    // amber, which only means the session needs you. It stays
                    // under the pointer too: it says why the row is first.
                    .when(pinned, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("tree-pinned-{id}")))
                                .flex()
                                .map(|d| {
                                    ui::labelled(d, gpui::Role::Image, t!("session-row-pinned"))
                                })
                                .child(icon("pin", 11.).text_color(theme::text())),
                        )
                    }),
            )
            // On hover, an archive button comes after what the row ends
            // with, and in Needs you a dismiss button after it.
            .children(actions.map(|d| d.right(crate::ui::sp(4.))))
            // The archive button comes and goes with the pointer, as the
            // row's hover background does.
            .child(super::hover::probe(
                under_pointer,
                cx.listener(move |this, over: &bool, _, cx| {
                    let row = (pi, ei, hovered.clone());
                    if super::hover::track(&mut this.rail.tree_hover, row, *over, |a, b| a.2 == b.2)
                    {
                        cx.notify();
                    }
                }),
            ))
            .when(picked, |d| d.bg(theme::selection_strong()))
            // Ctrl (Cmd) or Shift picks the session; a plain click opens it.
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                this.menu = None;
                let m = ev.modifiers();
                if m.secondary(cx) || m.shift {
                    this.click_tree_pick(picks.clone(), m.shift, cx);
                    return;
                }
                this.drop_pick();
                this.open_session_at(pi, ei, opens.clone(), window, cx)
            }))
            // Dropped on another row, it takes that row's place; up on a bar
            // of pinned tabs, it pins.
            .on_drag(dragged, move |d, offset, _, cx| {
                shell.update(cx, |this, cx| this.start_session_drag(d, offset, cx))
            })
            // Needs you keeps its own order: nothing is put down in it.
            .when(!needs, |d| {
                d.drag_over::<super::drag::DraggedSession>(|s, _, _, _| s.bg(theme::fill_hover()))
                    .on_drop(
                        cx.listener(move |this, d: &super::drag::DraggedSession, _, cx| {
                            cx.stop_propagation();
                            this.drop_session_on_tree_row(d, onto.clone(), cx)
                        }),
                    )
            })
            .when(lifted, |d| d.opacity(0.5))
            .when(keyed, |d| d.child(keys::key_ring()))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_tree_menu(pi, ei, si, ev.position, cx);
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_from_linear_says_its_issue_once() {
        let mark = Some("ENG-412");
        let got = row_title;
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            got("ENG-412: Fix the tab", mark),
            (some("ENG-412"), "Fix the tab".into())
        );
        assert_eq!(
            got("ENG-412 Fix the tab", mark),
            (some("ENG-412"), "Fix the tab".into())
        );
        assert_eq!(
            got("A title the agent chose", mark),
            (some("ENG-412"), "A title the agent chose".into())
        );
        assert_eq!(got("Anything", None), (None, "Anything".into()));
        // One issue's identifier can start another's.
        assert_eq!(
            got("ENG-41: Other issue", Some("ENG-4")),
            (some("ENG-4"), "ENG-41: Other issue".into())
        );
        // Nothing left after the identifier: the title stays as it was.
        assert_eq!(
            got("ENG-412: ", mark),
            (some("ENG-412"), "ENG-412: ".into())
        );
    }

    #[test]
    fn a_row_says_its_session_before_its_checks() {
        use RowState::*;
        assert_eq!(
            RowState::of(Status::NeedsInput, Some(ci::State::Failed)),
            NeedsYou
        );
        assert_eq!(
            RowState::of(Status::Working, Some(ci::State::Passed)),
            Working
        );
        assert_eq!(RowState::of(Status::Error, None), Failed);
        assert_eq!(
            RowState::of(Status::Idle, Some(ci::State::Failed)),
            CiFailed
        );
        assert_eq!(RowState::of(Status::Idle, Some(ci::State::Passed)), Passed);
        assert_eq!(RowState::of(Status::Idle, Some(ci::State::Running)), Idle);
        assert_eq!(RowState::of(Status::Idle, None), Idle);
    }

    #[test]
    fn the_end_of_a_row_names_what_wants_you_else_the_pull_request() {
        use RowState::*;
        assert_eq!(
            NeedsYou.end(StateMark::Icon, Some(5), None).as_deref(),
            Some("Needs you")
        );
        assert_eq!(
            CiFailed.end(StateMark::Icon, None, None).as_deref(),
            Some("CI failed")
        );
        assert_eq!(
            Working.end(StateMark::Icon, Some(677), None).as_deref(),
            Some("#677")
        );
        assert_eq!(
            Passed.end(StateMark::Dot, Some(682), None).as_deref(),
            Some("#682")
        );
        assert_eq!(Idle.end(StateMark::Icon, None, None), None);
        // As words, every state but idle says itself.
        assert_eq!(
            Working.end(StateMark::Word, Some(677), None).as_deref(),
            Some("Working")
        );
        assert_eq!(
            Idle.end(StateMark::Word, Some(9), None).as_deref(),
            Some("#9")
        );
        assert!(Working.mark(StateMark::Word).is_none());
    }

    #[test]
    fn under_the_pointer_a_row_says_its_age_unless_it_wants_you() {
        use RowState::*;
        // The age takes the pull request's place, or the empty end.
        assert_eq!(
            Working
                .end(StateMark::Icon, Some(677), Some("1h"))
                .as_deref(),
            Some("1h")
        );
        assert_eq!(
            Idle.end(StateMark::Dot, None, Some("3d")).as_deref(),
            Some("3d")
        );
        // What wants the user keeps saying so.
        assert_eq!(
            NeedsYou
                .end(StateMark::Icon, Some(5), Some("1h"))
                .as_deref(),
            Some("Needs you")
        );
        assert_eq!(
            Failed.end(StateMark::Icon, None, Some("1h")).as_deref(),
            Some("Failed")
        );
        assert_eq!(
            CiFailed.end(StateMark::Dot, None, Some("2m")).as_deref(),
            Some("CI failed")
        );
        // As words the state is the row's only mark, so it stays too.
        assert_eq!(
            Working.end(StateMark::Word, None, Some("1h")).as_deref(),
            Some("Working")
        );
        assert_eq!(
            Idle.end(StateMark::Word, None, Some("1h")).as_deref(),
            Some("1h")
        );
    }

    #[test]
    fn shift_picks_the_sessions_between_the_anchor_and_the_row() {
        let ids: Vec<SharedString> = ["a", "b", "c", "d"].map(SharedString::from).to_vec();
        let id = |s: &str| SharedString::from(s.to_string());
        assert_eq!(
            pick_range(&ids, Some(&id("d")), &id("b")),
            ids[1..=3].to_vec()
        );
        assert_eq!(
            pick_range(&ids, Some(&id("a")), &id("c")),
            ids[..=2].to_vec()
        );
        // An anchor the tree no longer shows picks the row alone.
        assert_eq!(pick_range(&ids, Some(&id("gone")), &id("c")), vec![id("c")]);
        assert_eq!(pick_range(&ids, None, &id("b")), vec![id("b")]);
    }

    fn row(id: &str, title: &str, updated: u64, tab: bool) -> Row {
        Row {
            pi: 0,
            ei: 0,
            si: 0,
            id: id.to_string().into(),
            title: title.to_string().into(),
            linear: None,
            agent: crate::agent::AgentKind::Claude,
            state: RowState::Idle,
            pr: None,
            pr_ended: false,
            updated,
            can_archive: true,
            settled: false,
            tab,
            pinned: false,
            band: Band::Rest,
            manual: None,
            done: false,
            family: false,
            kid: false,
            captain: false,
            headline: None,
        }
    }

    /// The ids in order, and the part of the tree each sits in.
    fn placed(rows: &[Row]) -> (Vec<String>, Vec<Band>) {
        (
            rows.iter().map(|r| r.id.to_string()).collect(),
            rows.iter().map(|r| r.band).collect(),
        )
    }

    #[test]
    fn sessions_sort_latest_first_by_title_or_as_listed() {
        // Every session has a tab open, so none is set apart.
        let rows = || {
            vec![
                row("a", "zebra", 10, true),
                row("b", "mango", 30, true),
                row("c", "Apple", 20, true),
                row("d", "kiwi", 30, true),
            ]
        };
        let ids = |sort| {
            let mut r = rows();
            sort_rows(&mut r, sort, None);
            placed(&r).0
        };
        // A tie keeps the listed order.
        assert_eq!(ids(Sort::Recent), ["b", "d", "c", "a"]);
        assert_eq!(ids(Sort::Name), ["c", "d", "b", "a"]);
        assert_eq!(ids(Sort::Manual), ["a", "b", "c", "d"]);
    }

    #[test]
    fn sessions_with_an_open_tab_go_above_the_rest_in_the_same_order() {
        let rows = || {
            vec![
                row("a", "zebra", 10, true),
                row("b", "mango", 30, false),
                row("c", "Apple", 20, true),
                row("d", "kiwi", 30, false),
            ]
        };
        let sorted = |sort| {
            let mut r = rows();
            sort_rows(&mut r, sort, None);
            placed(&r)
        };
        let split = vec![Band::Open, Band::Open, Band::Rest, Band::Rest];
        let (ids, top) = sorted(Sort::Recent);
        assert_eq!(ids, ["c", "a", "b", "d"]);
        assert_eq!(top, split);
        let (ids, top) = sorted(Sort::Name);
        assert_eq!(ids, ["c", "a", "d", "b"]);
        assert_eq!(top, split);
        // Manual keeps every session where it is, and nothing is set apart.
        let (ids, top) = sorted(Sort::Manual);
        assert_eq!(ids, ["a", "b", "c", "d"]);
        assert_eq!(top, vec![Band::Rest; 4]);
    }

    #[test]
    fn needs_you_lists_the_worst_first_and_the_newest_first_within() {
        use RowState::*;
        let rows: Vec<(SharedString, RowState, u64)> = [
            ("idle", Idle, 90),
            ("ci", CiFailed, 80),
            ("old", NeedsYou, 10),
            ("runs", Working, 70),
            ("failed", Failed, 5),
            ("new", NeedsYou, 40),
            ("passed", Passed, 60),
        ]
        .into_iter()
        .map(|(id, state, at)| (SharedString::from(id), state, at))
        .collect();
        let ids = |ix: Vec<usize>| {
            ix.into_iter()
                .map(|i| rows[i].0.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(needs_order(&rows, None)),
            ["new", "old", "failed", "ci"]
        );
        assert!(needs_order(&[], None).is_empty());
    }

    #[test]
    fn needs_you_holds_its_rows_while_the_pointer_is_over_the_sidebar() {
        use RowState::*;
        let held: Vec<SharedString> = ["b", "a"].into_iter().map(SharedString::from).collect();
        // Under the pointer: "a" was answered and works, "c" starts to wait,
        // "b" is gone.
        let rows: Vec<(SharedString, RowState, u64)> = [("a", Working, 9), ("c", NeedsYou, 8)]
            .into_iter()
            .map(|(id, state, at)| (SharedString::from(id), state, at))
            .collect();
        // "a" stays where it was and "c" waits in its project for the
        // pointer to leave.
        assert_eq!(needs_order(&rows, Some(&held)), [0]);
        assert_eq!(needs_order(&rows, None), [1]);
    }

    #[test]
    fn each_tab_lists_only_its_own_sessions() {
        // Chats is project 1. Work lists the others, Chats only it.
        assert!(in_tab(0, Some(1), false));
        assert!(!in_tab(1, Some(1), false));
        assert!(in_tab(1, Some(1), true));
        assert!(!in_tab(0, Some(1), true));
        // Without the tabs, every project shows, whichever was picked.
        assert!(in_tab(0, None, true));
        assert!(in_tab(1, None, false));
    }

    #[test]
    fn only_sessions_with_an_ended_pull_request_fold() {
        use RowState::*;
        // Passed checks with the pull request still open: not done yet.
        assert!(!folds_as_done(Passed, false, false, false));
        for state in [Idle, Passed, CiFailed] {
            assert!(folds_as_done(state, true, false, false), "{state:?}");
        }
        // An agent still at work, waiting or failed stays in sight.
        for state in [Working, NeedsYou, Failed] {
            assert!(!folds_as_done(state, true, false, false), "{state:?}");
        }
        // Never the pinned one or the one on screen.
        assert!(!folds_as_done(Passed, true, true, false));
        assert!(!folds_as_done(Passed, true, false, true));
    }

    #[test]
    fn done_sessions_go_after_the_live_ones_in_the_chosen_order() {
        let done = |id: &str, title: &str, at: u64, tab: bool| Row {
            done: true,
            ..row(id, title, at, tab)
        };
        let rows = || {
            vec![
                done("a", "zebra", 50, true),
                row("b", "mango", 30, false),
                done("c", "Apple", 40, false),
                row("d", "kiwi", 20, true),
            ]
        };
        let sorted = |sort| {
            let mut r = rows();
            sort_rows(&mut r, sort, None);
            placed(&r)
        };
        let (ids, bands) = sorted(Sort::Recent);
        assert_eq!(ids, ["d", "b", "a", "c"]);
        assert_eq!(bands, [Band::Open, Band::Rest, Band::Done, Band::Done]);
        assert_eq!(sorted(Sort::Name).0, ["d", "b", "c", "a"]);
        // While the pointer is over the tree, a session that passes keeps
        // its place instead of folding away from under it.
        let mut r = vec![row("b", "mango", 30, false), row("d", "kiwi", 20, false)];
        sort_rows(&mut r, Sort::Recent, None);
        let held: HeldRows = r
            .iter()
            .enumerate()
            .map(|(place, r)| (r.id.clone(), (place, r.band)))
            .collect();
        let mut r = vec![done("b", "mango", 30, false), row("d", "kiwi", 20, false)];
        sort_rows(&mut r, Sort::Recent, Some(&held));
        assert_eq!(
            placed(&r),
            (vec!["b".into(), "d".into()], vec![Band::Rest; 2])
        );
    }

    #[test]
    fn rows_hold_their_places_while_the_pointer_is_over_the_tree() {
        let mut rows = vec![
            row("a", "zebra", 10, true),
            row("b", "mango", 30, false),
            row("c", "Apple", 20, true),
            row("d", "kiwi", 30, false),
        ];
        sort_rows(&mut rows, Sort::Recent, None);
        let held: HeldRows = rows
            .iter()
            .enumerate()
            .map(|(place, r)| (r.id.clone(), (place, r.band)))
            .collect();
        // Under the pointer: "a" loses its tab, "d" is opened and moves,
        // and a new session starts.
        let now = || {
            vec![
                row("a", "zebra", 10, false),
                row("b", "mango", 30, false),
                row("c", "Apple", 20, true),
                row("d", "kiwi", 99, true),
                row("e", "new", 50, true),
            ]
        };
        let mut rows = now();
        sort_rows(&mut rows, Sort::Recent, Some(&held));
        let (ids, top) = placed(&rows);
        // The new one comes first; the others stay put, rule and all.
        assert_eq!(ids, ["e", "c", "a", "b", "d"]);
        assert_eq!(
            top,
            [Band::Open, Band::Open, Band::Open, Band::Rest, Band::Rest]
        );
        // Once the pointer leaves, the order is the chosen one again.
        let mut rows = now();
        sort_rows(&mut rows, Sort::Recent, None);
        let (ids, top) = placed(&rows);
        assert_eq!(ids, ["d", "e", "c", "b", "a"]);
        assert_eq!(
            top,
            [Band::Open, Band::Open, Band::Open, Band::Rest, Band::Rest]
        );
    }

    #[test]
    fn manual_follows_the_dragged_order_with_new_sessions_first() {
        let placed_at = |id: &str, pi: usize, manual: Option<usize>, tab: bool| Row {
            pi,
            manual,
            ..row(id, id, 0, tab)
        };
        let mut rows = vec![
            placed_at("a", 0, Some(2), true),
            placed_at("b", 0, Some(0), false),
            placed_at("new", 0, None, false),
            placed_at("c", 0, Some(1), true),
        ];
        sort_rows(&mut rows, Sort::Manual, None);
        let (ids, top) = placed(&rows);
        assert_eq!(ids, ["new", "b", "c", "a"]);
        // No rule: open tabs stay where the user put them.
        assert_eq!(top, vec![Band::Rest; 4]);
        // Without project headings, project by project, each in its order.
        let mut rows = vec![
            placed_at("q", 1, Some(0), true),
            placed_at("a", 0, Some(1), true),
            placed_at("p", 1, Some(1), true),
            placed_at("b", 0, Some(0), true),
        ];
        sort_rows(&mut rows, Sort::Manual, None);
        assert_eq!(placed(&rows).0, ["b", "a", "q", "p"]);
    }

    #[test]
    fn pinned_sessions_go_first_in_every_order() {
        let pinned = |id: &str, updated: u64| Row {
            pinned: true,
            ..row(id, id, updated, true)
        };
        let rows = || {
            vec![
                row("a", "a", 40, true),
                pinned("p", 10),
                row("b", "b", 30, false),
                pinned("q", 20),
            ]
        };
        let sorted = |sort| {
            let mut r = rows();
            sort_rows(&mut r, sort, None);
            placed(&r)
        };
        use Band::*;
        // Recent: the pinned ones, then the open tab, then the rest.
        assert_eq!(
            sorted(Sort::Recent),
            (
                vec!["q".into(), "p".into(), "a".into(), "b".into()],
                vec![Pinned, Pinned, Open, Rest]
            )
        );
        assert_eq!(sorted(Sort::Name).0, ["p", "q", "a", "b"]);
        // Manual keeps its order under the pinned ones, with one rule.
        assert_eq!(
            sorted(Sort::Manual),
            (
                vec!["p".into(), "q".into(), "a".into(), "b".into()],
                vec![Pinned, Pinned, Rest, Rest]
            )
        );
    }

    #[test]
    fn a_drag_switches_only_its_project_to_manual() {
        use Sort::*;
        // With project headings: that project only; the order for all stays.
        assert_eq!(order_after_drag(true, Recent, None), (Some(Manual), None));
        assert_eq!(
            order_after_drag(true, Recent, Some(Name)),
            (Some(Manual), None)
        );
        // Already Manual, by its own order or the one for all: nothing changes.
        assert_eq!(
            order_after_drag(true, Recent, Some(Manual)),
            (Some(Manual), None)
        );
        assert_eq!(order_after_drag(true, Manual, None), (None, None));
        // Without them, one list: the order for every project goes to Manual.
        assert_eq!(order_after_drag(false, Name, None), (None, Some(Manual)));
        assert_eq!(order_after_drag(false, Manual, None), (None, None));
    }

    #[test]
    fn a_dropped_session_takes_the_place_of_the_row_it_lands_on() {
        let ids = |list: &[&str]| -> Vec<SharedString> {
            list.iter()
                .map(|s| SharedString::from(s.to_string()))
                .collect()
        };
        let moved = |list: &[&str], from: &str, onto: &str| {
            let mut order = ids(list);
            move_onto(
                &mut order,
                &from.to_string().into(),
                &onto.to_string().into(),
            );
            order
        };
        // Down: the rows between move up one.
        assert_eq!(
            moved(&["a", "b", "c", "d"], "a", "c"),
            ids(&["b", "c", "a", "d"])
        );
        // Up: they move down one.
        assert_eq!(
            moved(&["a", "b", "c", "d"], "d", "b"),
            ids(&["a", "d", "b", "c"])
        );
        // Onto itself, or onto a session not in the list: nothing moves.
        assert_eq!(moved(&["a", "b"], "a", "a"), ids(&["a", "b"]));
        assert_eq!(moved(&["a", "b"], "a", "gone"), ids(&["a", "b"]));
    }

    #[test]
    fn a_state_that_wants_you_or_runs_stays_lit_without_a_tab() {
        use RowState::*;
        for s in [NeedsYou, Failed, CiFailed, Working] {
            assert!(s.stays_lit(), "{s:?}");
        }
        for s in [Idle, Passed] {
            assert!(!s.stays_lit(), "{s:?}");
        }
    }

    #[test]
    fn quiet_projects_fold_or_hide_unless_busy_or_on_screen() {
        use Quiet::*;
        assert_eq!(project_open(Folded, false, false, None), Some(false));
        assert_eq!(project_open(Folded, true, false, None), Some(true));
        assert_eq!(project_open(Folded, false, true, None), Some(true));
        assert_eq!(project_open(Open, false, false, None), Some(true));
        assert_eq!(project_open(Hidden, false, false, None), None);
        assert_eq!(project_open(Hidden, true, false, None), Some(true));
        // The user's own fold wins wherever the project shows.
        assert_eq!(project_open(Folded, false, false, Some(true)), Some(true));
        assert_eq!(project_open(Open, true, false, Some(false)), Some(false));
        assert_eq!(project_open(Hidden, false, false, Some(true)), None);
        // In a profile it folds instead, and opens with a click.
        let quiet = Hidden.in_profile();
        assert_eq!(project_open(quiet, false, false, None), Some(false));
        assert_eq!(project_open(quiet, false, false, Some(true)), Some(true));
        assert_eq!(Open.in_profile(), Open);
    }

    #[test]
    fn the_work_chats_fill_slides_only_after_a_switch() {
        let fast = crate::ui::motion::FAST;
        let t = Instant::now();
        let mut fill = TabsFill::default();
        // The first draw, and drawing again, put it in place.
        assert_eq!(fill.note(false, t), None);
        assert_eq!(fill.note(false, t + fast), None);
        // A switch slides it from Work, and keeps that turn while it plays.
        assert_eq!(fill.note(true, t + fast), Some((1, 0.)));
        assert_eq!(fill.note(true, t + fast + fast / 2), Some((1, 0.)));
        // Long after, a redraw doesn't play it again.
        assert_eq!(fill.note(true, t + fast * 4), None);
    }

    #[test]
    fn the_work_chats_fill_turns_back_from_where_it_is() {
        let fast = crate::ui::motion::FAST;
        let t = Instant::now();
        let mut fill = TabsFill::default();
        fill.note(false, t);
        fill.note(true, t);
        // Halfway to Chats it is most of the way there, as it eases out.
        let (turn, from) = fill.note(false, t + fast / 2).unwrap();
        assert_eq!(turn, 2);
        assert!(
            (from - crate::ui::motion::ease_out(0.5)).abs() < 1e-4,
            "{from}"
        );
    }
}
