//! Vertical writing modes. Every layout algorithm here works on a horizontal line: a box
//! whose lines run down is laid out in its line-relative space, where x runs along the line
//! and y across the lines, with the styles turned to match (`Computed::turned`). Its
//! fragments then go back to the page's directions (LogicalOffset::ConvertToPhysical).

use super::*;
use crate::style::Writing;

/// `mode`'s place for a box of `size` at (x, y) in a container of size `room`, from its
/// line-relative space to the page's. All but the result in line-relative directions.
fn to_page(mode: Writing, room: (Lu, Lu), (x, y): (Lu, Lu), size: (Lu, Lu)) -> (Lu, Lu) {
    match mode {
        Writing::Horizontal => (x, y),
        Writing::VerticalRl | Writing::SidewaysRl => (room.1 - y - size.1, x),
        Writing::VerticalLr => (y, x),
        Writing::SidewaysLr => (y, room.0 - x - size.0),
    }
}

/// The inverse of `to_page`: `room`, the place and `size` are the page's.
fn from_page(mode: Writing, room: (Lu, Lu), (x, y): (Lu, Lu), size: (Lu, Lu)) -> (Lu, Lu) {
    match mode {
        Writing::Horizontal => (x, y),
        Writing::VerticalRl | Writing::SidewaysRl => (y, room.0 - x - size.0),
        Writing::VerticalLr => (y, x),
        Writing::SidewaysLr => (room.1 - y - size.1, x),
    }
}

type Place = fn(Writing, (Lu, Lu), (Lu, Lu), (Lu, Lu)) -> (Lu, Lu);

fn turn(f: &mut Frag, mode: Writing, place: Place) {
    let room = (f.w, f.h);
    for k in &mut f.kids {
        (k.x, k.y) = place(mode, room, (k.x, k.y), (k.frag.w, k.frag.h));
        turn(&mut k.frag, mode, place);
    }
    for (_, x, y) in &mut f.oof {
        (*x, *y) = place(mode, room, (*x, *y), (Lu(0), Lu(0)));
    }
    (f.w, f.h) = (f.h, f.w);
}

impl Ctx<'_> {
    /// Whether `n`'s lines run another way than the ones it is laid out among.
    pub(super) fn turns(&self, n: usize) -> bool {
        self.tree.boxes[n].style.writing != self.mode
    }

    /// How far below the top of a box, on the page, its child at `at` starts: along the
    /// lines when they run down, the child `w` long in a box `room` long.
    pub(super) fn page_top(&self, at: (Lu, Lu), w: Lu, room: Lu) -> Lu {
        match self.mode {
            Writing::Horizontal => at.1,
            Writing::SidewaysLr => room - at.0 - w,
            _ => at.0,
        }
    }

    /// Lays out the document's root, whose lines the viewport's follow.
    pub(super) fn layout_root(&mut self, space: &Space) -> Laid {
        let root = self.tree.root;
        let own = self.tree.boxes[root].style.writing;
        if !own.vertical() {
            return self.layout(root, space);
        }
        let (w, h) = self.viewport;
        self.viewport = (h, w);
        self.mode = own;
        let mut laid = self.layout(
            root,
            &Space {
                new_fc: true,
                ..Space::block(h, Some(w))
            },
        );
        self.mode = Writing::Horizontal;
        self.viewport = (w, h);
        turn(&mut laid.frag, own, to_page);
        laid
    }

    /// `layout` for a box whose writing mode isn't its container's: an independent
    /// formatting context in its own space.
    pub(super) fn layout_turned(&mut self, n: usize, space: &Space) -> Laid {
        let m = margins(self.style(n), space.avail_w);
        let (outer, own) = (self.mode, self.tree.boxes[n].style.writing);
        let crosses = outer.vertical() != own.vertical();
        let inner = if crosses {
            let room = if own.vertical() == outer.vertical() {
                self.viewport.0
            } else {
                self.viewport.1
            };
            Space {
                avail_w: space.cb_h.unwrap_or(room),
                cb_h: Some(space.avail_w),
                fixed_w: space.fixed_h,
                fixed_h: space.fixed_w,
                shrink: true,
                new_fc: true,
                fixed_h_definite: true,
                block_indefinite: false,
                // with no height to take a share of, a percentage is automatic
                share_indefinite: space.cb_h.is_none(),
                clamp: None,
            }
        } else {
            Space {
                new_fc: true,
                clamp: None,
                ..*space
            }
        };
        let saved = (std::mem::take(&mut self.excl), self.bfc_pos, self.viewport);
        self.bfc_pos = (Lu(0), Lu(0));
        if crosses {
            self.viewport = (self.viewport.1, self.viewport.0);
        }
        self.mode = own;
        let mut f = self.layout(n, &inner).frag;
        self.mode = outer;
        (self.excl, self.bfc_pos, self.viewport) = saved;
        if own.vertical() {
            turn(&mut f, own, to_page);
        }
        for (c, ..) in &f.oof {
            // its static position is the start of the lines across the page
            if own.vertical() && !matches!(own, Writing::VerticalLr | Writing::SidewaysLr) {
                self.static_edges.insert(*c, (2, 0));
            }
        }
        if outer.vertical() {
            turn(&mut f, outer, from_page);
        }
        // its lines have no baseline for the ones around it
        (f.first_baseline, f.last_baseline, f.line_baseline) = (None, None, None);
        f.intrinsic_h = f.h;
        Laid {
            frag: f,
            top: Strut::of(m.top),
            bottom: Strut::of(m.bottom),
            through: false,
            lines: 0,
            clamped: false,
        }
    }
}
