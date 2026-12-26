//! Folding: what a heading holds grows open under it and closes back into
//! it, clipped, while what follows moves along.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, ContentMask, Display, Element, ElementId, FlexDirection,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Overflow, ParentElement, Pixels,
    SharedString, Style, Styled, Window, div, px,
};

use super::{BASE, ease_out, inert, reduced};

/// The folds of one view, by name. The view asks [`Folds::track`] where each
/// one is as it draws, and calls [`Folds::drawn`] once it has drawn them all.
/// A fold the last draw did not have does not move, so what changed while it
/// was out of sight is not played later. Nor does one while motion is reduced.
#[derive(Default)]
pub struct Folds {
    folds: HashMap<SharedString, Folding>,
    moving: bool,
}

struct Folding {
    open: bool,
    /// The draw in progress asked for it.
    seen: bool,
    /// How far open it was when it last turned.
    from: f32,
    since: Option<Instant>,
    /// How tall what it holds was drawn last.
    height: Rc<Cell<Option<Pixels>>>,
}

/// Where a fold is this frame.
#[derive(Clone)]
pub struct FoldAt {
    /// From 0, closed, to 1, open.
    pub t: f32,
    moving: bool,
    open: bool,
    height: Rc<Cell<Option<Pixels>>>,
}

impl Folds {
    /// Notes whether the fold `key` is open now, and returns where it is.
    pub fn track(&mut self, key: impl Into<SharedString>, open: bool) -> FoldAt {
        self.step(key.into(), open, Instant::now(), reduced())
    }

    /// Ends a draw: forgets the folds it did not have, and asks for the view's
    /// next frame while one moves.
    pub fn drawn(&mut self, window: &Window) {
        if self.end() {
            window.request_animation_frame();
        }
    }

    fn end(&mut self) -> bool {
        self.folds.retain(|_, f| std::mem::take(&mut f.seen));
        std::mem::take(&mut self.moving)
    }

    /// Forgets every fold, so the next draw shows them where they are. For a
    /// view that goes out of sight, where folds change unseen.
    pub fn forget(&mut self) {
        self.folds.clear();
        self.moving = false;
    }

    fn step(&mut self, key: SharedString, open: bool, now: Instant, reduced: bool) -> FoldAt {
        let f = self.folds.entry(key).or_insert_with(|| Folding {
            open,
            seen: true,
            from: 0.,
            since: None,
            height: Rc::default(),
        });
        f.seen = true;
        if f.open != open {
            // Turned back halfway, it goes on from there.
            f.from = f.at(now);
            f.since = Some(now);
            f.open = open;
        }
        let done = f
            .since
            .is_none_or(|since| now.saturating_duration_since(since) >= BASE);
        if done || reduced {
            f.since = None;
        }
        self.moving |= f.since.is_some();
        FoldAt {
            t: f.at(now),
            moving: f.since.is_some(),
            open,
            height: f.height.clone(),
        }
    }
}

impl Folding {
    fn at(&self, now: Instant) -> f32 {
        let to = f32::from(u8::from(self.open));
        match self.since {
            Some(since) => {
                let t = now.saturating_duration_since(since).as_secs_f32() / BASE.as_secs_f32();
                self.from + (to - self.from) * ease_out(t.min(1.))
            }
            None => to,
        }
    }
}

impl FoldAt {
    /// A fold that does not move: open or closed, as it is.
    pub fn still(open: bool) -> Self {
        Self {
            t: f32::from(u8::from(open)),
            moving: false,
            open,
            height: Rc::default(),
        }
    }

    /// Part of the way to being `open`, of what was `height` tall last.
    pub(super) fn moving_at(t: f32, open: bool, height: Rc<Cell<Option<Pixels>>>) -> Self {
        Self {
            t,
            moving: true,
            open,
            height,
        }
    }

    pub(super) fn moving(&self) -> bool {
        self.moving
    }

    /// Whether anything of what it holds shows, so it has to be drawn.
    pub fn drawn(&self) -> bool {
        self.moving || self.open
    }

    /// The `rows` it holds, for a column whose rows are `ui::sp(gap)`
    /// apart. At rest they come back as they are; while it moves, as one
    /// clipped block, out of reach of the mouse when it closes.
    pub fn rows(&self, gap: f32, rows: Vec<AnyElement>) -> Vec<AnyElement> {
        if !self.drawn() {
            return Vec::new();
        }
        if !self.moving {
            return rows;
        }
        let rows = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(gap))
            .children(rows);
        let rows = if self.open {
            rows.into_any_element()
        } else {
            inert(rows)
        };
        vec![
            Fold {
                child: div().flex_none().w_full().child(rows).into_any_element(),
                at: self.clone(),
                gap: crate::ui::sp(gap),
            }
            .into_any_element(),
        ]
    }
}

/// Draws `child` at its own height, clipped to the part of it that is open.
struct Fold {
    child: AnyElement,
    at: FoldAt,
    gap: Pixels,
}

impl Fold {
    /// How tall to be, from how tall `child` was drawn last. Before that is
    /// known, an opening fold has barely begun and a closing one is whole.
    fn height(at: &FoldAt) -> Option<Pixels> {
        match at.height.get() {
            Some(h) => Some(h * at.t),
            None => at.open.then_some(px(0.)),
        }
    }
}

impl Element for Fold {
    type RequestLayoutState = LayoutId;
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
    ) -> (LayoutId, LayoutId) {
        let child = self.child.request_layout(window, cx);
        let mut style = Style {
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            flex_shrink: 0.,
            ..Style::default()
        };
        style.overflow.y = Overflow::Hidden;
        // Closed, it leaves no gap of its own behind.
        style.margin.top = (self.gap * (self.at.t - 1.)).into();
        if let Some(h) = Self::height(&self.at) {
            style.size.height = h.into();
        }
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        // A closing one goes from the height it had, whatever is left in it.
        if self.at.open || self.at.height.get().is_none() {
            let height = window.layout_bounds(*child).size.height;
            self.at.height.set(Some(height));
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.child.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.child.paint(window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(folds: &mut Folds, open: bool, now: Instant) -> FoldAt {
        folds.step("a".into(), open, now, false)
    }

    #[test]
    fn a_fold_seen_first_does_not_move() {
        let mut folds = Folds::default();
        let now = Instant::now();
        let open = at(&mut folds, true, now);
        assert!(open.drawn() && !open.moving);
        assert_eq!(open.t, 1.);
        let closed = folds.step("b".into(), false, now, false);
        assert!(!closed.drawn());
        assert!(!folds.moving);
    }

    #[test]
    fn a_fold_that_turned_out_of_sight_does_not_move() {
        let mut folds = Folds::default();
        let now = Instant::now();
        at(&mut folds, true, now);
        folds.end();
        assert!(at(&mut folds, false, now).moving);
        folds.end();
        // A draw without it, then it is back the other way round.
        folds.end();
        assert!(!at(&mut folds, true, now).moving);
    }

    #[test]
    fn a_closing_fold_is_drawn_until_it_is_closed() {
        let mut folds = Folds::default();
        let now = Instant::now();
        at(&mut folds, true, now);
        let start = at(&mut folds, false, now);
        assert!(start.drawn() && start.t == 1.);
        let half = at(&mut folds, false, now + BASE / 2);
        assert!(half.drawn() && half.t > 0. && half.t < 0.5, "{}", half.t);
        assert!(folds.moving);
        assert!(!at(&mut folds, false, now + BASE).drawn());
    }

    #[test]
    fn a_fold_turns_back_from_where_it_is() {
        let mut folds = Folds::default();
        let now = Instant::now();
        at(&mut folds, false, now);
        at(&mut folds, true, now);
        let mid = at(&mut folds, true, now + BASE / 4).t;
        let back = at(&mut folds, false, now + BASE / 4);
        assert!((back.t - mid).abs() < 1e-5 && back.moving);
        assert!(at(&mut folds, false, now + BASE / 2).t < mid);
    }

    #[test]
    fn reduced_motion_and_forgetting_snap() {
        let mut folds = Folds::default();
        let now = Instant::now();
        at(&mut folds, false, now);
        let snapped = folds.step("a".into(), true, now, true);
        assert!(snapped.t == 1. && !snapped.moving);
        folds.forget();
        assert!(!at(&mut folds, false, now).drawn());
    }

    #[test]
    fn a_fold_knows_its_height_before_it_measured_it() {
        let mut folds = Folds::default();
        let now = Instant::now();
        at(&mut folds, false, now);
        assert_eq!(Fold::height(&at(&mut folds, true, now)), Some(px(0.)));
        let mut folds = Folds::default();
        at(&mut folds, true, now);
        let closing = at(&mut folds, false, now);
        assert_eq!(Fold::height(&closing), None);
        closing.height.set(Some(px(100.)));
        assert_eq!(Fold::height(&closing), Some(px(100.)));
    }
}
