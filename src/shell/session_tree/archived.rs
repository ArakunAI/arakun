//! The archived sessions at the end of the sidebar's list: the line that shows
//! or hides them, their rows in the Profiles layout, and removing them.

use std::path::PathBuf;

use gpui::{AnyElement, App, Context, SharedString, div, prelude::*};

use super::{Row, Shell};
use crate::model::{Session, Status};
use crate::t;
use crate::tab_layout::TabLayout;
use crate::theme;
use crate::ui::{self, Type, Typography as _};

/// How many rows show before "Show more": they can be hundreds.
const SHOWN: usize = 20;

/// Whether removing every archived session takes `s`: not one whose agent
/// works or waits for an answer.
fn goes(s: &Session) -> bool {
    s.settled && !matches!(s.status, Status::Working | Status::NeedsInput)
}

impl Shell {
    /// The projects whose archived sessions the line counts. Those of Chats
    /// count in the Chats tab, where they show.
    fn archived_projects(&self) -> Vec<usize> {
        let chats = self.chats_apart();
        (0..self.projects.len())
            .filter(|&pi| chats != Some(pi) && self.in_shown_profile(pi))
            .collect()
    }

    /// In a profile, the archived sessions listed under their line, the last
    /// used first, and how many more there are. A folded project keeps its
    /// sessions out of sight, so there they are not among the project's.
    /// One on screen has its row in the project.
    pub(super) fn archived_rows(&self, cx: &App) -> (Vec<Row>, usize) {
        if !self.show_settled || !self.profiles_on() || self.index_shown() {
            return (Vec::new(), 0);
        }
        let on_screen = self.ids_on_screen();
        let mut rows: Vec<Row> = self
            .archived_projects()
            .into_iter()
            .flat_map(|pi| self.tree_rows(pi, cx))
            .filter(|r| r.settled && !on_screen.contains(&r.id))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.updated));
        let more = if self.rail.archived_all {
            0
        } else {
            rows.len().saturating_sub(SHOWN)
        };
        rows.truncate(rows.len() - more);
        (rows, more)
    }

    /// (environment, id) of the archived sessions Remove all takes. A
    /// server's stay: it keeps its own list.
    fn removable_archived(&self) -> Vec<(PathBuf, String)> {
        self.archived_projects()
            .into_iter()
            .flat_map(|pi| &self.projects[pi].environments)
            .filter(|e| e.remote.is_none())
            .flat_map(|e| e.sessions.iter().map(move |s| (e, s)))
            .filter(|(_, s)| goes(s))
            .map(|(e, s)| (e.path.clone(), s.id.to_string()))
            .collect()
    }

    /// The same, of the picked sessions.
    pub(super) fn picked_archived(&self) -> Vec<(PathBuf, String)> {
        self.tree_picked()
            .into_iter()
            .filter_map(|(pi, ei, id)| {
                let env = &self.projects[pi].environments[ei];
                let s = env.sessions.get(env.session_index(&id)?)?;
                (env.remote.is_none() && goes(s)).then(|| (env.path.clone(), id.to_string()))
            })
            .collect()
    }

    /// The "N archived" line and what it opens. All projects has none: its
    /// sessions are inside its entries.
    pub(super) fn render_archived(
        &self,
        layout: &TabLayout,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let n = self
            .archived_projects()
            .into_iter()
            .flat_map(|pi| &self.projects[pi].environments)
            .flat_map(|e| &e.sessions)
            .filter(|s| s.settled)
            .count();
        if n == 0 || self.index_shown() {
            return Vec::new();
        }
        let toggle =
            crate::shell::panel::archived_toggle("tree-archived", n, "", self.show_settled)
                .flex_1()
                // action: none, shows or hides rows in this list.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_settled = !this.show_settled;
                    this.rail.archived_all = false;
                    this.drop_pick();
                    cx.notify();
                }));
        // With some of them picked it takes only those: the bar that acts on
        // the pick is under the whole list, out of sight.
        let picked = self.picked_archived();
        let (removable, label) = if !self.show_settled {
            (Vec::new(), SharedString::default())
        } else if picked.is_empty() {
            (self.removable_archived(), t!("panel-archived-remove-all"))
        } else {
            let label = t!("panel-archived-remove-picked", count = picked.len());
            (picked, label)
        };
        let line = div()
            .flex()
            .items_center()
            .child(toggle)
            .when(!removable.is_empty(), |d| {
                d.child(
                    text_button("tree-archived-remove", label)
                        .flex_none()
                        // action: none, asks first about the sessions listed here.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_remove_archived(removable.clone(), window, cx)
                        })),
                )
            });
        let mut out = vec![line.into_any_element()];
        let (rows, more) = self.archived_rows(cx);
        let open_id = self.active_session_id();
        for row in rows {
            let selected = open_id.as_ref() == Some(&row.id);
            out.extend(self.render_tree_row(row, selected, false, layout, cx));
        }
        if more > 0 {
            out.push(
                text_button("tree-archived-more", t!("profiles-more", count = more))
                    .pl(crate::ui::sp(super::profiles::SESSION_INDENT))
                    // action: none, shows the rest of this list.
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail.archived_all = true;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}

fn text_button(id: &'static str, label: SharedString) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
        .map(ui::focusable)
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(6.))
        .rounded(crate::ui::rad(8.))
        .cursor_pointer()
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .hover(|s| s.bg(theme::fill_hover()).text_color(theme::content()))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentKind;

    #[test]
    fn remove_all_leaves_sessions_in_use_or_not_archived() {
        let mut s = Session::new("a".into(), "t".into(), AgentKind::Claude);
        assert!(!goes(&s));
        s.settled = true;
        assert!(goes(&s));
        for busy in [Status::Working, Status::NeedsInput] {
            s.status = busy;
            assert!(!goes(&s), "{busy:?}");
        }
    }
}
