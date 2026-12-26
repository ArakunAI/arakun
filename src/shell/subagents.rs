//! The Workspace panel's Session tab: what the session on screen is
//! connected to. The pull request its thread opened or pushed to, with its
//! review and checks, and its subagents, with the transcript of the one opened.

use super::*;
use crate::agent::subagent_list::{self, Line, Standing};
use crate::agent::{Thread, ThreadView, ThreadViewEvent};
use crate::l10n::Text;
use crate::t;
use crate::ui::motion;
use crate::ui::{Tone, Type};

/// The pull request a session is connected to, as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
struct PrCard {
    number: u64,
    url: String,
    /// `owner/repo`, for when the title is not known yet.
    repo: String,
    title: Option<String>,
    /// Draft, Open, Merged or Closed; None when nothing read says.
    state: Option<(Text, Tone)>,
    review: Option<(Text, Tone)>,
    conflicts: bool,
    /// The checks on its branch, and the run that speaks for them.
    checks: Option<(ci::State, u64)>,
}

/// `owner/repo` and the number of a `https://github.com/<owner>/<repo>/pull/<n>`.
fn parse_pr_url(url: &str) -> Option<(String, u64)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if parts.next()? != "pull" {
        return None;
    }
    Some((format!("{owner}/{repo}"), parts.next()?.parse().ok()?))
}

/// What the panel says about a session's pull request: the one its thread
/// linked (`link`), else the open one of the environment's `branch`. The rest
/// comes from what was read of the project's pull requests and runs (`repo`)
/// and of the branch's own pull request (`env_pr`), each when it is the same
/// pull request.
fn pr_card(
    link: Option<&str>,
    branch: &str,
    repo: Option<&ci::Repo>,
    env_pr: Option<&git::PullRequest>,
) -> Option<PrCard> {
    let url = match (link, repo) {
        (Some(url), _) => url.to_string(),
        (None, Some(repo)) => repo.pr_of(branch)?.url.clone(),
        // The project's pull requests are not read (yet): the branch's own
        // read, while it is open, still names it.
        (None, None) => env_pr.filter(|p| p.state == "OPEN")?.url.clone(),
    };
    let (slug, number) = parse_pr_url(&url)?;
    // Open pull requests of this repository only: another one's #12 is not ours.
    let open = repo.and_then(|r| {
        r.prs
            .iter()
            .find(|p| p.number == number && parse_pr_url(&p.url).is_some_and(|(s, _)| s == slug))
    });
    let read = env_pr.filter(|p| p.number == number && p.url == url);
    let title = open.map(|p| p.title.clone());
    // Merged is final: an open entry left in an older list read is stale.
    let open = open.filter(|_| !read.is_some_and(|p| p.state == "MERGED"));
    let state = match (open, read) {
        (Some(p), _) if p.is_draft => Some((DRAFT, Tone::Neutral)),
        (Some(_), _) => Some((OPEN, Tone::Success)),
        (None, Some(p)) => match p.state.as_str() {
            "MERGED" => Some((MERGED, Tone::Accent)),
            "CLOSED" => Some((Text::Key("subagents-pr-closed"), Tone::Danger)),
            "OPEN" if p.is_draft => Some((DRAFT, Tone::Neutral)),
            "OPEN" => Some((OPEN, Tone::Success)),
            _ => None,
        },
        (None, None) => None,
    };
    let review = open.and_then(|p| match p.review() {
        ci::Review::Approved => Some((APPROVED, Tone::Success)),
        ci::Review::ChangesRequested => Some((
            Text::Key("subagents-review-changes-requested"),
            Tone::Warning,
        )),
        ci::Review::Required => Some((Text::Key("subagents-review-required"), Tone::Neutral)),
        ci::Review::Draft | ci::Review::None => None,
    });
    // Its own branch when it is open; the environment's when that is the one read.
    let head = open
        .map(|p| p.head_ref_name.as_str())
        .or(read.map(|_| branch));
    let checks = head
        .and_then(|h| repo?.branch_state(h))
        .map(|(s, run)| (s, run.id));
    Some(PrCard {
        number,
        url,
        repo: slug,
        title,
        state,
        review,
        conflicts: open.is_some_and(|p| p.conflicts()),
        checks,
    })
}

const DRAFT: Text = Text::Key("subagents-pr-draft");
const OPEN: Text = Text::Key("subagents-pr-open");
const MERGED: Text = Text::Key("subagents-pr-merged");
const APPROVED: Text = Text::Key("subagents-review-approved");

/// The checks' state as the panel words it; None for a state that says nothing.
fn checks_label(state: ci::State) -> Option<(SharedString, Tone)> {
    match state {
        ci::State::Passed => Some((t!("subagents-checks-passed"), Tone::Success)),
        ci::State::Failed => Some((t!("subagents-checks-failed"), Tone::Danger)),
        ci::State::Running | ci::State::Queued => {
            Some((t!("subagents-checks-running"), Tone::Info))
        }
        ci::State::Cancelled | ci::State::Skipped => None,
    }
}

/// A section of the Session tab that folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SessionSection {
    Issue,
    PullRequest,
    Artifacts,
    /// The workers of the swarm the session leads.
    Swarm,
    Subagents,
}

impl SessionSection {
    pub const ALL: [Self; 5] = [
        SessionSection::Issue,
        SessionSection::PullRequest,
        SessionSection::Artifacts,
        SessionSection::Swarm,
        SessionSection::Subagents,
    ];

    /// Its name in the saved layout.
    pub fn name(self) -> &'static str {
        match self {
            SessionSection::Issue => "issue",
            SessionSection::PullRequest => "pull_request",
            SessionSection::Artifacts => "artifacts",
            SessionSection::Swarm => "swarm",
            SessionSection::Subagents => "subagents",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// The Session tab's subagent state, kept apart from the rest of the shell.
#[derive(Default)]
pub(super) struct Subagents {
    /// The user left the Session tab, so a new subagent or pull request
    /// doesn't bring it back until restart.
    pub dismissed: bool,
    /// The subagent whose transcript the Session tab shows.
    pub view: Option<SubagentView>,
    /// Redraws the Session tab each second while a subagent in it runs.
    pub tick: Option<Task<()>>,
    /// The Artifacts section lists every page, not only the newest few.
    pub all_artifacts: bool,
    /// The session the Session tab was opened for. On any other tab, another
    /// session included, the panel steps aside (`session_tab_elsewhere`).
    pub home: Option<SharedString>,
    /// The finished subagents show, each in a row, not as one line.
    pub done_open: bool,
    /// The Swarm section's own state (`swarm_list`).
    pub swarm: super::swarm_list::SwarmList,
    /// The row a transcript was opened from: going back puts the keyboard
    /// focus on it again.
    pub came_from: Option<(String, gpui::FocusHandle)>,
}

/// A subagent's transcript open in the panel.
pub(super) struct SubagentView {
    /// The session tab it belongs to.
    session: SharedString,
    id: String,
    view: Entity<ThreadView>,
    _events: Subscription,
}

/// The mark of a subagent's row, as sessions have it: a pulsing ring while
/// it works, an amber dot when it needs you, a red one when it failed, a
/// dashed ring while it is queued, and none once it is done or stopped.
fn standing_mark(standing: Standing) -> AnyElement {
    let dot = |color: gpui::Hsla| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(10.))
            .child(div().size(px(7.)).rounded_full().bg(color))
            .into_any_element()
    };
    match standing {
        Standing::Working => ui::working_ring(true),
        Standing::NeedsYou => dot(theme::needs_you()),
        Standing::Failed => dot(theme::failed().into()),
        Standing::Queued => icon("circle-dashed", 10.)
            .text_color(theme::text_faint())
            .into_any_element(),
        Standing::Stopped | Standing::Done => div().flex_none().size(px(10.)).into_any_element(),
    }
}

/// The right of a row: how long it has run, or how it ended and when.
fn standing_time(line: &Line, now: u64) -> String {
    let ago = || crate::account::ago(line.ended.unwrap_or(now), now);
    match line.standing {
        Standing::NeedsYou | Standing::Working => fmt_secs(line.secs),
        // It has not started: its line says what it waits for.
        Standing::Queued => String::new(),
        Standing::Done => ago(),
        Standing::Failed | Standing::Stopped => {
            t!("subagent-ended", state = line.standing.word(), ago = ago()).to_string()
        }
    }
}

fn fmt_secs(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {:02}s", s / 60, s % 60),
        s => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

/// A group's eyebrow in the panel, with how many it holds.
fn section_title(title: SharedString, count: Option<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(8.))
        .pt(crate::ui::sp(8.))
        .pb(crate::ui::sp(2.))
        .child(ui::text(
            Type::Overline,
            theme::text_muted(),
            title.to_uppercase(),
        ))
        .when_some(count, |d, n| {
            d.child(ui::text(Type::Caption, theme::text_faint(), n))
        })
}

/// A line of quiet text under a section's title.
fn section_note(text: SharedString) -> AnyElement {
    div()
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(4.))
        .child(ui::text(Type::Caption, theme::text_subtle(), text))
        .into_any_element()
}

/// A row's words: its name and the line under it, both redacted, and its time.
pub(super) fn row_words(line: &Line, now: u64) -> (String, String, String) {
    (
        crate::redact::chat_text(&line.name).0.into_owned(),
        crate::redact::chat_text(&line.says).0.into_owned(),
        standing_time(line, now),
    )
}

/// What a screen reader hears for a row. The state is never the mark alone:
/// it hears the word.
pub(super) fn row_heard(line: &Line, name: &str, says: &str, time: &str) -> String {
    let word = line.standing.word();
    [name, word.as_str(), says, time]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

/// Lays `row` out as a row of the Subagents or the Swarm list: its mark, its
/// name with the time beside it, and under them the line that says what it
/// does.
pub(super) fn row_layout(
    row: gpui::Stateful<gpui::Div>,
    line: &Line,
    (name, says, time): (String, String, String),
) -> gpui::Stateful<gpui::Div> {
    let needs_you = line.standing == Standing::NeedsYou;
    row.flex()
        .items_start()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(8.))
        .rounded(crate::ui::rad(8.))
        // One it started sits under it, a step in for each one above it.
        .children((0..line.depth.min(4)).map(|_| div().flex_none().w(crate::ui::sp(8.))))
        .child(
            div()
                .flex_none()
                .pt(crate::ui::sp(4.))
                .child(standing_mark(line.standing)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(crate::ui::sp(2.))
                // The time sits beside the name, so the line under it has
                // the row's whole width.
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .ty(Type::Label)
                                .text_color(theme::text())
                                .child(name.clone()),
                        )
                        .child(div().flex_none().child(ui::text(
                            Type::Caption,
                            theme::text_faint(),
                            time,
                        ))),
                )
                .when(!says.is_empty() && says != name, |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(if needs_you {
                                theme::needs_you()
                            } else {
                                theme::text_subtle()
                            })
                            .child(says),
                    )
                }),
        )
}

impl Shell {
    /// The Workspace panel is on screen at its Session tab.
    pub(super) fn subagents_shown(&self) -> bool {
        self.has_projects()
            && self.panel.customize.is_none()
            && self.panel_shown()
            && self.panel.tab == PanelTab::Session
    }

    /// Opens the Workspace panel at its Session tab, or goes back to its
    /// Sessions tab when that is what shows.
    pub(super) fn toggle_subagents(&mut self, cx: &mut Context<Self>) {
        if self.subagents_shown() {
            self.set_panel_tab(PanelTab::Sessions, cx);
            return;
        }
        self.show_subagents_tab(cx);
        self.subagents.dismissed = false;
        self.sync_subagent_tick(cx);
        cx.notify();
    }

    /// Switches the Workspace panel's tab. Leaving Session means a new
    /// subagent or pull request should not pull the panel back to it.
    pub(super) fn set_panel_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        if self.panel.tab == PanelTab::Session && tab != PanelTab::Session {
            self.subagents.dismissed = true;
        }
        self.panel.tab = tab;
        if tab == PanelTab::Session {
            // Picked by hand, the tab belongs to the session in front now.
            self.subagents.home = self.active_session_id();
            self.sync_subagent_tick(cx);
        }
        cx.notify();
    }

    /// Shows the Workspace panel at its Session tab, in Customize's place
    /// if that is open.
    fn show_subagents_tab(&mut self, cx: &mut Context<Self>) {
        if self.panel.customize.is_some() {
            self.close_customize(cx);
        }
        self.subagents.home = self.active_session_id();
        self.panel.tab = PanelTab::Session;
        if !self.panel.open {
            self.panel.open = true;
            self.save(cx);
        }
    }

    /// Opens the Session tab on the list, or on `subagent` of session `session`.
    pub(super) fn open_subagent(
        &mut self,
        session: SharedString,
        subagent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_subagents_tab(cx);
        self.subagents.home = Some(session.clone());
        match subagent {
            Some(id) => self.show_subagent(session, &id, window, cx),
            None => self.subagents.view = None,
        }
        self.sync_subagent_tick(cx);
        cx.notify();
    }

    /// A new subagent in a session.
    pub(super) fn subagent_spawned(&mut self, session: &str, cx: &mut Context<Self>) {
        self.session_connected(session, cx);
        self.sync_subagent_tick(cx);
    }

    /// The session got something the Session tab shows (a subagent, a pull
    /// request): the panel switches to that tab for the one on screen, unless
    /// the user left it, or is busy in another tab than Sessions.
    pub(super) fn session_connected(&mut self, session: &str, cx: &mut Context<Self>) {
        let active = self
            .active_session_id()
            .is_some_and(|a| a.as_ref() == session);
        if active
            && !self.subagents.dismissed
            && self.panel.customize.is_none()
            && (self.panel.tab == PanelTab::Sessions || self.session_tab_elsewhere())
        {
            // A closed panel stays closed, with this tab ready for when it is
            // opened. After a restart the branch read finds its old pull
            // request again, which would open it every time.
            self.subagents.home = self.active_session_id();
            self.panel.tab = PanelTab::Session;
        }
        cx.notify();
    }

    /// A read of the branch's pull request (the environment's own, or the
    /// project's list) ended. Those don't go through the session, so a pull
    /// request that turns up there connects it here.
    pub(super) fn branch_pr_read(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_session_id() else {
            self.branch_pr_seen = None;
            return;
        };
        let has = self.session_has_pr(cx);
        // `None` for a session not looked at yet: it may have had one all along.
        let had = match &self.branch_pr_seen {
            Some((seen, had)) if *seen == id => Some(*had),
            _ => None,
        };
        self.branch_pr_seen = Some((id.clone(), has));
        if has && had == Some(false) {
            self.session_connected(&id, cx);
        }
    }

    fn session_thread(&self, session: &str) -> Option<Entity<Thread>> {
        let env = self.env();
        env.sessions[env.session_index(session)?]
            .live
            .as_ref()
            .map(|l| l.thread.clone())
    }

    fn show_subagent(
        &mut self,
        session: SharedString,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.session_thread(&session) else {
            return;
        };
        let Some((id, child)) = thread
            .read(cx)
            .subagent(id)
            .map(|s| (s.id.clone(), s.thread.clone()))
        else {
            return;
        };
        if self
            .subagents
            .view
            .as_ref()
            .is_some_and(|v| v.session == session && v.id == id)
        {
            return;
        }
        let child_thread = child.clone();
        let view = cx.new(|cx| ThreadView::new(child, window, cx));
        view.update(cx, |v, _| {
            v.set_can_tell_us(!crate::telemetry::blocked());
            v.set_block_scope(format!("{session}:{id}"));
        });
        let (env, sid) = (self.env().path.clone(), session.clone());
        let events = cx.subscribe_in(
            &view,
            window,
            move |this, _, ev: &ThreadViewEvent, window, cx| match ev {
                ThreadViewEvent::OpenFile(file, line) => {
                    this.open_file_beside(&env, file, *line, window, cx)
                }
                ThreadViewEvent::OpenArtifact(file) => {
                    this.open_artifact_beside(&env, file, window, cx)
                }
                ThreadViewEvent::OpenSubagent(id) => {
                    this.open_subagent(sid.clone(), id.clone(), window, cx)
                }
                ThreadViewEvent::AddNote { .. } => {}
                // Only a session's own view gets the unread divider.
                ThreadViewEvent::Recap { .. } | ThreadViewEvent::EditUnsent => {}
                // A subagent takes no prompts: with nothing to connect with,
                // the Marketplace's search shows that.
                ThreadViewEvent::Connect { service } => {
                    this.connect_service(&env, None, service.clone(), window, cx)
                }
                ThreadViewEvent::TellUs { error_event, agent } => this.tell_us(
                    &child_thread,
                    error_event.clone(),
                    agent.clone(),
                    window,
                    cx,
                ),
            },
        );
        self.subagents.view = Some(SubagentView {
            session,
            id,
            view,
            _events: events,
        });
    }

    /// Keeps the elapsed times of running subagents counting while the tab shows them.
    pub(super) fn sync_subagent_tick(&mut self, cx: &mut Context<Self>) {
        if self.subagents.tick.is_some() || !self.subagents_running(cx) {
            return;
        }
        self.subagents.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |this, cx| {
                    let going = this.subagents_running(cx);
                    if going {
                        cx.notify();
                    } else {
                        this.subagents.tick = None;
                    }
                    going
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// A row of the tab counts time: a subagent runs, or a worker of the
    /// session's swarm does.
    fn subagents_running(&self, cx: &App) -> bool {
        self.subagents_shown()
            && (self
                .active_thread(cx)
                .is_some_and(|t| t.read(cx).running_subagents() > 0)
                || self
                    .active_session_id()
                    .is_some_and(|id| self.swarm_live(&id)))
    }

    /// The Session tab's body.
    pub(super) fn render_subagents(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let session = self.active_session_id();
        let thread = self.active_thread(cx);
        // The tick stops while the tab is out of sight, and reopening the
        // panel or switching sessions doesn't pass through `set_panel_tab`:
        // drawing the tab with a subagent or a worker running starts it again.
        if self.subagents.tick.is_none() && self.subagents_running(cx) {
            let shell = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |this, cx| this.sync_subagent_tick(cx));
            });
        }
        let opened = self
            .subagents
            .view
            .as_ref()
            .filter(|v| Some(&v.session) == session.as_ref())
            .and_then(|v| {
                let t = thread.as_ref()?.read(cx);
                let id = &t.subagent(&v.id)?.id;
                let line = t.subagent_lines(cx).into_iter().find(|l| l.id == *id)?;
                Some((v.view.clone(), line))
            });

        // The tab names the session; a transcript gets a bar with the way back.
        let header = opened.as_ref().map(|(_, line)| {
            let now = crate::account::unix_now();
            let name = crate::redact::chat_text(&line.name).0.into_owned();
            let word = line.standing.word();
            // "Failed · 3m ago" says the state itself; the others get the
            // word, then how long.
            let time = standing_time(line, now);
            let ended = matches!(line.standing, Standing::Failed | Standing::Stopped);
            let state = if ended {
                time
            } else {
                format!("{word} · {time}")
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(36.))
                .pl(crate::ui::sp(6.))
                .pr(crate::ui::sp(12.))
                .gap(crate::ui::sp(6.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    icon_button("subagent-back", "arrow-left01", 14., t!("subagents-back"))
                        // action: none, goes back within this tab.
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_subagent(window, cx);
                        })),
                )
                .child(standing_mark(line.standing))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(name),
                )
                .child(
                    div()
                        .id("subagent-state")
                        .role(gpui::Role::Status)
                        .aria_label(state.clone())
                        .flex_none()
                        .ty(Type::Caption)
                        .text_color(if line.standing == Standing::NeedsYou {
                            theme::needs_you()
                        } else {
                            theme::text_subtle()
                        })
                        .child(state),
                )
        });

        let body: AnyElement = match (&opened, &thread) {
            (Some((view, ..)), _) => gpui::AnyView::from(view.clone())
                .cached(gpui::StyleRefinement::default().size_full())
                .into_any_element(),
            (None, None) => ui::empty_state(
                "bot",
                &t!("subagents-no-session"),
                &t!("subagents-no-session-body"),
                None,
            )
            .into_any_element(),
            (None, Some(thread)) => {
                let pr = self.session_pr(thread, cx);
                // The ones that need you first; the done fold into one line.
                let now = crate::account::unix_now();
                let lines = thread.read(cx).subagent_lines(cx);
                let tally = subagent_list::tally(&lines);
                let (done, rows): (Vec<Line>, Vec<Line>) =
                    lines.into_iter().partition(|l| l.group == Standing::Done);
                let sid = session.clone().unwrap_or_default();
                let count = tally.total;
                // A folded section builds nothing and starts no reads.
                let issue_body = self
                    .section_open(SessionSection::Issue)
                    .then(|| self.render_issue_section(&sid, cx));
                let artifacts = self.render_artifacts_section(thread, cx);
                let swarm = self.render_swarm_section(&sid, now, window, cx);
                let card = pr.as_ref().map(|p| (p.repo.clone(), p.number));
                let next = self.render_next_step(card.as_ref().map(|(r, n)| (r.as_str(), *n)), cx);
                let pr_body = self
                    .section_open(SessionSection::PullRequest)
                    .then(|| match pr {
                        Some(pr) => self.pr_section(pr, session.as_ref(), cx),
                        None => section_note(t!("session-pr-none")),
                    });
                div()
                    .id("subagent-list")
                    // Its own height, or it grows with its rows and never scrolls.
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(2.))
                    .p(crate::ui::sp(6.))
                    .overflow_y_scroll()
                    .children(next)
                    .child(self.fold_title(
                        SessionSection::Issue,
                        t!("session-issue-title"),
                        None,
                        cx,
                    ))
                    .children(issue_body)
                    .child(self.fold_title(
                        SessionSection::PullRequest,
                        t!("subagents-pull-request"),
                        None,
                        cx,
                    ))
                    .children(pr_body)
                    .when_some(artifacts, |d, (n, body)| {
                        d.child(self.fold_title(
                            SessionSection::Artifacts,
                            t!("session-artifacts-title"),
                            Some(n.to_string().into()),
                            cx,
                        ))
                        .when(self.section_open(SessionSection::Artifacts), |d| {
                            d.child(body)
                        })
                    })
                    .children(swarm)
                    // Only a session that handed work off has a list to show.
                    .when(count > 0, |d| {
                        d.child(self.fold_title(
                            SessionSection::Subagents,
                            t!("subagents-title"),
                            Some(subagent_list::tally_words(tally).into()),
                            cx,
                        ))
                        .when(
                            self.section_open(SessionSection::Subagents),
                            |d| {
                                let open = self.subagents.done_open;
                                d.children(rows.iter().map(|l| self.subagent_row(l, now, &sid, cx)))
                                    .when(!done.is_empty(), |d| {
                                        d.child(self.done_fold(
                                            SessionSection::Subagents,
                                            done.len(),
                                            open,
                                            cx,
                                        ))
                                    })
                                    .when(open, |d| {
                                        d.children(done.iter().map(|l| {
                                            // Comes in under the line that opened it.
                                            motion::enter(
                                                div().child(self.subagent_row(l, now, &sid, cx)),
                                                SharedString::from(format!("subagent-in-{}", l.id)),
                                                motion::From::Above,
                                                4.,
                                                motion::FAST,
                                            )
                                        }))
                                    })
                            },
                        )
                    })
                    .into_any_element()
            }
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            // Esc in a transcript goes back to the list. The find bar takes
            // its own Esc first.
            .when(opened.is_some(), |d| {
                d.on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified() {
                        cx.stop_propagation();
                        this.close_subagent(window, cx);
                    }
                }))
            })
            .children(header)
            .child(div().flex_1().min_h_0().child(body))
    }

    /// Back from a subagent's transcript to the list, with the keyboard on
    /// the row it was opened from: the transcript that held the focus is gone.
    fn close_subagent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.subagents.view.take() else {
            return;
        };
        let row = self
            .subagents
            .came_from
            .as_ref()
            .map(|(_, row)| row.clone());
        if view.view.focus_handle(cx).contains_focused(window, cx)
            && let Some(row) = row
        {
            window.focus(&row, cx);
        }
        cx.notify();
    }

    /// Whether a Session section is open (not folded shut).
    pub(super) fn section_open(&self, section: SessionSection) -> bool {
        !self.panel.session_folded.contains(&section)
    }

    /// A section's title, which folds it open or shut.
    pub(super) fn fold_title(
        &self,
        section: SessionSection,
        title: SharedString,
        count: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.section_open(section);
        let name = match &count {
            Some(n) => format!("{title}, {n}"),
            None => title.to_string(),
        };
        section_title(title, count)
            .id(SharedString::from(format!(
                "session-fold-{}",
                section.name()
            )))
            .map(|d| ui::labelled(d, gpui::Role::Button, name))
            .aria_expanded(open)
            .cursor_pointer()
            .child(
                icon(
                    if open {
                        "arrow-down01"
                    } else {
                        "arrow-right01"
                    },
                    12.,
                )
                .text_color(theme::text_faint()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let folded = &mut this.panel.session_folded;
                if !folded.remove(&section) {
                    folded.insert(section);
                }
                this.save(cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The session on screen is connected to a pull request.
    pub(super) fn session_has_pr(&self, cx: &App) -> bool {
        self.active_thread(cx)
            .is_some_and(|t| self.session_pr(&t, cx).is_some())
    }

    /// The pull request of the session `thread` belongs to, from its own link or
    /// its environment's branch.
    fn session_pr(&self, thread: &Entity<Thread>, cx: &App) -> Option<PrCard> {
        let link = thread.read(cx).meta().pr;
        let env = self.env();
        let ci = self.ci.read(cx);
        let repo = ci.repo(&self.project().path);
        pr_card(link.as_deref(), &env.branch, repo, env.pr.as_ref())
    }

    fn pr_section(
        &self,
        pr: PrCard,
        session: Option<&SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let env_path = self.env().path.clone();
        // Whether the session watches this pull request (it may watch
        // another one); None when it can't watch (on a server).
        let watching = session.and_then(|id| {
            let watched = self.watching(&env_path, id)?;
            Some((id.clone(), watched.as_deref() == Some(pr.url.as_str())))
        });
        let PrCard {
            number,
            url,
            repo,
            title,
            state,
            review,
            conflicts,
            checks,
        } = pr;
        let actions = self.pr_actions(&repo, number, cx);
        let failed_run = checks.and_then(|(s, id)| (s == ci::State::Failed).then_some(id));
        let checks = checks.and_then(|(s, _)| checks_label(s));
        let open = url.clone();
        let watch_url = url.clone();
        div()
            .id("session-pr")
            .flex()
            .flex_col()
            .gap(crate::ui::sp(6.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .hover(|d| d.bg(theme::fill_hover()))
            .tooltip(ui::tip_text(t!("subagents-open-pr")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .child(icon("git-pull-request", 14.).text_color(theme::text_subtle()))
                    .child(ui::text(
                        Type::Label,
                        theme::text_subtle(),
                        format!("#{number}"),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(repo),
                    )
                    .when_some(state, |d, (label, tone)| d.child(ui::tag(label, tone))),
            )
            .when_some(title, |d, title| {
                d.child(
                    div()
                        .min_w_0()
                        .line_clamp(2)
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(title),
                )
            })
            .when(checks.is_some() || review.is_some() || conflicts, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(crate::ui::sp(4.))
                        .when_some(checks, |d, (label, tone)| {
                            d.child(match failed_run {
                                // A red build opens its run, not the pull request.
                                Some(id) => div()
                                    .id("session-pr-checks")
                                    .tooltip(ui::tip_text(t!("subagents-open-failed-run")))
                                    .child(ui::tag(label, tone))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_runs_tab(Some(id), window, cx);
                                    }))
                                    .into_any_element(),
                                None => ui::tag(label, tone).into_any_element(),
                            })
                        })
                        .when_some(review, |d, (label, tone)| d.child(ui::tag(label, tone)))
                        .when(conflicts, |d| {
                            d.child(ui::tag(t!("subagents-conflicts"), Tone::Danger))
                        }),
                )
            })
            .when_some(actions, |d, actions| d.child(actions))
            .when_some(watching, |d, (id, on)| {
                let tip = if on {
                    t!("subagents-watching-tip")
                } else {
                    t!("subagents-watch-tip")
                };
                d.child(
                    div().flex().child(
                        ui::chip(
                            "session-pr-watch",
                            if on {
                                t!("subagents-watching")
                            } else {
                                t!("subagents-watch")
                            },
                            on,
                        )
                        .tooltip(ui::tip_text(tip))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let url = (!on).then(|| watch_url.clone());
                            this.set_watch(&env_path, &id, url, cx);
                        })),
                    ),
                )
            })
            // Through the shell, as a chat link: the GitHub tab when it has the
            // pull request, else the page.
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_url(open.clone(), window, cx)),
            )
            .into_any_element()
    }

    /// "5 done": the finished subagents, or the finished workers of the
    /// Swarm section, in one line, which opens them.
    pub(super) fn done_fold(
        &self,
        section: SessionSection,
        count: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = t!("subagent-done-count", count = count);
        ui::focusable(ui::labelled(
            div().id(SharedString::from(format!("{}-done-fold", section.name()))),
            gpui::Role::Button,
            label.clone(),
        ))
        .aria_expanded(open)
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(6.))
        .rounded(crate::ui::rad(8.))
        .cursor_pointer()
        .hover(|d| d.bg(theme::fill_hover()))
        .child(
            div().flex().flex_none().justify_center().w(px(10.)).child(
                icon(
                    if open {
                        "arrow-down01"
                    } else {
                        "arrow-right01"
                    },
                    12.,
                )
                .text_color(theme::text_faint()),
            ),
        )
        .child(ui::text(Type::Caption, theme::text_subtle(), label))
        // action: none, folds a list in this tab.
        .on_click(cx.listener(move |this, _, _, cx| {
            let open = match section {
                SessionSection::Swarm => &mut this.subagents.swarm.done_open,
                _ => &mut this.subagents.done_open,
            };
            *open = !*open;
            cx.notify();
        }))
        .into_any_element()
    }

    fn subagent_row(
        &self,
        line: &Line,
        now: u64,
        session: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = session.clone();
        let id = line.id.clone();
        let words = row_words(line, now);
        let heard = row_heard(line, &words.0, &words.1, &words.2);
        let came_from = self
            .subagents
            .came_from
            .as_ref()
            .filter(|(from, _)| *from == id)
            .map(|(_, focus)| focus.clone());
        let row = ui::focusable(ui::labelled(
            div().id(SharedString::from(format!("subagent-row-{id}"))),
            gpui::Role::Button,
            heard,
        ))
        .when_some(came_from, |d, focus| d.track_focus(&focus))
        .cursor_pointer()
        .hover(|d| d.bg(theme::fill_hover()))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_subagent(session.clone(), Some(id.clone()), window, cx);
            // The keyboard goes with it, so Esc comes back to this row.
            this.subagents.came_from = Some((id.clone(), cx.focus_handle()));
            if let Some(v) = &this.subagents.view {
                let focus = v.view.focus_handle(cx);
                window.focus(&focus, cx);
            }
        }));
        row_layout(row, line, words).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://github.com/acme/app/pull/12";

    fn open_pr(number: u64, branch: &str, draft: bool) -> ci::Pr {
        ci::Pr {
            number,
            title: format!("Pull request {number}"),
            head_ref_name: branch.into(),
            url: format!("https://github.com/acme/app/pull/{number}"),
            is_draft: draft,
            review_decision: Some("APPROVED".into()),
            mergeable: Some("CONFLICTING".into()),
        }
    }

    fn failed_run(id: u64, branch: &str) -> ci::Run {
        ci::Run {
            id,
            number: id,
            display_title: String::new(),
            workflow_name: "CI".into(),
            head_branch: branch.into(),
            head_sha: String::new(),
            event: "push".into(),
            status: "completed".into(),
            conclusion: Some("failure".into()),
            created_at: "2026-11-20T10:00:00Z".into(),
            started_at: None,
            updated_at: "2026-11-20T10:00:00Z".into(),
            url: String::new(),
            attempt: 1,
        }
    }

    #[test]
    fn reads_owner_repo_and_number_from_a_pull_request_link() {
        assert_eq!(parse_pr_url(URL), Some(("acme/app".into(), 12)));
        assert_eq!(parse_pr_url("https://github.com/acme/app/issues/12"), None);
        assert_eq!(parse_pr_url("https://example.com/acme/app/pull/12"), None);
    }

    #[test]
    fn a_linked_pull_request_shows_its_review_and_checks() {
        let mut repo = ci::Repo::default();
        repo.prs = vec![open_pr(12, "feat", false)];
        repo.runs = vec![failed_run(7, "feat")];
        // The environment is on another branch: the link decides, not the branch.
        let card = pr_card(Some(URL), "main", Some(&repo), None).unwrap();
        assert_eq!(card.number, 12);
        assert_eq!(card.title.as_deref(), Some("Pull request 12"));
        assert_eq!(card.state, Some((OPEN, Tone::Success)));
        assert_eq!(card.review, Some((APPROVED, Tone::Success)));
        assert!(card.conflicts);
        assert_eq!(card.checks, Some((ci::State::Failed, 7)));
    }

    #[test]
    fn without_a_link_the_branch_pull_request_shows() {
        let mut repo = ci::Repo::default();
        repo.prs = vec![open_pr(12, "feat", true)];
        let card = pr_card(None, "feat", Some(&repo), None).unwrap();
        assert_eq!(
            (card.number, card.state),
            (12, Some((DRAFT, Tone::Neutral)))
        );
        assert_eq!(pr_card(None, "other", Some(&repo), None), None);
        assert_eq!(pr_card(None, "feat", None, None), None);
    }

    #[test]
    fn without_project_pull_requests_the_branch_read_names_an_open_one() {
        let mut read = git::PullRequest {
            number: 12,
            url: URL.into(),
            state: "OPEN".into(),
            is_draft: false,
        };
        let card = pr_card(None, "feat", None, Some(&read)).unwrap();
        assert_eq!((card.number, card.state), (12, Some((OPEN, Tone::Success))));
        read.state = "MERGED".into();
        assert_eq!(pr_card(None, "feat", None, Some(&read)), None);
        read.state = "CLOSED".into();
        assert_eq!(pr_card(None, "feat", None, Some(&read)), None);
    }

    #[test]
    fn a_merged_read_wins_over_a_stale_open_entry() {
        let mut repo = ci::Repo::default();
        repo.prs = vec![open_pr(12, "feat", false)];
        let merged = git::PullRequest {
            number: 12,
            url: URL.into(),
            state: "MERGED".into(),
            is_draft: false,
        };
        let card = pr_card(Some(URL), "feat", Some(&repo), Some(&merged)).unwrap();
        assert_eq!(card.state, Some((MERGED, Tone::Accent)));
        assert_eq!(card.title.as_deref(), Some("Pull request 12"));
        assert_eq!((card.review, card.conflicts), (None, false));
    }

    #[test]
    fn a_merged_pull_request_says_so_from_the_branch_read() {
        let merged = git::PullRequest {
            number: 12,
            url: URL.into(),
            state: "MERGED".into(),
            is_draft: false,
        };
        let card = pr_card(Some(URL), "feat", None, Some(&merged)).unwrap();
        assert_eq!(card.state, Some((MERGED, Tone::Accent)));
        assert_eq!((card.title, card.review, card.checks), (None, None, None));
        assert_eq!(card.repo, "acme/app");
    }

    #[test]
    fn another_repository_with_the_same_number_is_not_ours() {
        let mut other = open_pr(12, "feat", false);
        other.url = "https://github.com/acme/other/pull/12".into();
        let mut repo = ci::Repo::default();
        repo.prs = vec![other];
        let card = pr_card(Some(URL), "feat", Some(&repo), None).unwrap();
        assert_eq!((card.title, card.state), (None, None));
    }
}
