//! Two pages side by side that take turns in one place, such as the lists
//! under a pair of tabs: the one left slides out as the other slides in.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels, SharedString,
    Styled as _, Window, div, point, px,
};

use super::{BASE, Glide, GlideAt, inert};

/// How far a page travels between its place and out of sight. Short of the
/// whole width: the fade does the rest, and nothing races past.
const TRAVEL: f32 = 24.;

/// How far out of its place a page has faded away, of the whole way. About
/// half, so one is gone as the other comes: two lists of names over each
/// other read as neither.
const FADED: f32 = 0.55;

/// Which of two pages shows, and the move between them. One position moves
/// everything drawn from it, the tabs' fill included, and a switch back
/// midway turns around from there. The first draw does not move, and
/// nothing does while motion is reduced.
#[derive(Default)]
pub struct Pages {
    glide: Glide<bool>,
    /// How far each page was scrolled when it was last the one to show.
    scrolled: Rc<[Cell<Pixels>; 2]>,
}

/// Where a [`Pages`] is this frame.
#[derive(Clone)]
pub struct PagesAt {
    /// From 0, the first page in place, to 1, the second.
    pub t: f32,
    second: bool,
    moving: bool,
    scrolled: Rc<[Cell<Pixels>; 2]>,
}

impl Pages {
    /// Notes whether the second page is picked and returns where the pages
    /// are. Redraws the view on the next frame while they move.
    pub fn track(&mut self, second: bool, window: &Window) -> PagesAt {
        let at = self.glide.track(second, place(second), 0., BASE, window);
        self.at(second, at)
    }

    fn at(&self, second: bool, at: GlideAt) -> PagesAt {
        PagesAt {
            t: at.pos,
            second,
            moving: at.moving,
            scrolled: self.scrolled.clone(),
        }
    }

    /// Forgets the page it showed, so the next draw shows the one picked in
    /// its place. For pages out of sight, where a switch is not seen.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Where `t` rests with the second page picked, or the first.
fn place(second: bool) -> f32 {
    f32::from(u8::from(second))
}

impl PagesAt {
    /// Pages that do not move.
    pub fn still(second: bool) -> Self {
        Self {
            t: place(second),
            second,
            moving: false,
            scrolled: Rc::default(),
        }
    }

    /// The opacity of a page, and how far it is to the right of its place.
    fn page_at(&self, second: bool) -> (f32, f32) {
        let away = place(second) - self.t;
        ((1. - away.abs() / FADED).max(0.), away * TRAVEL)
    }

    /// Draws the page picked and, while they move, the one left under it,
    /// out of reach of the mouse. `page` draws the second one or the first.
    pub fn draw(
        &self,
        id: impl Into<SharedString>,
        mut page: impl FnMut(bool) -> AnyElement,
    ) -> AnyElement {
        let id = id.into();
        let mut draw = |second: bool| {
            let (opacity, x) = self.page_at(second);
            let child = div()
                // A name of its own, so what is in it keeps its state from
                // rest to move, and the two pages can't mix theirs up.
                .id((id.clone(), usize::from(second)))
                .min_w_0()
                .relative()
                .left(px(x))
                .opacity(opacity)
                .child(page(second));
            Page {
                child: child.into_any_element(),
                scrolled: self.scrolled.clone(),
                second,
                leaving: second != self.second,
            }
        };
        let left = self.moving.then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .child(inert(draw(!self.second)))
        });
        div()
            .relative()
            .min_w_0()
            .children(left)
            .child(draw(self.second))
            .into_any_element()
    }
}

/// Draws `child`, one of two pages. The list around them scrolls to fit the
/// page picked at once, and the one left stays where the eye has it.
struct Page {
    child: AnyElement,
    scrolled: Rc<[Cell<Pixels>; 2]>,
    second: bool,
    leaving: bool,
}

impl Element for Page {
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
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let now = window.element_offset().y;
        let was = &self.scrolled[usize::from(self.second)];
        let by = if self.leaving {
            was.get() - now
        } else {
            was.set(now);
            px(0.)
        };
        window.with_element_offset(point(px(0.), by), |window| self.child.prepaint(window, cx));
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
    use std::time::Instant;

    fn step(pages: &mut Pages, second: bool, now: Instant, reduced: bool) -> PagesAt {
        let at = (pages.glide).step(second, place(second), 0., BASE, now, reduced);
        pages.at(second, at)
    }

    #[test]
    fn pages_move_only_after_a_switch() {
        let t = Instant::now();
        let mut pages = Pages::default();
        // The first draw, and drawing again, has the page in place.
        let at = step(&mut pages, true, t, false);
        assert_eq!((at.t, at.moving), (1., false));
        assert_eq!(at.page_at(true), (1., 0.));
        step(&mut pages, true, t + BASE, false);
        // A switch starts from there, and ends with the other in place.
        let at = step(&mut pages, false, t + BASE, false);
        assert_eq!((at.t, at.moving), (1., true));
        let at = step(&mut pages, false, t + BASE * 2, false);
        assert_eq!((at.t, at.moving), (0., false));
        assert_eq!(at.page_at(false), (1., 0.));
    }

    #[test]
    fn the_page_left_goes_the_other_way() {
        let t = Instant::now();
        let mut pages = Pages::default();
        step(&mut pages, false, t, false);
        step(&mut pages, true, t, false);
        let at = step(&mut pages, true, t + BASE / 8, false);
        let ((was, left), (now, right)) = (at.page_at(false), at.page_at(true));
        // To the second page: the first leaves to the left, and the second
        // comes from the right.
        assert!(left < 0. && right > 0., "{left} {right}");
        assert!((right - left - TRAVEL).abs() < 1e-3);
        assert!(was < 1. && now < 1., "{was} {now}");
        // Gone before it is all the way out.
        let at = step(&mut pages, true, t + BASE / 2, false);
        assert_eq!(at.page_at(false).0, 0.);
    }

    #[test]
    fn a_switch_back_turns_around_where_the_pages_are() {
        let t = Instant::now();
        let mut pages = Pages::default();
        step(&mut pages, false, t, false);
        step(&mut pages, true, t, false);
        let half = step(&mut pages, true, t + BASE / 2, false);
        let back = step(&mut pages, false, t + BASE / 2, false);
        assert!((half.t - back.t).abs() < 1e-4, "{} {}", half.t, back.t);
        assert!(back.moving && !back.second);
    }

    #[test]
    fn pages_cut_when_motion_is_reduced_or_the_switch_was_not_seen() {
        let t = Instant::now();
        let mut pages = Pages::default();
        step(&mut pages, false, t, true);
        let at = step(&mut pages, true, t, true);
        assert_eq!((at.t, at.moving), (1., false));
        pages.forget();
        let at = step(&mut pages, false, t, false);
        assert_eq!((at.t, at.moving), (0., false));
    }
}
