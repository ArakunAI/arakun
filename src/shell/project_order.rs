//! The order of the projects, which the person sets by dragging a project in
//! the sidebar or with Move up and Move down in its menu. Every place that
//! lists projects shows this one order.
//!
//! A server's projects are not saved with the rest, so `state.json` also keeps
//! `order`, every project's path in order. A server's project goes back to its
//! place when the server lists it again; one with no place goes last.

use crate::ui::Type;
use std::path::{Path, PathBuf};

use gpui::{Animation, Div, Hsla, Stateful};

use super::*;

/// A project lifted from the sidebar. It goes by its path: a server can add or
/// drop projects while it is in the air, and an index would then name another.
#[derive(Clone)]
pub(super) struct DraggedProject {
    pub(super) path: PathBuf,
    /// Where it was when lifted, only to draw the drop line on the side it
    /// moves to.
    from: usize,
    name: SharedString,
    icon: u64,
    image: Option<PathBuf>,
    logo: u32,
}

impl Render for DraggedProject {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let logo: Hsla = gpui::rgb(self.logo).into();
        // gpui puts it where the row was grabbed, so it sits where the row did.
        div()
            .max_w(px(232.))
            .h(px(32.))
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::dialog())
            .shadow_md()
            .font_sans()
            .ty(Type::Body)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::content())
            .child(ui::project_badge(
                self.image.as_deref(),
                self.icon,
                1.5,
                logo,
            ))
            .child(div().min_w_0().truncate().child(self.name.clone()))
            .with_animation(
                "project-lift",
                Animation::new(crate::ui::motion::FAST).with_easing(crate::ui::motion::ease_out),
                |el, t| el.opacity(0.55 + 0.45 * t),
            )
    }
}

impl Shell {
    /// Lets project `pi`'s row be dragged to another place, and other
    /// projects be dropped on it. Not while the sidebar is being arranged:
    /// there a drag moves the whole piece.
    pub(super) fn project_drag(
        &self,
        row: Stateful<Div>,
        pi: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(project) = self.projects.get(pi) else {
            return row;
        };
        if self.arranging() {
            return row;
        }
        let onto = project.path.clone();
        let place = self.project_place(pi).0;
        self.project_lift(row, pi, cx)
            // It takes the place of the row it is dropped on, so the line is on
            // the side it comes from: below when it moves down.
            .drag_over::<DraggedProject>(move |s, d, _, _| {
                let s = s.border_color(theme::active());
                match d.from.cmp(&place) {
                    std::cmp::Ordering::Less => s.border_b_2(),
                    std::cmp::Ordering::Greater => s.border_t_2(),
                    std::cmp::Ordering::Equal => s,
                }
            })
            .on_drop(cx.listener(move |this, d: &DraggedProject, _, cx| {
                cx.stop_propagation();
                this.lifted_project = None;
                this.place_project(&d.path, &onto, cx);
                cx.notify();
            }))
    }

    /// Lets project `pi` be lifted from `row`.
    pub(super) fn project_lift(
        &self,
        row: Stateful<Div>,
        pi: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(project) = self.projects.get(pi) else {
            return row;
        };
        if self.arranging() {
            return row;
        }
        let lifted = self.lifted_project(cx) == Some(project.path.as_path());
        let dragged = DraggedProject {
            path: project.path.clone(),
            from: self.project_place(pi).0,
            name: project.name.clone(),
            icon: project.icon,
            image: project.icon_file().map(Path::to_path_buf),
            logo: project.logo,
        };
        let shell = cx.entity().downgrade();
        row.on_drag(dragged, move |d, _, _, cx| {
            let _ = shell.update(cx, |this, cx| {
                this.lifted_project = Some(d.path.clone());
                this.menu = None;
                cx.notify();
            });
            cx.new(|_| d.clone())
        })
        .when(lifted, |d| d.opacity(0.5))
    }

    /// The project being dragged, while a drag is on.
    fn lifted_project(&self, cx: &App) -> Option<&Path> {
        self.lifted_project
            .as_deref()
            .filter(|_| cx.has_active_drag())
    }

    /// Project `pi` one place up (`by` -1) or down (1), from its menu.
    pub(super) fn nudge_project(&mut self, pi: usize, by: isize, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(path) = self.projects.get(pi).map(|p| p.path.clone()) else {
            return;
        };
        if self.nudge_in_profile(pi, by) {
            cx.notify();
            return;
        }
        if let Some(to) = pi
            .checked_add_signed(by)
            .filter(|&to| to < self.projects.len())
        {
            self.move_project(&path, to, cx);
        }
        cx.notify();
    }

    /// Puts the project at `path` at index `to`, and saves the order.
    pub(super) fn move_project(&mut self, path: &Path, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.projects.iter().position(|p| p.path == path) else {
            return;
        };
        if let Some(open) = move_to(&mut self.projects, from, to, self.active_project) {
            self.active_project = open;
            self.projects_moved(None);
            self.save(cx);
        }
    }

    /// Puts a server's projects back where `order` had them, once the server
    /// lists them. Saves nothing: the order did not change.
    pub(super) fn place_projects_by_order(&mut self) {
        let open = self.open_project_path();
        if sort_by_order(&mut self.projects, &self.project_order, |p| &p.path) {
            self.projects_moved(open);
        }
    }

    /// A project was removed: it has no place to keep.
    pub(super) fn forget_project_place(&mut self, path: &Path) {
        self.project_order.retain(|p| p != path);
    }

    /// The order to save: every project now, and those that are away (a
    /// server not connected yet) where they were.
    pub(super) fn project_order_to_save(&self) -> Vec<PathBuf> {
        let now: Vec<PathBuf> = self.projects.iter().map(|p| p.path.clone()).collect();
        merge_order(&self.project_order, &now)
    }

    fn open_project_path(&self) -> Option<PathBuf> {
        self.projects
            .get(self.active_project)
            .map(|p| p.path.clone())
    }

    /// After the projects changed places: the open one stays open, the order
    /// is noted, and what held a project's index lets go of it.
    fn projects_moved(&mut self, open: Option<PathBuf>) {
        if let Some(pi) = open.and_then(|o| self.projects.iter().position(|p| p.path == o)) {
            self.active_project = pi;
        }
        self.project_order = self.project_order_to_save();
        self.menu = None;
        self.rail.tree_hover = None;
        self.rail.flyout = Default::default();
        self.rail.keys = None;
    }
}

/// Moves the item at `from` to `to`, and says where the one at `open` is
/// then. None when nothing moved.
fn move_to<T>(items: &mut Vec<T>, from: usize, to: usize, open: usize) -> Option<usize> {
    if from == to || from >= items.len() || to >= items.len() {
        return None;
    }
    let item = items.remove(from);
    items.insert(to, item);
    Some(if open == from {
        to
    } else if from < open && open <= to {
        open - 1
    } else if to <= open && open < from {
        open + 1
    } else {
        open
    })
}

/// Sorts `items` by where `order` puts their key, keeping the others last in
/// the order they are in. True when anything moved.
fn sort_by_order<T>(items: &mut [T], order: &[PathBuf], key: impl Fn(&T) -> &Path) -> bool {
    let place = |t: &T| order.iter().position(|p| p == key(t)).unwrap_or(usize::MAX);
    if items.is_sorted_by_key(place) {
        return false;
    }
    items.sort_by_key(place);
    true
}

/// `now` with the paths of `old` it lacks put back after the path they
/// followed in `old`, so a project that is away keeps its place.
fn merge_order(old: &[PathBuf], now: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = now.to_vec();
    for (i, path) in old.iter().enumerate() {
        if out.contains(path) {
            continue;
        }
        let at = old[..i]
            .iter()
            .rev()
            .find_map(|before| out.iter().position(|p| p == before))
            .map_or(0, |b| b + 1);
        out.insert(at, path.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_open_project_stays_open_wherever_a_move_puts_it() {
        let moved = |from, to, open| {
            let mut items = vec!['a', 'b', 'c', 'd'];
            let at = move_to(&mut items, from, to, open);
            (items.into_iter().collect::<String>(), at)
        };
        // The open one itself moves down, then up.
        assert_eq!(moved(0, 2, 0), ("bcad".into(), Some(2)));
        assert_eq!(moved(3, 1, 3), ("adbc".into(), Some(1)));
        // Another moves past the open one, either way.
        assert_eq!(moved(0, 3, 2), ("bcda".into(), Some(1)));
        assert_eq!(moved(3, 0, 1), ("dabc".into(), Some(2)));
        // Moves that don't pass it leave it where it is.
        assert_eq!(moved(2, 3, 0), ("abdc".into(), Some(0)));
        // Nowhere to go: nothing moves.
        assert_eq!(moved(1, 1, 0), ("abcd".into(), None));
        assert_eq!(moved(1, 4, 0), ("abcd".into(), None));
    }

    #[test]
    fn projects_take_their_saved_places_and_new_ones_go_last() {
        let order = paths(&["b", "srv", "a"]);
        // `srv` came from a server after the local ones; `new` has no place.
        let mut items = paths(&["a", "b", "new", "srv"]);
        assert!(sort_by_order(&mut items, &order, |p| p));
        assert_eq!(items, paths(&["b", "srv", "a", "new"]));
        // Already in place: nothing moves.
        assert!(!sort_by_order(&mut items, &order, |p| p));
    }

    #[test]
    fn a_project_that_is_away_keeps_its_place() {
        let old = paths(&["a", "srv1", "srv2", "b", "c"]);
        // The server is not connected, and `b` was dragged before `a`.
        let now = paths(&["b", "a", "c"]);
        assert_eq!(
            merge_order(&old, &now),
            paths(&["b", "a", "srv1", "srv2", "c"])
        );
        // Away at the start, it stays first.
        assert_eq!(
            merge_order(&paths(&["srv", "a"]), &paths(&["a"])),
            paths(&["srv", "a"])
        );
        // Nothing saved yet: the order now.
        assert_eq!(merge_order(&[], &now), now);
    }
}
