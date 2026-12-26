//! Rows of a list: a new one grows in, one that goes fades out while its gap
//! closes, and one that changes place slides there.
//!
//! The list changes at once, so clicks and keys never wait on an animation.
//! Each draw is compared with the one before, by the rows' keys. On the draw
//! that finds a change, a new row has no height yet and one that goes still
//! has all of its own, so whatever else moved between the two layouts is a row
//! in another place: that is how far it slides.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement, Pixels, SharedString, Styled, Window, div, point, px,
};

use super::fold::FoldAt;
use super::{FAST, SLOW, ease_out, reduced};

/// More rows than this coming and going at once is another list, not news
/// about this one: sessions that loaded, or the archived ones shown.
const MANY: usize = 8;

/// The lists of one view, by name, each of rows `T`. The view asks
/// [`Rows::track`] what to draw for each list as it draws, and calls
/// [`Rows::drawn`] once it has drawn them all. A list the last draw did not
/// have does not move, nor does any while motion is reduced.
pub struct Rows<T> {
    lists: HashMap<SharedString, List<T>>,
    moving: bool,
}

impl<T> Default for Rows<T> {
    fn default() -> Self {
        Self {
            lists: HashMap::new(),
            moving: false,
        }
    }
}

struct List<T> {
    /// The draw in progress asked for it.
    seen: bool,
    rows: Vec<(SharedString, T)>,
    known: HashMap<SharedString, Known>,
    gone: Vec<Gone<T>>,
}

/// What the list keeps of a row it shows.
#[derive(Clone, Default)]
struct Known {
    born: Option<Instant>,
    place: Rc<Cell<Place>>,
    height: Rc<Cell<Option<Pixels>>>,
}

/// A row on its way out, as it was drawn last.
struct Gone<T> {
    key: SharedString,
    row: T,
    known: Known,
    /// The row it follows, or none at the top of the list.
    after: Option<SharedString>,
    since: Instant,
}

/// Where a row was laid out last, and its slide from another place.
#[derive(Clone, Copy, Default)]
struct Place {
    y: Option<Pixels>,
    from: Pixels,
    since: Option<Instant>,
}

impl Place {
    /// How far from its place the row is drawn at `now`.
    fn offset(&self, now: Instant) -> Pixels {
        match self.since {
            Some(since) => self.from * (1. - ease_out(progress(since, now))),
            None => px(0.),
        }
    }

    /// The row is laid out at `y` now. With `slide`, it starts from where it
    /// was drawn last; without, it only follows the layout.
    fn move_to(&mut self, y: Pixels, slide: bool, now: Instant) -> Pixels {
        if slide && let Some(was) = self.y {
            let from = was + self.offset(now) - y;
            if from.abs() > px(0.5) {
                self.from = from;
                self.since = Some(now);
            }
        }
        if self.since.is_some_and(|since| progress(since, now) >= 1.) {
            self.since = None;
        }
        self.y = Some(y);
        self.offset(now)
    }
}

/// How far through a slide begun at `since` is, from 0 to 1.
fn progress(since: Instant, now: Instant) -> f32 {
    (now.saturating_duration_since(since).as_secs_f32() / SLOW.as_secs_f32()).min(1.)
}

/// A row to draw: one of the list, or one on its way out.
pub struct RowAt<T> {
    pub row: T,
    /// It left the list: draw it as it was, or leave it out of what
    /// [`RowAt::draw`] gets, and only its gap closes.
    pub leaving: bool,
    fold: FoldAt,
    opacity: f32,
    known: Known,
    slide: bool,
}

impl<T: Clone> Rows<T> {
    /// Notes the `rows` of `list`, in order and each by its own key, and
    /// returns what to draw, the rows on their way out among them.
    pub fn track(
        &mut self,
        list: impl Into<SharedString>,
        rows: Vec<(SharedString, T)>,
    ) -> Vec<RowAt<T>> {
        self.step(list.into(), rows, Instant::now(), reduced())
    }

    fn step(
        &mut self,
        list: SharedString,
        rows: Vec<(SharedString, T)>,
        now: Instant,
        reduced: bool,
    ) -> Vec<RowAt<T>> {
        let first = !self.lists.contains_key(&list);
        let list = self.lists.entry(list).or_insert_with(|| List {
            seen: true,
            rows: Vec::new(),
            known: HashMap::new(),
            gone: Vec::new(),
        });
        list.seen = true;
        let changed = !first && !list.rows.iter().map(|r| &r.0).eq(rows.iter().map(|r| &r.0));
        let mut slide = false;
        if first || changed || reduced {
            slide = list.change(&rows, now, first || reduced);
        }
        list.rows = rows;
        list.gone.retain(|g| progress(g.since, now) < 1.);
        let out = list.draw(slide, now);
        self.moving |= out.iter().any(|r| r.fold.moving());
        out
    }
}

impl<T> Rows<T> {
    /// Ends a draw: forgets the lists it did not have, and asks for the
    /// view's next frame while a row comes or goes. A row that slides asks for
    /// its own.
    pub fn drawn(&mut self, window: &Window) {
        if self.end() {
            window.request_animation_frame();
        }
    }

    fn end(&mut self) -> bool {
        self.lists.retain(|_, l| std::mem::take(&mut l.seen));
        std::mem::take(&mut self.moving)
    }

    /// Forgets every list, so the next draw shows them as they are.
    pub fn forget(&mut self) {
        self.lists.clear();
        self.moving = false;
    }
}

impl<T: Clone> List<T> {
    /// Takes the list from the rows it had to `rows`. Returns whether that
    /// moves; `still` when it must not.
    fn change(&mut self, rows: &[(SharedString, T)], now: Instant, still: bool) -> bool {
        let keys: HashSet<&SharedString> = rows.iter().map(|r| &r.0).collect();
        let left = self.rows.iter().filter(|r| !keys.contains(&r.0)).count();
        let came = keys
            .iter()
            .filter(|k| !self.known.contains_key(**k))
            .count();
        let still = still || left + came > MANY;
        if still {
            self.gone.clear();
            self.known.clear();
        } else {
            // A row that came back is in the list again.
            self.gone.retain(|g| !keys.contains(&g.key));
            let mut after = None;
            for (key, row) in std::mem::take(&mut self.rows) {
                if keys.contains(&key) {
                    after = Some(key);
                    continue;
                }
                // What followed it follows the row before it now.
                let mut at = None;
                for (i, g) in self.gone.iter_mut().enumerate() {
                    if g.after.as_ref() == Some(&key) {
                        g.after.clone_from(&after);
                        at.get_or_insert(i);
                    }
                }
                let gone = Gone {
                    known: self.known.remove(&key).unwrap_or_default(),
                    key,
                    row,
                    after: after.clone(),
                    since: now,
                };
                self.gone.insert(at.unwrap_or(self.gone.len()), gone);
            }
        }
        for (key, _) in rows {
            self.known.entry(key.clone()).or_insert_with(|| Known {
                born: (!still).then_some(now),
                ..Known::default()
            });
        }
        !still
    }

    fn draw(&mut self, slide: bool, now: Instant) -> Vec<RowAt<T>> {
        let mut out = Vec::with_capacity(self.rows.len() + self.gone.len());
        self.draw_gone(None, slide, now, &mut out);
        for (key, row) in &self.rows {
            let known = self.known.entry(key.clone()).or_default();
            known.born = known.born.filter(|born| progress(*born, now) < 1.);
            let (fold, opacity) = match known.born {
                Some(born) => (
                    FoldAt::moving_at(ease_out(progress(born, now)), true, known.height.clone()),
                    faded(born, now),
                ),
                None => (FoldAt::still(true), 1.),
            };
            out.push(RowAt {
                row: row.clone(),
                leaving: false,
                fold,
                opacity,
                known: known.clone(),
                slide,
            });
            self.draw_gone(Some(key), slide, now, &mut out);
        }
        out
    }

    fn draw_gone(
        &self,
        after: Option<&SharedString>,
        slide: bool,
        now: Instant,
        out: &mut Vec<RowAt<T>>,
    ) {
        for g in self.gone.iter().filter(|g| g.after.as_ref() == after) {
            let left = 1. - ease_out(progress(g.since, now));
            out.push(RowAt {
                row: g.row.clone(),
                leaving: true,
                fold: FoldAt::moving_at(left, false, g.known.height.clone()),
                opacity: 1. - faded(g.since, now),
                known: g.known.clone(),
                slide,
            });
        }
    }
}

/// How much of a fade begun at `since` is done, from 0 to 1.
fn faded(since: Instant, now: Instant) -> f32 {
    (now.saturating_duration_since(since).as_secs_f32() / FAST.as_secs_f32()).min(1.)
}

impl<T> RowAt<T> {
    /// A row that does not move.
    pub fn still(row: T) -> Self {
        Self {
            row,
            leaving: false,
            fold: FoldAt::still(true),
            opacity: 1.,
            known: Known::default(),
            slide: false,
        }
    }

    /// Draws the row as `parts`, `ui::sp(gap)` apart as the list's rows are. Without
    /// parts, a row on its way out is only its gap.
    pub fn draw(self, gap: f32, parts: Vec<AnyElement>) -> AnyElement {
        let blank = (self.leaving && parts.is_empty())
            .then(|| self.known.height.get())
            .flatten();
        let row = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(crate::ui::sp(gap))
            .children(parts)
            .children(blank.map(|h| div().flex_none().h(h)));
        let still = !self.fold.moving();
        let child = if still {
            row.into_any_element()
        } else {
            let row = row.opacity(self.opacity).into_any_element();
            let rows = self.fold.rows(0., vec![row]);
            // On the box in the list: inside it, a gap taller than what is
            // left of the row would stay open until the row is gone.
            div()
                .flex()
                .flex_col()
                .flex_none()
                .mt(crate::ui::sp(gap) * (self.fold.t - 1.))
                .children(rows)
                .into_any_element()
        };
        Placed {
            child,
            place: self.known.place,
            height: still.then_some(self.known.height),
            slide: self.slide,
        }
        .into_any_element()
    }
}

/// Draws `child` on its way to where it is laid out, and notes that place.
struct Placed {
    child: AnyElement,
    place: Rc<Cell<Place>>,
    /// Where to note how tall it is, while it is at its own height.
    height: Option<Rc<Cell<Option<Pixels>>>>,
    slide: bool,
}

impl Element for Placed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(height) = &self.height {
            height.set(Some(bounds.size.height));
        }
        // Without the scroll, which is not the row moving.
        let y = bounds.origin.y - window.element_offset().y;
        let mut place = self.place.get();
        let offset = place.move_to(y, self.slide, Instant::now());
        self.place.set(place);
        if place.since.is_some() {
            window.request_animation_frame();
        }
        window.with_element_offset(point(px(0.), offset), |window| {
            self.child.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(rows: &mut Rows<u8>, keys: &str, now: Instant) -> Vec<RowAt<u8>> {
        let list = keys
            .bytes()
            .map(|b| (SharedString::from((b as char).to_string()), b))
            .collect();
        let out = rows.step("list".into(), list, now, false);
        rows.end();
        out
    }

    /// The rows drawn, a leaving one in brackets.
    fn drawn(out: &[RowAt<u8>]) -> String {
        out.iter()
            .map(|r| match r.leaving {
                true => format!("({})", r.row as char),
                false => (r.row as char).to_string(),
            })
            .collect()
    }

    #[test]
    fn a_list_seen_first_does_not_move() {
        let mut rows = Rows::default();
        let out = step(&mut rows, "abc", Instant::now());
        assert_eq!(drawn(&out), "abc");
        assert!(out.iter().all(|r| !r.fold.moving() && !r.slide));
    }

    #[test]
    fn a_new_row_grows_in_and_the_rest_stay_whole() {
        let mut rows = Rows::default();
        let now = Instant::now();
        step(&mut rows, "ab", now);
        let out = step(&mut rows, "xab", now);
        assert_eq!((out[0].fold.t, out[0].opacity), (0., 0.));
        assert!(!out[1].fold.moving());
        // The first row of an empty list is news too.
        let mut rows = Rows::default();
        step(&mut rows, "", now);
        assert!(step(&mut rows, "a", now)[0].fold.moving());
        assert!(!step(&mut rows, "a", now + SLOW)[0].fold.moving());
    }

    #[test]
    fn a_row_leaves_from_where_it_was() {
        let mut rows = Rows::default();
        let now = Instant::now();
        step(&mut rows, "abcd", now);
        let out = step(&mut rows, "ad", now);
        assert_eq!(drawn(&out), "a(b)(c)d");
        assert_eq!((out[1].fold.t, out[1].opacity), (1., 1.));
        // The row they followed goes as well, and the order holds.
        assert_eq!(drawn(&step(&mut rows, "d", now + SLOW / 4)), "(a)(b)(c)d");
        assert_eq!(drawn(&step(&mut rows, "d", now + SLOW)), "(a)d");
        assert_eq!(drawn(&step(&mut rows, "d", now + SLOW * 2)), "d");
    }

    #[test]
    fn a_row_that_comes_back_shows_once() {
        let mut rows = Rows::default();
        let now = Instant::now();
        step(&mut rows, "ab", now);
        step(&mut rows, "a", now);
        assert_eq!(drawn(&step(&mut rows, "ab", now + SLOW / 2)), "ab");
    }

    #[test]
    fn many_rows_at_once_do_not_move() {
        let mut rows = Rows::default();
        let now = Instant::now();
        step(&mut rows, "a", now);
        let out = step(&mut rows, "abcdefghijk", now);
        assert!(out.iter().all(|r| !r.fold.moving() && !r.slide));
        assert_eq!(drawn(&step(&mut rows, "a", now)), "a");
    }

    #[test]
    fn a_list_that_was_out_of_sight_or_reduced_motion_snaps() {
        let mut rows = Rows::default();
        let now = Instant::now();
        step(&mut rows, "ab", now);
        rows.end();
        assert_eq!(drawn(&step(&mut rows, "b", now)), "b");
        let out = rows.step("list".into(), vec![("a".into(), b'a')], now, true);
        assert_eq!(drawn(&out), "a");
        assert!(!out[0].fold.moving() && !out[0].slide);
    }

    #[test]
    fn a_moved_row_slides_from_where_it_was_drawn() {
        let mut place = Place::default();
        let now = Instant::now();
        assert_eq!(place.move_to(px(0.), true, now), px(0.));
        // Laid out 58 px lower: drawn where it was, then there.
        assert_eq!(place.move_to(px(58.), true, now), px(-58.));
        let mid = place.move_to(px(58.), false, now + SLOW / 4);
        assert!(mid < px(0.) && mid > px(-58.));
        // Back up halfway: it goes on from where it is on screen.
        assert_eq!(place.move_to(px(0.), true, now + SLOW / 4), px(58.) + mid);
        assert_eq!(place.move_to(px(0.), false, now + SLOW * 2), px(0.));
        // Without a change of order it follows the layout as it is.
        assert_eq!(place.move_to(px(29.), false, now + SLOW * 2), px(0.));
    }
}
