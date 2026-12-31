//! The Active list in the rail: every project's sessions that wait on the
//! user, then those that run, whichever project is selected. The project
//! list below it holds the rest, so nothing shows twice.

use super::rail::status_dot;
use super::*;
use crate::t;
use crate::ui::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    /// Waiting for an answer, or failed.
    NeedsYou,
    Running,
}

impl Group {
    fn title(self) -> SharedString {
        match self {
            Group::NeedsYou => t!("session-active-needs-you"),
            Group::Running => t!("session-active-running"),
        }
    }
}

/// Whether a session shows in the Active list, and so not in the project's.
pub(super) fn is_active(status: Status) -> bool {
    status != Status::Idle
}

/// Whether a session has a row in the Active list. A bot that works says so in
/// the Bots section when that is on screen (`in_bots`); one that waits on the
/// person is here too.
fn listed(status: Status, in_bots: bool) -> bool {
    is_active(status) && !(in_bots && status == Status::Working)
}

/// Sorts sessions, given as `(status, last activity)`, into the groups that
/// have any, each newest first. Waiting comes before failed in Needs you.
/// Idle ones are left out. Returns indices into `rows`.
pub(super) fn arrange(rows: &[(Status, u64)]) -> Vec<(Group, Vec<usize>)> {
    let pick = |want: &[Status]| {
        let mut ix: Vec<usize> = (0..rows.len())
            .filter(|&i| want.contains(&rows[i].0))
            .collect();
        let rank = |s: Status| want.iter().position(|w| *w == s);
        ix.sort_by(|&a, &b| {
            rank(rows[a].0)
                .cmp(&rank(rows[b].0))
                .then(rows[b].1.cmp(&rows[a].1))
        });
        ix
    };
    let mut out = vec![
        (Group::NeedsYou, pick(&[Status::NeedsInput, Status::Error])),
        (Group::Running, pick(&[Status::Working])),
    ];
    out.retain(|(_, ix)| !ix.is_empty());
    out
}

struct Row<'a> {
    project: usize,
    env: usize,
    session: &'a model::Session,
    /// What its row shows: its own state, its folded sessions' included.
    status: Status,
    /// Folded under its opener's row, and drawn there.
    kid: bool,
}

impl Shell {
    /// Whether a session waits or runs, so the Active list has rows.
    pub(super) fn any_active(&self) -> bool {
        let bots = self.bots_listed();
        self.projects.iter().any(|p| {
            let mut all = p.environments.iter().flat_map(|e| &e.sessions);
            let in_bots = bots && super::is_bot_folder(&p.path);
            all.any(|s| self.row_status(s).is_some_and(|s| listed(s, in_bots)))
        })
    }

    /// Nothing while no session waits or runs.
    pub(super) fn render_active_block(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut rows = Vec::new();
        let bots = self.bots_listed();
        for (pi, p) in self.projects.iter().enumerate() {
            if !self.in_picked_tab(pi) {
                continue;
            }
            let in_bots = bots && super::is_bot_folder(&p.path);
            for (ei, e) in p.environments.iter().enumerate() {
                for session in &e.sessions {
                    // None: folded under its opener's row.
                    let status = self.row_status(session);
                    let Some(status) = status.filter(|&s| listed(s, in_bots)) else {
                        continue;
                    };
                    rows.push(Row {
                        project: pi,
                        env: ei,
                        session,
                        status,
                        kid: false,
                    });
                }
            }
        }
        let keys: Vec<_> = rows.iter().map(|r| (r.status, r.session.updated)).collect();
        let groups = arrange(&keys);
        // Review requests and red default branches wait on the person too.
        let mut extras = Some(self.needs_extras(cx)).filter(|e| !e.is_empty());
        let mut lines: Vec<(SharedString, RailRow)> = Vec::new();
        let heading = |group: Group, n: usize| {
            let key = match group {
                Group::NeedsYou => "needs-you",
                Group::Running => "running",
            };
            (key.into(), RailRow::Group(group, n))
        };
        let has_needs_you = groups.iter().any(|(g, _)| *g == Group::NeedsYou);
        if !has_needs_you && let Some(extras) = extras.take() {
            lines.push(heading(Group::NeedsYou, extras.len()));
            lines.extend(needs_extras::rail_rows(extras));
        }
        for (group, ix) in groups {
            let extra_n = match (&extras, group) {
                (Some(e), Group::NeedsYou) => e.len(),
                _ => 0,
            };
            lines.push(heading(group, ix.len() + extra_n));
            lines.extend(ix.into_iter().map(|i| {
                let r = &rows[i];
                let id = r.session.id.clone();
                let row = RailRow::Active(r.project, r.env, id.clone(), r.status);
                (format!("session-{id}").into(), row)
            }));
            if group == Group::NeedsYou
                && let Some(extras) = extras.take()
            {
                lines.extend(needs_extras::rail_rows(extras));
            }
        }
        let lines = self.rail.motion.rows("active", lines);
        if lines.is_empty() {
            return None;
        }
        let open = self.active_session_id();
        let open_env = self
            .projects
            .get(self.active_project)
            .map(|p| (self.active_project, p.active_env));
        let mut list = div()
            .id("rail-active")
            .flex()
            .flex_col()
            .gap(crate::ui::sp(2.));
        for line in lines {
            let mut parts = Vec::new();
            match &line.row {
                RailRow::Group(group, n) => {
                    parts.push(self.render_active_heading(*group, *n).into_any_element());
                }
                RailRow::Extra(i, extra) => {
                    parts.push(self.render_needs_extra(*i, extra.clone(), cx));
                }
                RailRow::Active(pi, ei, id, status) => {
                    // A session that was deleted has nothing left to draw.
                    let env = self.projects.get(*pi).and_then(|p| p.environments.get(*ei));
                    if let Some(session) = env.and_then(|e| e.sessions.iter().find(|s| s.id == *id))
                    {
                        let row = Row {
                            project: *pi,
                            env: *ei,
                            session,
                            status: *status,
                            kid: false,
                        };
                        let current = open_env == Some((*pi, *ei)) && open.as_ref() == Some(id);
                        parts = self.render_active_family(&row, current, line.leaving, cx);
                    }
                }
                _ => {}
            }
            list = list.child(line.draw(2., parts));
        }
        if self.pick_bar_under_active() {
            list = list.children(self.render_pick_bar(cx));
        }
        Some(list.into_any_element())
    }

    /// A session's row and, while they show, those folded under it. A row
    /// `leaving` goes alone.
    fn render_active_family(
        &self,
        row: &Row,
        current: bool,
        leaving: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = &row.session.id;
        if leaving {
            return vec![self.render_active_row(row, current, 0., cx)];
        }
        let open = self.active_session_id();
        let open_env = self
            .projects
            .get(self.active_project)
            .map(|p| (self.active_project, p.active_env));
        let fold = (self.rail.motion).fold(format!("active-family-{id}"), self.family_open(id));
        let mut out = vec![self.render_active_row(row, current, fold.t, cx)];
        if fold.drawn() {
            let mut kids = Vec::new();
            for (pi, ei, session) in self.family_members(id) {
                let kid = Row {
                    project: pi,
                    env: ei,
                    session,
                    status: Shell::kid_status(session),
                    kid: true,
                };
                let current = open_env == Some((pi, ei)) && open.as_ref() == Some(&session.id);
                kids.push(self.render_active_row(&kid, current, 0., cx));
            }
            out.extend(fold.rows(2., kids));
        }
        out
    }

    /// A group's title and how many it holds.
    fn render_active_heading(&self, group: Group, n: usize) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .px(crate::ui::sp(8.))
            .pt(crate::ui::sp(6.))
            .pb(crate::ui::sp(2.))
            .ty(Type::Caption)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if group == Group::NeedsYou {
                theme::needs_you()
            } else {
                theme::text_faint()
            })
            .child(group.title().to_uppercase())
            .child(n.to_string())
    }

    /// One session's row; `turn` is how far the sessions under it are open.
    fn render_active_row(
        &self,
        row: &Row,
        current: bool,
        turn: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = &self.projects[row.project];
        let env = &project.environments[row.env];
        let s = row.session;
        let needs_you = row.status == Status::NeedsInput;
        let family = (!row.kid).then(|| self.family(&s.id)).flatten();
        let title: SharedString = if s.title.is_empty() {
            t!("session-active-untitled")
        } else {
            s.title.clone()
        };
        let (pi, ei, id) = (row.project, row.env, s.id.clone());
        let picked = self.is_picked(&env.path);
        let path = env.path.clone();
        // As the context menu's Archive: not while it works.
        let can_archive = !s.settled && s.status != Status::Working;
        let (archive_path, archive_id) = (env.path.clone(), s.id.to_string());
        // From the shell's state, not `group_hover`: that one only paints, and
        // the title needs the room the project name gives up.
        // On the open session too: a New session then takes its place.
        let under_pointer = self.rail.active_hover.as_ref() == Some(&s.id);
        let archive_shown = can_archive && under_pointer && !cx.has_active_drag();
        let hovered = s.id.clone();
        div()
            .id(SharedString::from(format!("active-{pi}-{ei}-{}", s.id)))
            .relative()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(self.sidebar.style.small_row_h()))
            .px(crate::ui::sp(8.))
            .when(row.kid, |d| d.ml(crate::ui::sp(16.)))
            .rounded(crate::ui::rad(8.))
            .cursor_pointer()
            .ty(Type::Body)
            .text_color(if current || needs_you {
                theme::content()
            } else {
                theme::text_muted()
            })
            .when(current && !picked, |d| d.bg(theme::fill_selected()))
            .when(picked, |d| {
                d.bg(theme::selection_strong()).text_color(theme::content())
            })
            .when(!current && !picked, |d| {
                d.hover(|st| st.bg(theme::fill_hover()).text_color(theme::content()))
            })
            .tooltip(ui::tip_text(format!(
                "{}/{} · {}",
                project.name,
                env.name,
                model::age(s.updated)
            )))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(14.))
                    .when(picked, |d| {
                        d.child(icon("tick02", 14.).text_color(theme::content()))
                    })
                    .when(!picked, |d| d.child(status_dot(row.status))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    // Room for the archive button, so it never covers the title.
                    .when(archive_shown, |d| d.mr(px(ui::ICON_BUTTON)))
                    .child(title),
            )
            .when(!archive_shown && family.is_none(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(88.))
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(project.name.clone()),
                )
            })
            .when(family.is_none() && self.leads(s), |d| {
                d.child(Shell::captain_mark("active", &s.id))
            })
            // An opener's row ends with its folded sessions' toggle.
            .when_some(family.filter(|_| !archive_shown), |d, f| {
                d.child(self.render_family_toggle("active", &s.id, f, turn, cx))
            })
            // On hover, the project name gives way to an archive button.
            .when(archive_shown, |d| {
                d.child(
                    div().absolute().right(crate::ui::sp(4.)).child(
                        icon_button(
                            SharedString::from(format!("active-archive-{pi}-{ei}-{}", s.id)),
                            "archive02",
                            14.,
                            t!("session-active-archive"),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.archive_from_row(&archive_path, &archive_id, window, cx);
                            },
                        )),
                    ),
                )
            })
            // The archive button comes and goes with the pointer, as the
            // row's hover background does.
            .child(super::hover::probe(
                under_pointer,
                cx.listener(move |this, over: &bool, _, cx| {
                    let row = hovered.clone();
                    if super::hover::track(&mut this.rail.active_hover, row, *over, |a, b| a == b) {
                        cx.notify();
                    }
                }),
            ))
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                // Picks its worktree for the bar's actions, as in the list below.
                let m = ev.modifiers();
                if m.secondary(cx) || m.shift {
                    this.toggle_pick(&path, cx);
                } else {
                    this.drop_pick();
                    this.open_session_at(pi, ei, id.clone(), window, cx)
                }
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_comes_first_then_what_runs() {
        use Status::*;
        let rows = [
            (Working, 10),
            (Idle, 50),
            (Error, 90),
            (NeedsInput, 20),
            (Working, 30),
            (NeedsInput, 40),
            (Idle, 70),
        ];
        assert_eq!(
            arrange(&rows),
            vec![
                // Waiting before failed, each newest first.
                (Group::NeedsYou, vec![5, 3, 2]),
                (Group::Running, vec![4, 0]),
            ]
        );
    }

    #[test]
    fn idle_sessions_are_left_to_the_project_list() {
        use Status::*;
        assert!(arrange(&[]).is_empty());
        assert!(arrange(&[(Idle, 1), (Idle, 2)]).is_empty());
        assert_eq!(
            arrange(&[(Idle, 1), (Working, 2)]),
            vec![(Group::Running, vec![1])]
        );
        assert!(!is_active(Idle));
        assert!([Working, NeedsInput, Error].into_iter().all(is_active));
    }
}
