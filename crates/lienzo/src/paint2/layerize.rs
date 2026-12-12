//! Blink's PaintArtifactCompositor::Layerizer over one effect group's paint chunks, and the
//! cc layers it makes of them (pending_layer.cc, paint_artifact_compositor.cc).
//!
//! Each chunk becomes a pending layer that tries to merge into the group's previous layers,
//! newest first (PendingLayer::CanMerge: same effect, the 10000 px² sparsity tolerance and
//! the LCD text rule, as LCDTextPreference::kStronglyPreferred at DSF 1); the search stops at
//! the first layer it might overlap, and the chunk then stays a layer of its own. A
//! subgroup with a blend mode decomposites into the previous layer only while the group
//! has at most one layer before it (DecompositeEffect); merging it forces the merge and
//! leaves the merged layer with no opaque rect and its text not known to be on an opaque
//! background, so later chunks of text on an opaque background can't join it.
//!
//! The first layer plays into the page; every other one rasters in its own space and
//! composites over it in order (`CompositedOp`), a blend mode's as its render pass.

use super::{CompositedOp, DrawOp, Style, blend::BlendMode, op_bounds, rect_area, union_rect};
use crate::raster::Rect;

/// A paint chunk of the group: its ops in paint order and its bounds (visual rects, under
/// its clips).
pub struct Chunk {
    pub ops: Vec<DrawOp>,
    pub bounds: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Emit {
    /// chunks of the group's effect
    Group,
    /// a blend-mode subgroup that could not decomposite: a render pass with the mode
    Blend(BlendMode, f32),
    /// a directly composited subgroup (backdrop filter) or one with several layers
    Raw,
}

struct Pending {
    bounds: Rect,
    opaque: Rect,
    has_text: bool,
    /// text_known_to_be_on_opaque_background
    known: bool,
    /// 0: the group's effect; others: a subgroup's
    effect: usize,
    decomposited_blend: bool,
    emit: Emit,
    ops: Vec<DrawOp>,
}

const EMPTY: Rect = Rect {
    left: 0.,
    top: 0.,
    right: 0.,
    bottom: 0.,
};

fn is_empty(r: &Rect) -> bool {
    r.right <= r.left || r.bottom <= r.top
}

fn intersect(a: &Rect, b: &Rect) -> Rect {
    let r = Rect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    if is_empty(&r) { EMPTY } else { r }
}

fn contains(a: &Rect, b: &Rect) -> bool {
    !is_empty(a) && a.left <= b.left && a.top <= b.top && a.right >= b.right && a.bottom >= b.bottom
}

/// gfx::MaximumCoveredRect: the larger of the two, or their intersection stretched across
/// both when that covers more.
fn maximum_covered(a: &Rect, b: &Rect) -> Rect {
    let (mut best, mut area) = (*a, rect_area(a));
    if rect_area(b) > area {
        (best, area) = (*b, rect_area(b));
    }
    // InclusiveIntersect: touching edges count
    let i = Rect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    if i.right >= i.left && i.bottom >= i.top && !(i.right == i.left && i.bottom == i.top) {
        let v = Rect {
            top: a.top.min(b.top),
            bottom: a.bottom.max(b.bottom),
            ..i
        };
        if rect_area(&v) > area {
            (best, area) = (v, rect_area(&v));
        }
        let h = Rect {
            left: a.left.min(b.left),
            right: a.right.max(b.right),
            ..i
        };
        if rect_area(&h) > area {
            best = h;
        }
    }
    best
}

fn enclosed(r: &Rect) -> Rect {
    let e = Rect {
        left: r.left.ceil(),
        top: r.top.ceil(),
        right: r.right.floor(),
        bottom: r.bottom.floor(),
    };
    if is_empty(&e) { EMPTY } else { e }
}

/// The chunk's rect_known_to_be_opaque and text flags as PaintChunker accumulates them:
/// opaque solid fills (DrawingDisplayItem::CalculateRectKnownToBeOpaque) grow the rect, and
/// text stays known to be on an opaque background while each text item lies inside it.
fn scan_text(ops: &[DrawOp], opaque: &mut Rect, has_text: &mut bool, known: &mut bool) {
    for op in ops {
        match op {
            DrawOp::Rect(r, p)
                if p.shader.is_none() && p.color.a >= 1. && matches!(p.style, Style::Fill) =>
            {
                *opaque = maximum_covered(opaque, &enclosed(r));
            }
            DrawOp::RRect(rr, p)
                if p.shader.is_none() && p.color.a >= 1. && matches!(p.style, Style::Fill) =>
            {
                // the largest rect inside the corners: inset 0.3 · radius
                let k = &rr.radii;
                let r = Rect {
                    left: rr.rect.left + k[0].0.max(k[3].0) * 0.3,
                    top: rr.rect.top + k[0].1.max(k[1].1) * 0.3,
                    right: rr.rect.right - k[1].0.max(k[2].0) * 0.3,
                    bottom: rr.rect.bottom - k[2].1.max(k[3].1) * 0.3,
                };
                *opaque = maximum_covered(opaque, &enclosed(&r));
            }
            DrawOp::Text(t) => {
                *has_text = true;
                if *known && let Some(b) = t.bounds() {
                    let b = Rect {
                        left: b.left as f32,
                        top: b.top as f32,
                        right: b.right as f32,
                        bottom: b.bottom as f32,
                    };
                    *known = contains(opaque, &b);
                }
            }
            DrawOp::Clip(_, o)
            | DrawOp::ClipLayer(_, o)
            | DrawOp::Transform(_, o)
            | DrawOp::Record(o)
            | DrawOp::ClipPath(_, o)
            | DrawOp::ClipOut(_, o) => scan_text(o, opaque, has_text, known),
            DrawOp::Layer(l) => scan_text(&l.ops, opaque, has_text, known),
            DrawOp::Filter(f) => scan_text(&f.content, opaque, has_text, known),
            DrawOp::Blend(b) => scan_text(&b.content, opaque, has_text, known),
            DrawOp::Mask(m) => scan_text(&m.content, opaque, has_text, known),
            _ => {}
        }
    }
}

/// What a chunk is once its clips are peeled: a blend-mode subgroup, a composited one, or
/// the group's own painting.
fn peel(ops: &[DrawOp]) -> Option<&DrawOp> {
    match ops {
        [DrawOp::Clip(_, inner)] => peel(inner),
        [op @ (DrawOp::Blend(_) | DrawOp::Backdrop(_) | DrawOp::Composited(_))] => Some(op),
        _ => None,
    }
}

/// The ops of a blend-mode subgroup's layer: its content under the same clips.
fn unblended(ops: Vec<DrawOp>) -> Vec<DrawOp> {
    ops.into_iter()
        .flat_map(|op| match op {
            DrawOp::Clip(c, inner) => vec![DrawOp::Clip(c, unblended(inner))],
            DrawOp::Blend(b) => b.content,
            op => vec![op],
        })
        .collect()
}

impl Pending {
    fn new(c: Chunk, limit: &Rect) -> Pending {
        let (mut opaque, mut has_text, mut known) = (EMPTY, false, true);
        scan_text(&c.ops, &mut opaque, &mut has_text, &mut known);
        let bounds = intersect(&c.bounds, limit);
        Pending {
            opaque: intersect(&opaque, &bounds),
            bounds,
            has_text,
            known,
            effect: 0,
            decomposited_blend: false,
            emit: Emit::Group,
            ops: c.ops,
        }
    }

    /// PendingLayer::CanMerge (same transform space, no solid color layers) and Merge.
    fn try_merge(&mut self, guest: &mut Pending) -> bool {
        if self.effect != guest.effect {
            return false;
        }
        let bounds = union_rect(&self.bounds, &guest.bounds);
        let (mut opaque, mut known) = (EMPTY, false);
        if !guest.decomposited_blend {
            if rect_area(&bounds) - (rect_area(&self.bounds) + rect_area(&guest.bounds))
                > super::MERGE_SPARSITY_AREA_TOLERANCE
            {
                return false;
            }
            opaque = maximum_covered(&self.opaque, &guest.opaque);
            known = self.known;
            if self.known != guest.known {
                if !self.known {
                    if contains(&opaque, &self.bounds) {
                        known = true;
                    }
                } else if !contains(&opaque, &guest.bounds) {
                    known = false;
                }
            }
            if !known && ((self.has_text && self.known) || (guest.has_text && guest.known)) {
                return false;
            }
        }
        // a decomposited blend mode merges unconditionally, and CanMerge leaves the merged
        // opaque rect and text flag at their defaults: empty, false
        self.bounds = bounds;
        self.opaque = opaque;
        self.known = known;
        self.has_text |= guest.has_text;
        self.ops.append(&mut guest.ops);
        true
    }
}

/// Layerizes one effect group's chunks (LayerizeGroup), whose layers may cover `limit`,
/// and returns the group's ops: the first layer's, then one CompositedOp per other layer.
pub fn layerize(chunks: Vec<Chunk>, limit: Rect) -> Vec<DrawOp> {
    let mut layers: Vec<Pending> = Vec::new();
    let mut effects = 0;
    for c in chunks {
        let mut new = match peel(&c.ops) {
            Some(DrawOp::Blend(b)) => {
                let (mode, alpha) = (b.mode, b.alpha);
                // DecompositeEffect: the dest must be one layer of the group's effect
                let decomposite = match layers.len() {
                    0 => true,
                    1 => layers[0].effect == 0,
                    _ => false,
                };
                let mut l = Pending::new(
                    Chunk {
                        ops: c.ops,
                        bounds: c.bounds,
                    },
                    &limit,
                );
                if decomposite {
                    l.decomposited_blend = true;
                } else {
                    effects += 1;
                    l.effect = effects;
                    l.emit = Emit::Blend(mode, alpha);
                    l.ops = unblended(std::mem::take(&mut l.ops));
                    layers.push(l);
                    continue;
                }
                l
            }
            Some(DrawOp::Backdrop(_) | DrawOp::Composited(_)) => {
                effects += 1;
                let mut l = Pending::new(c, &limit);
                l.effect = effects;
                l.emit = Emit::Raw;
                layers.push(l);
                continue;
            }
            _ => Pending::new(c, &limit),
        };
        let mut merged = false;
        for cand in layers.iter_mut().rev() {
            if cand.try_merge(&mut new) {
                merged = true;
                break;
            }
            let (a, b) = (&new.bounds, &cand.bounds);
            if a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom {
                break;
            }
        }
        if !merged {
            layers.push(new);
        }
    }
    if std::env::var_os("LZ_LAYERS").is_some() {
        for (i, l) in layers.iter().enumerate() {
            let b = &l.bounds;
            eprintln!(
                "layer {i}: {:?} ({}, {}) {}x{} text={} known={}",
                l.emit,
                b.left.floor(),
                b.top.floor(),
                (b.right.ceil() - b.left.floor()),
                (b.bottom.ceil() - b.top.floor()),
                l.has_text,
                l.known
            );
        }
    }
    let mut out = Vec::new();
    for (i, l) in layers.into_iter().enumerate() {
        match l.emit {
            _ if i == 0 => out.extend(l.ops),
            Emit::Raw => out.extend(l.ops),
            Emit::Group => out.push(DrawOp::Composited(Box::new(CompositedOp {
                alpha: 1.,
                mode: None,
                bounds: l.bounds,
                content: l.ops,
            }))),
            Emit::Blend(mode, alpha) => out.push(DrawOp::Composited(Box::new(CompositedOp {
                alpha,
                mode: Some(mode),
                bounds: l.bounds,
                content: l.ops,
            }))),
        }
    }
    out
}

/// The bounds of ops that have no layout box to measure (conservative).
pub fn ops_bounds(ops: &[DrawOp]) -> Option<Rect> {
    let mut acc: Option<Rect> = None;
    for op in ops {
        let b = op_bounds(op)?;
        acc = Some(acc.map_or(b, |a| union_rect(&a, &b)));
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: f32, t: f32, w: f32, h: f32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: l + w,
            bottom: t + h,
        }
    }

    #[test]
    fn maximum_covered_rect() {
        // the larger one, or the intersection stretched across both
        assert_eq!(
            maximum_covered(&r(0., 0., 10., 10.), &r(20., 0., 5., 5.)),
            r(0., 0., 10., 10.)
        );
        assert_eq!(
            maximum_covered(&r(0., 0., 10., 10.), &r(0., 10., 10., 10.)),
            r(0., 0., 10., 20.)
        );
        assert_eq!(
            maximum_covered(&r(0., 0., 10., 10.), &r(5., 0., 10., 4.)),
            r(0., 0., 10., 10.)
        );
    }

    #[test]
    fn decomposited_blend_drops_the_opaque_rect() {
        let mut home = Pending {
            bounds: r(0., 0., 100., 100.),
            opaque: r(0., 0., 100., 100.),
            has_text: true,
            known: true,
            effect: 0,
            decomposited_blend: false,
            emit: Emit::Group,
            ops: vec![],
        };
        let mut blend = Pending {
            bounds: r(0., 0., 100., 50.),
            opaque: EMPTY,
            has_text: false,
            known: true,
            effect: 0,
            decomposited_blend: true,
            emit: Emit::Group,
            ops: vec![],
        };
        assert!(home.try_merge(&mut blend));
        assert!(!home.known && is_empty(&home.opaque));
        // text on an opaque background can't join it any more
        let mut badge = Pending {
            bounds: r(10., 60., 30., 20.),
            opaque: r(10., 60., 30., 20.),
            has_text: true,
            known: true,
            effect: 0,
            decomposited_blend: false,
            emit: Emit::Group,
            ops: vec![],
        };
        assert!(!home.try_merge(&mut badge));
    }
}
