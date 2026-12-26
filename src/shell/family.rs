//! The sidebar's side of `crate::family`: which sessions fold under the row
//! of the session that opened them, worked out on each draw, and the control
//! on that row that shows or hides them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::*;
use crate::family::{self, Member};
use crate::t;
use crate::ui::Type;

/// The sessions folded under one row, and what each asks of the person
/// (`family::attention`), in the list's order.
#[derive(Clone, Debug, Default)]
pub(super) struct Family {
    pub kids: Vec<SharedString>,
    pub attention: Vec<Status>,
}

impl Family {
    pub fn asks(&self) -> usize {
        family::asks(&self.attention)
    }
}

impl Shell {
    /// Every session as `family` reads it, as it is now.
    fn members(&self) -> Vec<Member<'_>> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .map(|s| Member {
                id: &s.id,
                opened_by: s.opened_by.as_deref(),
                status: s.status,
                shown: s.shown_status(),
                settled: s.settled,
                waited: s.waited(),
            })
            .collect()
    }

    /// Session `id`'s nest from its openers' state now. The one the last
    /// draw left may be old: a hidden window doesn't draw.
    pub(super) fn live_nest(&self, id: &str) -> Option<family::Nest> {
        if !family::on() {
            return None;
        }
        let members = self.members();
        let i = members.iter().position(|m| m.id == id)?;
        family::nest_of(&members, i)
    }

    /// Whether a question from session `id`, asked `waited` seconds ago,
    /// stays with its openers for now.
    pub(super) fn question_held(&self, id: &str, waited: u64) -> bool {
        self.live_nest(id).is_some_and(|n| {
            family::attention(Status::NeedsInput, n.answered, waited) != Status::NeedsInput
        })
    }

    /// Keeps a question its openers answer for now, and looks at it again
    /// once its grace is over.
    pub(super) fn hold_question(
        &mut self,
        env_path: &Path,
        id: &SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .rail
            .held_asks
            .insert((env_path.to_path_buf(), id.clone()))
        {
            return;
        }
        let grace = std::time::Duration::from_secs(family::ASK_GRACE + 1);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(grace).await;
            let _ = this.update_in(cx, |this, window, cx| this.release_questions(window, cx));
        })
        .detach();
    }

    /// Goes over the held questions: one whose session asks no more is
    /// dropped, and one its openers can't answer any more, or that waited
    /// out its grace, reaches the person now. Called when a turn ends or a
    /// status changes, on an archive, and when a grace is over.
    pub(super) fn release_questions(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.rail.held_asks.is_empty() {
            return;
        }
        let held: Vec<(PathBuf, SharedString)> = self.rail.held_asks.iter().cloned().collect();
        let mut released = false;
        for (env_path, id) in held {
            let asking = self
                .find_env(&env_path)
                .and_then(|e| e.sessions.get(e.session_index(&id)?))
                .filter(|s| s.status == Status::NeedsInput)
                .and_then(|s| Some((s.waited(), s.live.as_ref()?.thread.clone())));
            let Some((waited, thread)) = asking else {
                self.rail.held_asks.remove(&(env_path, id));
                continue;
            };
            if self.question_held(&id, waited) {
                continue;
            }
            self.rail.held_asks.remove(&(env_path.clone(), id.clone()));
            released = true;
            self.notify_desktop(
                &env_path,
                &id,
                &thread,
                &crate::agent::ThreadEvent::NeedsPermission,
                window,
                cx,
            );
        }
        if released {
            cx.notify();
        }
    }

    /// Sets each session's nest and the families the rows fold, from the
    /// sessions as they are now. Called on each draw: an opener's state,
    /// which decides who answers its sessions, changes all the time.
    pub(super) fn sync_families(&mut self) {
        let placed = family::place(&self.members(), family::on());
        let ids: Vec<SharedString> = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .map(|s| s.id.clone())
            .collect();
        self.rail.captains = (self.projects.iter())
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .filter(|s| !s.settled)
            .filter_map(|s| s.opened_by.clone())
            .collect();
        let mut families: HashMap<SharedString, Family> = HashMap::new();
        let mut rows: HashMap<SharedString, Option<Status>> = HashMap::new();
        for (i, p) in placed.iter().enumerate() {
            rows.insert(ids[i].clone(), p.row);
            if !p.kids.is_empty() {
                families.insert(
                    ids[i].clone(),
                    Family {
                        kids: p.kids.iter().map(|&k| ids[k].clone()).collect(),
                        attention: p.kids.iter().map(|&k| placed[k].attention).collect(),
                    },
                );
            }
        }
        let sessions = self
            .projects
            .iter_mut()
            .flat_map(|p| &mut p.environments)
            .flat_map(|e| &mut e.sessions);
        for (s, p) in sessions.zip(placed) {
            s.nest = p.nest;
        }
        self.rail.families = families;
        self.rail.rows = rows;
    }

    /// The sessions folded under session `id`'s row, if any are.
    pub(super) fn family(&self, id: &str) -> Option<&Family> {
        self.rail.families.get(id)
    }

    /// The state a session's row shows, its folded sessions' included
    /// (`family::place`); `None` for one folded under its opener's row. A
    /// session that came since the last draw shows what it asks.
    pub(super) fn row_status(&self, s: &model::Session) -> Option<Status> {
        match self.rail.rows.get(&s.id) {
            Some(row) => *row,
            None => Some(s.attention()),
        }
    }

    /// The state a folded session's row shows under its opener: what it
    /// asks of the person, and a failure, which the opener's row doesn't
    /// carry up.
    pub(super) fn kid_status(s: &model::Session) -> Status {
        match s.status {
            Status::Error => Status::Error,
            _ => s.attention(),
        }
    }

    /// Whether session `s` is a captain: it was told to lead a swarm, or it
    /// has a worker in the list.
    pub(super) fn leads(&self, s: &model::Session) -> bool {
        s.captain || self.rail.captains.contains(&s.id)
    }

    /// The helm at the end of a captain's row that has no workers folded
    /// under it. With some, the control that shows them carries it.
    pub(super) fn captain_mark(id_prefix: &str, id: &str) -> AnyElement {
        div()
            .id(SharedString::from(format!("{id_prefix}-captain-{id}")))
            .map(|d| ui::labelled(d, gpui::Role::Image, t!("swarm-captain")))
            .flex()
            .flex_none()
            .tooltip(ui::tip_text(t!("swarm-captain")))
            .child(icon("steering", 12.).text_color(theme::text_faint()))
            .into_any_element()
    }

    /// The sessions folded under `id`'s row show under it.
    pub(super) fn family_open(&self, id: &str) -> bool {
        self.rail.family_open.contains(id)
    }

    /// Each folded session of `root` that is in the list, where it is:
    /// project, environment and the session itself.
    pub(super) fn family_members(&self, root: &str) -> Vec<(usize, usize, &model::Session)> {
        let Some(f) = self.family(root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (pi, p) in self.projects.iter().enumerate() {
            for (ei, e) in p.environments.iter().enumerate() {
                for s in &e.sessions {
                    if f.kids.contains(&s.id) {
                        out.push((pi, ei, s));
                    }
                }
            }
        }
        out
    }

    /// The end of a captain's row: the helm, how many workers it has, or how
    /// many of them ask the person something, and a chevron that shows or
    /// hides them under it, turned as far as they are open.
    pub(super) fn render_family_toggle(
        &self,
        id_prefix: &str,
        root: &SharedString,
        f: &Family,
        turn: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.family_open(root);
        let asks = f.asks();
        // The count alone, like a project's, leaves the title its room; the
        // label says what it counts.
        let text: SharedString = if asks > 0 {
            t!("family-asks", count = asks)
        } else {
            f.kids.len().to_string().into()
        };
        let color = if asks > 0 {
            theme::needs_you()
        } else {
            theme::text_faint()
        };
        let label = if open {
            t!("family-hide", count = f.kids.len())
        } else {
            t!("family-show", count = f.kids.len())
        };
        let toggled = root.clone();
        div()
            .id(SharedString::from(format!("{id_prefix}-family-{root}")))
            .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
            .map(ui::focusable)
            .aria_expanded(open)
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(2.))
            .px(crate::ui::sp(4.))
            .rounded(crate::ui::rad(6.))
            .ty(Type::Caption)
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.bg(theme::fill_selected()))
            .tooltip(ui::tip_text(label))
            .child(icon("steering", 12.).text_color(color))
            .child(text)
            .child(ui::fold_arrow(turn, 12.).text_color(color))
            // action: none, shows or hides rows of the sidebar.
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.rail.family_open.remove(&toggled) {
                    this.rail.family_open.insert(toggled.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }
}
