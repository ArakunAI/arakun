//! Dragging the selected element of the entered frame: in the flow, it drops among the
//! children of the container under the pointer, at the line `Page::slot_at` draws, and
//! the drop moves its source there (`Page::move_node`). A positioned element (absolute or
//! fixed) moves instead: the drop sets its `left` and `top`. Drops HTML doesn't allow
//! (a block into a paragraph, a list item out of a list) find no container.

use gpui::{Context, Point};
use lienzo::embed::{NodeRef, Slot};

use super::CanvasView;
use super::elements::Cmd;
use crate::canvas::{element, props};

/// Screen pixels the pointer moves before a press on an element becomes a drag.
const SLOP: f32 = 3.;

pub(super) struct Drag {
    node: NodeRef,
    path: Vec<u32>,
    /// Where the press was, in stage pixels.
    start: Point<f32>,
    moved: bool,
    /// A positioned element: its `left` and `top` in CSS px.
    positioned: Option<(f32, f32)>,
    /// How far the pointer has gone, in the frame's CSS px.
    delta: (f32, f32),
    /// Where an element in the flow would drop.
    target: Option<(NodeRef, Slot)>,
}

/// A length in CSS px from a computed value (`auto` and the like are 0).
fn px_of(v: &str) -> f32 {
    v.trim().trim_end_matches("px").parse().unwrap_or(0.)
}

impl CanvasView {
    /// A press on the selected element may become a drag of it.
    pub(super) fn start_element_drag(&mut self, at: Point<f32>) {
        let (Some(id), Some(n), Some(path)) = (
            self.elements.frame.clone(),
            self.elements.node,
            self.elements.path.clone(),
        ) else {
            return;
        };
        if self.remote.is_none() {
            return;
        }
        let Some(page) = self.element_page(&id) else {
            return;
        };
        let position = page.computed_value(n, "position").unwrap_or_default();
        let positioned = matches!(position.as_str(), "absolute" | "fixed").then(|| {
            let b = page.boxes(n).map(|b| b.border.bounds()).unwrap_or_default();
            let margin = props::sides(&page.computed_value(n, "margin").unwrap_or_default());
            // the containing block: the nearest positioned ancestor, else the viewport
            let mut cb = page.parent(n);
            while let Some(c) = cb {
                let p = page.computed_value(c, "position").unwrap_or_default();
                if position == "fixed" || p != "static" {
                    break;
                }
                cb = page.parent(c);
            }
            let origin = cb
                .filter(|_| position != "fixed")
                .and_then(|c| page.boxes(c))
                .map_or([0.; 4], |b| b.padding.bounds());
            (
                b[0] - px_of(&margin[3]) - origin[0],
                b[1] - px_of(&margin[0]) - origin[1],
            )
        });
        self.elements.drag = Some(Drag {
            node: n,
            path,
            start: at,
            moved: false,
            positioned,
            delta: (0., 0.),
            target: None,
        });
    }

    /// The pointer moved to `at` (stage pixels) while dragging an element.
    pub(super) fn element_drag_to(&mut self, at: Point<f32>) {
        let zoom = self.camera.get().zoom;
        let point = self.entered_index().and_then(|i| self.in_frame(i, at));
        let id = self.elements.frame.clone().unwrap_or_default();
        let Some(d) = self.elements.drag.as_mut() else {
            return;
        };
        let (dx, dy) = (at.x - d.start.x, at.y - d.start.y);
        if !d.moved && dx.hypot(dy) < SLOP {
            return;
        }
        d.moved = true;
        d.delta = ((dx / zoom).round(), (dy / zoom).round());
        if d.positioned.is_some() {
            return;
        }
        let (node, Some((x, y))) = (d.node, point) else {
            return;
        };
        let target = self.element_page(&id).and_then(|page| {
            let parent = element::drop_parent(page, node, x, y)?;
            Some((parent, page.slot_at(parent, x, y)?))
        });
        if let Some(d) = self.elements.drag.as_mut() {
            d.target = target;
        }
    }

    /// The press ended: a drag becomes an edit.
    pub(super) fn element_release(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.elements.drag.take() else {
            return;
        };
        if !d.moved {
            return;
        }
        if let Some((left, top)) = d.positioned {
            if d.delta == (0., 0.) {
                return;
            }
            let decls = vec![
                ("left", format!("{}px", props::num(left + d.delta.0))),
                ("top", format!("{}px", props::num(top + d.delta.1))),
            ];
            self.element_edit_at(d.path, Cmd::Styles(decls), cx);
            return;
        }
        let Some((parent, slot)) = d.target else {
            return;
        };
        let id = self.elements.frame.clone().unwrap_or_default();
        let Some(parent) = self.element_page(&id).map(|p| p.path(parent)) else {
            return;
        };
        self.element_edit_at(
            d.path,
            Cmd::Move {
                parent,
                index: slot.index,
            },
            cx,
        );
    }

    /// What a drag shows: the line where it would drop, and how far a positioned
    /// element has moved.
    pub(super) fn drag_marks(&self) -> (Option<[f32; 4]>, (f32, f32)) {
        match &self.elements.drag {
            Some(d) if d.moved => match d.positioned {
                Some(_) => (None, d.delta),
                None => (d.target.map(|(_, s)| s.line), (0., 0.)),
            },
            _ => (None, (0., 0.)),
        }
    }
}
