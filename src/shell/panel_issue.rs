//! The Session tab's Issue section: the issue the session on screen works
//! on, read from Linear or GitHub, and the picker that links, changes or
//! unlinks it (`crate::issue_link`).

use std::collections::HashMap;

use super::*;
use crate::input::{InputEvent, TextInput};
use crate::issue_link::{IssueLink, IssueRef, Source};
use crate::linear::ApiError;
use crate::t;
use crate::ui::{Tone, Type, Typography as _};

/// Most issues the picker lists.
const PICKS: usize = 20;
/// The picker waits this long after a keystroke before it searches.
const SEARCH_AFTER: std::time::Duration = std::time::Duration::from_millis(200);

/// A failed team-key read is tried again after this long.
const TEAMS_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// What the section knows of an issue.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Read {
    Loading,
    Ready {
        title: String,
        state: String,
        url: String,
    },
    /// The tracker has no such issue (deleted, or moved and renamed).
    NotFound,
    /// No Linear sign-in, or GitHub's `gh` is signed out.
    SignedOut,
    Failed(String),
}

/// A result in the picker.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pick {
    pub issue: IssueRef,
    pub title: String,
}

/// The picker open in the Issue section.
pub(super) struct Picker {
    session: SharedString,
    input: Entity<TextInput>,
    picks: Vec<Pick>,
    cursor: usize,
    /// The search the picks answer; a newer one replaces them when it lands.
    term: String,
    searching: bool,
    /// The search under way; a newer keystroke drops it.
    search: Option<Task<()>>,
    _events: Subscription,
}

/// The Issue section's state, kept apart from the rest of the shell.
#[derive(Default)]
pub(super) struct Issues {
    /// Per Linear sign-in, the keys of its teams. None until read; a
    /// sign-in whose read failed has none.
    teams: Option<Vec<(String, Vec<String>)>>,
    reading_teams: bool,
    /// When a sign-in's team read failed: the keys are read again after
    /// [`TEAMS_RETRY`], rather than staying short until a restart.
    teams_failed_at: Option<std::time::Instant>,
    reads: HashMap<IssueRef, Read>,
    pub picker: Option<Picker>,
}

impl Issues {
    /// Whether the team keys should be read: never yet, or a read failed
    /// at least [`TEAMS_RETRY`] ago.
    fn wants_teams(&self, now: std::time::Instant) -> bool {
        !self.reading_teams
            && (self.teams.is_none()
                || self
                    .teams_failed_at
                    .is_some_and(|at| now.duration_since(at) >= TEAMS_RETRY))
    }

    /// A Linear sign-in was added or removed: what was read with the old
    /// ones (team keys, signed-out or failed issues) is read again.
    pub fn forget_linear(&mut self) {
        self.teams = None;
        self.teams_failed_at = None;
        self.reads
            .retain(|issue, _| !matches!(issue, IssueRef::Linear { .. }));
    }

    /// Every team key the Linear sign-ins can see.
    fn team_keys(&self) -> Vec<String> {
        self.teams
            .iter()
            .flatten()
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect()
    }
}

/// The Linear sign-in whose teams hold `id`'s team, else the first one.
fn linear_session_for(
    sessions: &[crate::linear::Session],
    teams: &[(String, Vec<String>)],
    id: &str,
) -> Option<crate::linear::Session> {
    let team = id.split('-').next().unwrap_or_default();
    teams
        .iter()
        .find(|(_, keys)| keys.iter().any(|k| k.eq_ignore_ascii_case(team)))
        .and_then(|(sid, _)| sessions.iter().find(|s| &s.id == sid))
        .or_else(|| sessions.first())
        .cloned()
}

fn read_linear(session: Option<crate::linear::Session>, id: &str) -> Read {
    let Some(session) = session else {
        return Read::SignedOut;
    };
    match crate::linear::issues::one(&session, id) {
        Ok(Some(i)) => Read::Ready {
            title: i.title,
            state: i.state,
            url: i.url,
        },
        Ok(None) => Read::NotFound,
        Err(ApiError::SignedOut) => Read::SignedOut,
        Err(e) => Read::Failed(e.message()),
    }
}

fn read_github(repo: &str, number: u64) -> Read {
    let item = crate::github::pr::ItemRef {
        repo: repo.to_string(),
        number,
        kind: crate::github::pr::ItemKind::Issue,
    };
    match crate::github::pr::fetch_issue(&item) {
        Ok(i) => Read::Ready {
            state: if i.open() {
                t!("session-issue-open").to_string()
            } else {
                t!("session-issue-closed").to_string()
            },
            title: i.title,
            url: i.url,
        },
        Err(crate::github::Problem::SignedOut | crate::github::Problem::NoGh) => Read::SignedOut,
        // `gh` says so in words: "Could not resolve to an issue".
        Err(crate::github::Problem::Other(m)) if m.contains("Could not resolve") => Read::NotFound,
        Err(e) => Read::Failed(e.text()),
    }
}

/// Issues for the picker: the assigned ones when `term` is empty, else a
/// search of Linear and of the project's GitHub issues.
fn find(
    sessions: Vec<crate::linear::Session>,
    project: std::path::PathBuf,
    term: String,
) -> Vec<Pick> {
    let repo = super::palette::repo_slug(&project);
    let mut linear = Vec::new();
    for s in &sessions {
        let found = if term.is_empty() {
            crate::linear::issues::assigned(s).map(|a| a.issues)
        } else {
            crate::linear::issues::search(s, &term)
        };
        linear.extend(found.unwrap_or_default().into_iter().map(|i| Pick {
            issue: IssueRef::Linear { id: i.identifier },
            title: i.title,
        }));
    }
    let mut github = Vec::new();
    if let Some(repo) = repo {
        github.extend(
            github_issues(&repo, &term)
                .into_iter()
                .map(|(number, title)| Pick {
                    issue: IssueRef::GitHub {
                        repo: repo.clone(),
                        number,
                    },
                    title,
                }),
        );
    }
    merge_picks(linear, github, PICKS)
}

/// Linear's and GitHub's picks in one list of at most `cap`, each issue
/// once. GitHub keeps up to half the room, so a long Linear list can't
/// hide it; whatever one source leaves goes to the other.
fn merge_picks(linear: Vec<Pick>, github: Vec<Pick>, cap: usize) -> Vec<Pick> {
    let mut seen = std::collections::HashSet::new();
    let mut once = |picks: Vec<Pick>| -> Vec<Pick> {
        picks
            .into_iter()
            .filter(|p| seen.insert(p.issue.clone()))
            .collect()
    };
    let (linear, github) = (once(linear), once(github));
    let github_room = github
        .len()
        .min(cap / 2)
        .max(cap.saturating_sub(linear.len()));
    let linear_room = cap.saturating_sub(github.len().min(github_room));
    linear
        .into_iter()
        .take(linear_room)
        .chain(github.into_iter().take(github_room))
        .take(cap)
        .collect()
}

/// The repository's open issues: assigned to the person when `term` is
/// empty, else those matching it.
fn github_issues(repo: &str, term: &str) -> Vec<(u64, String)> {
    #[derive(serde::Deserialize)]
    struct Row {
        number: u64,
        title: String,
    }
    let mut args = vec![
        "issue", "list", "-R", repo, "--state", "open", "--limit", "20",
    ];
    if term.is_empty() {
        args.extend(["--assignee", "@me"]);
    } else {
        args.extend(["--search", term]);
    }
    args.extend(["--json", "number,title"]);
    crate::github::gh_json::<Vec<Row>>(&std::env::temp_dir(), &args, crate::platform::GIT_REMOTE)
        .map(|rows| rows.into_iter().map(|r| (r.number, r.title)).collect())
        .unwrap_or_default()
}

impl Shell {
    /// The issue the session on screen works on, and how it got it.
    pub(super) fn session_issue(&self) -> Option<(IssueRef, Source)> {
        let id = self.active_session_id()?;
        let env = self.env();
        let session = &env.sessions[env.session_index(&id)?];
        crate::issue_link::effective(
            session.issue.as_ref(),
            env.sync.branch.as_deref(),
            &self.issues.team_keys(),
        )
    }

    /// Reads the Linear team keys once, so a branch name can link an issue.
    fn ensure_issue_teams(&mut self, cx: &mut Context<Self>) {
        if !self.issues.wants_teams(std::time::Instant::now()) {
            return;
        }
        self.issues.reading_teams = true;
        cx.spawn(async move |this, cx| {
            let teams = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    let mut failed = false;
                    let teams = crate::linear::sessions()
                        .into_iter()
                        .filter_map(|s| match crate::linear::issues::team_keys(&s) {
                            Ok(keys) => Some((s.id, keys)),
                            Err(_) => {
                                failed = true;
                                None
                            }
                        })
                        .collect::<Vec<_>>();
                    (teams, failed)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                let (teams, failed) = teams;
                this.issues.reading_teams = false;
                this.issues.teams = Some(teams);
                this.issues.teams_failed_at = failed.then(std::time::Instant::now);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads `issue` once, or again when `again` (Retry, a new sign-in).
    fn ensure_issue_read(&mut self, issue: &IssueRef, again: bool, cx: &mut Context<Self>) {
        if !again && self.issues.reads.contains_key(issue) {
            return;
        }
        self.issues.reads.insert(issue.clone(), Read::Loading);
        let teams = self.issues.teams.clone().unwrap_or_default();
        let key = issue.clone();
        let issue = issue.clone();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        match &issue {
                            IssueRef::Linear { id } => {
                                let sessions = crate::linear::sessions();
                                read_linear(linear_session_for(&sessions, &teams, id), id)
                            }
                            IssueRef::GitHub { repo, number } => read_github(repo, *number),
                        }
                    },
                    |p| Read::Failed(p.to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.issues.reads.insert(key, read);
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves a session's issue link, or clears it with `None`.
    fn set_session_issue(
        &mut self,
        session: &SharedString,
        link: Option<IssueLink>,
        cx: &mut Context<Self>,
    ) {
        let env_path = self.env().path.clone();
        if let Some(s) = self.session_mut(&env_path, session)
            && s.issue != link
        {
            s.issue = link;
            self.save(cx);
            cx.notify();
        }
    }

    /// Opens the picker in the Issue section of `session`.
    fn open_issue_picker(
        &mut self,
        session: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| TextInput::new(t!("session-issue-search"), cx));
        let events = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, _, cx| match ev {
                InputEvent::Changed => {
                    let term = input.read(cx).text().trim().to_string();
                    this.search_issues(term, cx);
                }
                InputEvent::Up | InputEvent::Down => {
                    if let Some(p) = &mut this.issues.picker
                        && !p.picks.is_empty()
                    {
                        let n = p.picks.len();
                        p.cursor = if matches!(ev, InputEvent::Up) {
                            (p.cursor + n - 1) % n
                        } else {
                            (p.cursor + 1) % n
                        };
                        cx.notify();
                    }
                }
                InputEvent::Submit | InputEvent::SubmitAlt => {
                    let chosen = this
                        .issues
                        .picker
                        .as_ref()
                        .and_then(|p| p.picks.get(p.cursor).map(|k| k.issue.clone()));
                    if let Some(issue) = chosen {
                        this.choose_issue(issue, cx);
                    }
                }
                InputEvent::Cancel => {
                    this.issues.picker = None;
                    cx.notify();
                }
                InputEvent::Complete => {}
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.issues.picker = Some(Picker {
            session,
            input,
            picks: Vec::new(),
            cursor: 0,
            term: String::new(),
            searching: false,
            search: None,
            _events: events,
        });
        self.search_issues(String::new(), cx);
    }

    fn search_issues(&mut self, term: String, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.issues.picker else {
            return;
        };
        picker.term = term.clone();
        picker.searching = true;
        cx.notify();
        let project = self.project().path.clone();
        let wait = !term.is_empty();
        let task = cx.spawn(async move |this, cx| {
            if wait {
                cx.background_executor().timer(SEARCH_AFTER).await;
            }
            let asked = term.clone();
            let picks = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    find(crate::linear::sessions(), project, term)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                // A later search has the last word.
                if let Some(p) = &mut this.issues.picker
                    && p.term == asked
                {
                    p.picks = picks;
                    p.cursor = 0;
                    p.searching = false;
                    cx.notify();
                }
            });
        });
        if let Some(p) = &mut self.issues.picker {
            p.search = Some(task);
        }
    }

    fn choose_issue(&mut self, issue: IssueRef, cx: &mut Context<Self>) {
        let Some(picker) = self.issues.picker.take() else {
            return;
        };
        self.set_session_issue(&picker.session, Some(IssueLink::manual(issue)), cx);
    }

    /// The Issue section's body for the session on screen.
    pub(super) fn render_issue_section(
        &self,
        session: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Drawing can't start reads: they go after it.
        if self.issues.wants_teams(std::time::Instant::now()) {
            let shell = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |this, cx| this.ensure_issue_teams(cx));
            });
        }
        if self
            .issues
            .picker
            .as_ref()
            .is_some_and(|p| &p.session == session)
        {
            return self.render_issue_picker(cx);
        }
        let Some((issue, _)) = self.session_issue() else {
            let sid = session.clone();
            return div()
                .flex()
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(4.))
                .child(
                    ui::button_with(
                        "session-issue-link",
                        Some("link01"),
                        t!("session-issue-link"),
                        ui::ButtonKind::Ghost,
                        true,
                    )
                    .h(px(24.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_issue_picker(sid.clone(), window, cx)
                    })),
                )
                .into_any_element();
        };
        if !self.issues.reads.contains_key(&issue) {
            let (shell, wanted) = (cx.entity().downgrade(), issue.clone());
            cx.defer(move |cx| {
                let _ = shell.update(cx, |this, cx| this.ensure_issue_read(&wanted, false, cx));
            });
        }
        let read = self
            .issues
            .reads
            .get(&issue)
            .cloned()
            .unwrap_or(Read::Loading);
        let signed_out = matches!(read, Read::SignedOut);
        let failed = matches!(read, Read::Failed(_));
        let key = issue.key();
        let (title, note, url): (Option<String>, Option<SharedString>, Option<String>) = match read
        {
            Read::Loading => (None, Some(t!("session-issue-loading")), None),
            Read::Ready { title, state, url } => (Some(title), Some(state.into()), Some(url)),
            Read::NotFound => (None, Some(t!("session-issue-not-found")), None),
            Read::SignedOut => (None, None, None),
            Read::Failed(_) => (None, Some(t!("session-issue-failed")), None),
        };
        let linear = matches!(issue, IssueRef::Linear { .. });
        let (change_sid, unlink_sid) = (session.clone(), session.clone());
        let retry = issue.clone();
        div()
            .id("session-issue")
            .flex()
            .flex_col()
            .gap(crate::ui::sp(6.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .when_some(url, |d, url| {
                d.map(|d| ui::labelled(d, gpui::Role::Link, t!("session-issue-open-tip")))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::fill_hover()))
                    .tooltip(ui::tip_text(t!("session-issue-open-tip")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_url(url.clone(), window, cx)
                    }))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .child(
                        icon(if linear { "check-list" } else { "github" }, 14.)
                            .text_color(theme::text_subtle()),
                    )
                    .child(ui::text(Type::Label, theme::text_subtle(), key))
                    .child(div().flex_1())
                    .when_some(note, |d, note| d.child(ui::badge(note, Tone::Neutral))),
            )
            .when_some(title, |d, title| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .line_clamp(2)
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(title),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(crate::ui::sp(4.))
                    .when(signed_out && linear, |d| {
                        d.child(
                            ui::button(
                                "session-issue-connect",
                                t!("session-issue-connect-linear"),
                                ui::ButtonKind::Outline,
                                true,
                            )
                            .h(px(24.))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    crate::settings_view::start_on_linear();
                                    this.open_settings(window, cx);
                                },
                            )),
                        )
                    })
                    .when(failed, |d| {
                        d.child(
                            ui::button(
                                "session-issue-retry",
                                t!("session-issue-retry"),
                                ui::ButtonKind::Ghost,
                                true,
                            )
                            .h(px(24.))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ensure_issue_read(&retry, true, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        ui::button(
                            "session-issue-change",
                            t!("session-issue-change"),
                            ui::ButtonKind::Ghost,
                            true,
                        )
                        .h(px(24.))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_issue_picker(change_sid.clone(), window, cx);
                            },
                        )),
                    )
                    .child(
                        ui::button(
                            "session-issue-unlink",
                            t!("session-issue-unlink"),
                            ui::ButtonKind::Ghost,
                            true,
                        )
                        .h(px(24.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_session_issue(&unlink_sid, Some(IssueLink::Unlinked), cx);
                        })),
                    ),
            )
            .into_any_element()
    }

    fn render_issue_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(picker) = &self.issues.picker else {
            return div().into_any_element();
        };
        let cursor = picker.cursor;
        let rows: Vec<AnyElement> = picker
            .picks
            .iter()
            .enumerate()
            .map(|(i, pick)| {
                let issue = pick.issue.clone();
                let source = match pick.issue {
                    IssueRef::Linear { .. } => t!("session-issue-source-linear"),
                    IssueRef::GitHub { .. } => t!("session-issue-source-github"),
                };
                let name = format!("{} {}", pick.issue.key(), pick.title);
                div()
                    .id(("session-issue-pick", i))
                    .map(|d| ui::labelled(d, gpui::Role::ListBoxOption, name))
                    .aria_selected(i == cursor)
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .px(crate::ui::sp(6.))
                    .py(crate::ui::sp(4.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .cursor_pointer()
                    .when(i == cursor, |d| d.bg(theme::fill_selected()))
                    .hover(|d| d.bg(theme::fill_hover()))
                    .child(ui::text(
                        Type::Label,
                        theme::text_subtle(),
                        pick.issue.key(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text())
                            .child(pick.title.clone()),
                    )
                    .child(ui::badge(source, Tone::Neutral))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.choose_issue(issue.clone(), cx)),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty() && !picker.searching;
        div()
            .id("session-issue-picker")
            .role(gpui::Role::ListBox)
            .flex()
            .flex_col()
            .gap(crate::ui::sp(4.))
            .px(crate::ui::sp(6.))
            .py(crate::ui::sp(6.))
            .child(
                div()
                    .px(crate::ui::sp(6.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .text_size(px(ui::TEXT_SM))
                    .child(picker.input.clone()),
            )
            .when(picker.searching && rows.is_empty(), |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("session-issue-searching"),
                ))
            })
            .when(empty, |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("session-issue-no-match"),
                ))
            })
            .children(rows)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> crate::linear::Session {
        crate::linear::Session {
            id: id.into(),
            user_id: "u".into(),
            name: "N".into(),
            email: "e".into(),
            workspace_id: id.into(),
            workspace: "W".into(),
            url_key: "w".into(),
            credential: crate::linear::Credential::ApiKey {
                key: Default::default(),
            },
            added_at: 0,
        }
    }

    #[test]
    fn an_issue_is_read_with_the_sign_in_that_has_its_team() {
        let sessions = [session("a"), session("b")];
        let teams = vec![
            ("a".to_string(), vec!["ENG".to_string()]),
            ("b".to_string(), vec!["ARA".to_string()]),
        ];
        let got = linear_session_for(&sessions, &teams, "ARA-12").map(|s| s.id);
        assert_eq!(got.as_deref(), Some("b"));
        // An unknown team still tries the first sign-in.
        let got = linear_session_for(&sessions, &teams, "OPS-1").map(|s| s.id);
        assert_eq!(got.as_deref(), Some("a"));
        assert!(linear_session_for(&[], &teams, "ARA-1").is_none());
    }

    fn pick(issue: IssueRef) -> Pick {
        Pick {
            issue,
            title: String::new(),
        }
    }

    fn linear(n: usize) -> Vec<Pick> {
        (0..n)
            .map(|i| {
                pick(IssueRef::Linear {
                    id: format!("ENG-{i}"),
                })
            })
            .collect()
    }

    fn github(n: usize) -> Vec<Pick> {
        (0..n as u64)
            .map(|number| {
                pick(IssueRef::GitHub {
                    repo: "o/r".into(),
                    number,
                })
            })
            .collect()
    }

    fn sources(picks: &[Pick]) -> (usize, usize) {
        let l = picks
            .iter()
            .filter(|p| matches!(p.issue, IssueRef::Linear { .. }))
            .count();
        (l, picks.len() - l)
    }

    #[test]
    fn a_long_linear_list_leaves_github_its_room() {
        assert_eq!(sources(&merge_picks(linear(25), github(5), 20)), (15, 5));
        assert_eq!(sources(&merge_picks(linear(25), github(30), 20)), (10, 10));
        // Room one source leaves goes to the other.
        assert_eq!(sources(&merge_picks(linear(3), github(30), 20)), (3, 17));
        assert_eq!(sources(&merge_picks(linear(30), Vec::new(), 20)), (20, 0));
    }

    #[test]
    fn the_same_issue_shows_once_wherever_it_came_from() {
        let mut twice = linear(2);
        twice.extend(linear(2));
        assert_eq!(merge_picks(twice, Vec::new(), 20).len(), 2);
    }

    #[test]
    fn a_failed_team_read_is_tried_again_after_a_while() {
        let now = std::time::Instant::now();
        let mut issues = Issues::default();
        assert!(issues.wants_teams(now), "never read");
        issues.teams = Some(Vec::new());
        assert!(!issues.wants_teams(now), "read and fine");
        issues.teams_failed_at = Some(now);
        assert!(!issues.wants_teams(now), "failed just now");
        assert!(issues.wants_teams(now + TEAMS_RETRY));
        issues.reading_teams = true;
        assert!(!issues.wants_teams(now + TEAMS_RETRY), "one read at a time");
    }

    #[test]
    fn a_new_linear_sign_in_forgets_what_was_read_without_it() {
        let mut issues = Issues {
            teams: Some(Vec::new()),
            ..Default::default()
        };
        let linear = IssueRef::Linear { id: "ENG-1".into() };
        let github = IssueRef::GitHub {
            repo: "o/r".into(),
            number: 1,
        };
        issues.reads.insert(linear.clone(), Read::SignedOut);
        issues.reads.insert(github.clone(), Read::NotFound);
        issues.forget_linear();
        assert!(issues.teams.is_none());
        assert!(!issues.reads.contains_key(&linear));
        assert!(issues.reads.contains_key(&github), "GitHub reads stay");
    }

    #[test]
    fn signed_out_of_linear_reads_as_signed_out() {
        assert_eq!(read_linear(None, "ARA-1"), Read::SignedOut);
    }
}
