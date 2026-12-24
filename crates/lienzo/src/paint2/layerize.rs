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

use super::matrix::{SCALE, TRANSLATE};
use super::{
    CompositedOp, DrawOp, Style, blend::BlendMode, map_corners, op_bounds, rect_area, union_rect,
};
use crate::raster::Rect;
use crate::transform2::Affine;

/// The page's own space.
pub const FLAT: Affine = Affine {
    a: 1.,
    b: 0.,
    c: 0.,
    d: 1.,
    e: 0.,
    f: 0.,
};

/// A paint chunk of the group: its ops in paint order and its bounds (visual rects, under
/// its clips).
#[derive(Clone)]
pub struct Chunk {
    pub ops: Vec<DrawOp>,
    pub bounds: Rect,
    /// The box whose layer it is; None for the group's own painting.
    pub node: Option<usize>,
    pub space: Space,
    /// the boxes above it whose content is a group of its own though nothing blends it,
    /// from the outside in
    pub groups: Vec<usize>,
    /// its bounds without the clips outside those groups, which cut a layer in one but not
    /// where it starts
    pub loose: Option<Rect>,
    /// from the space of those groups to the page
    pub frame: Affine,
}

/// Marks where the property tree state changes in a flow, which starts another chunk: an
/// overflow clip or an `<svg>` begins or ends.
pub const CUT: DrawOp = DrawOp::Record(Vec::new());

/// The ops between the cuts of `ops`, each piece under the clips it is in.
pub fn split(ops: Vec<DrawOp>) -> Vec<Vec<DrawOp>> {
    let mut out = vec![Vec::new()];
    for op in ops {
        match op {
            DrawOp::Record(o) if o.is_empty() => out.push(Vec::new()),
            DrawOp::Clip(c, inner) => {
                for (i, part) in split(inner).into_iter().enumerate() {
                    if i > 0 {
                        out.push(Vec::new());
                    }
                    if !part.is_empty() {
                        out.last_mut().expect("one").push(DrawOp::Clip(c, part));
                    }
                }
            }
            op => out.last_mut().expect("one").push(op),
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

/// Puts the pieces `split` made back under one clip where they ended up side by side in a
/// layer: a rounded clip costs a mask per tile each time.
fn rejoin(ops: Vec<DrawOp>) -> Vec<DrawOp> {
    let mut out: Vec<DrawOp> = Vec::with_capacity(ops.len());
    for op in ops {
        match (out.last_mut(), op) {
            (Some(DrawOp::Clip(last, before)), DrawOp::Clip(c, mut inner)) if *last == c => {
                before.append(&mut inner);
            }
            (_, op) => out.push(op),
        }
    }
    for op in &mut out {
        if let DrawOp::Clip(_, inner) = op {
            *inner = rejoin(std::mem::take(inner));
        }
    }
    out
}

/// The nearest box above a chunk that the compositor moves or fades by itself
/// (NearestDirectlyCompositedAncestor); the page's by default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Space {
    pub node: Option<usize>,
    /// where a transform animation can take it: as far as the clips around it
    pub reach: Option<Rect>,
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
    /// what of `bounds` the clips outside its group leave
    shown: Rect,
    opaque: Rect,
    has_text: bool,
    /// text_known_to_be_on_opaque_background
    known: bool,
    /// 0: the group's effect; others: a subgroup's
    effect: usize,
    decomposited_blend: bool,
    frame: Affine,
    space: Space,
    emit: Emit,
    ops: Vec<DrawOp>,
    /// which chunks it is made of
    from: Vec<usize>,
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

pub(crate) fn intersect(a: &Rect, b: &Rect) -> Rect {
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
    let mut shadowed = false;
    for op in ops {
        // the shadow's clip ends the search for opaque fills in a box's decorations
        let shadowed = std::mem::replace(&mut shadowed, matches!(op, DrawOp::Shadow(_)));
        match op {
            DrawOp::Rect(..) | DrawOp::RRect(..) if shadowed => {}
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
            | DrawOp::Record(o)
            | DrawOp::ClipPath(_, o)
            | DrawOp::ClipOut(_, o) => scan_text(o, opaque, has_text, known),
            DrawOp::Transform(m, o) => {
                // a space of its own, a chunk of its own
                let (mut inside, mut over) = (EMPTY, true);
                scan_text(o, &mut inside, has_text, &mut over);
                *known &= over;
                if m.type_mask() & !(TRANSLATE | SCALE) == 0 && !is_empty(&inside) {
                    let r = map_corners(m, &inside);
                    *opaque = maximum_covered(opaque, &enclosed(&r));
                }
            }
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
        [
            op @ (DrawOp::Blend(_)
            | DrawOp::Backdrop(_)
            | DrawOp::Composited(_)
            | DrawOp::Projected(_)),
        ] => Some(op),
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
    /// `inside`: in a group of its own.
    fn new(c: Chunk, limit: &Rect, inside: bool) -> Pending {
        let (mut opaque, mut has_text, mut known) = (EMPTY, false, true);
        scan_text(&c.ops, &mut opaque, &mut has_text, &mut known);
        let shown = intersect(&c.bounds, limit);
        let bounds = c.loose.filter(|_| inside).unwrap_or(shown);
        Pending {
            shown,
            opaque: intersect(&opaque, &bounds),
            bounds,
            has_text,
            known,
            effect: 0,
            decomposited_blend: false,
            frame: if inside { c.frame } else { FLAT },
            space: c.space,
            emit: Emit::Group,
            ops: c.ops,
            from: Vec::new(),
        }
    }

    /// A scaled layer goes where its offset is as a float, a hair away from the page's own
    /// arithmetic, which is enough to round an edge the other way.
    fn settle(&mut self) {
        if self.frame == FLAT {
            return;
        }
        let off = |at: f32, scale: f64, by: f64| {
            let own = ((at as f64 - by) / scale).round();
            let exact = own * scale + by;
            (exact as f32 as f64 - exact) as f32
        };
        let m = &self.frame;
        let (x, y) = (
            off(self.bounds.left, m.a, m.e),
            off(self.bounds.top, m.d, m.f),
        );
        nudge(&mut self.ops, x, y);
    }

    /// GeometryMapper::MightOverlapForCompositing
    fn overlaps(&self, other: &Pending) -> bool {
        if self.space.node == other.space.node {
            return overlap(&self.shown, &other.shown);
        }
        let at = |l: &Pending| l.space.reach.unwrap_or(l.shown);
        overlap(&at(self), &at(other))
    }

    /// PendingLayer::CanMerge (same transform space, no solid color layers) and Merge.
    fn try_merge(&mut self, guest: &mut Pending) -> bool {
        if self.effect != guest.effect || self.space.node != guest.space.node {
            return false;
        }
        let bounds = union_rect(&self.bounds, &guest.bounds);
        // the tolerance is in the layer's own pixels
        let unit = (self.frame.a * self.frame.d).abs() as f32;
        let (mut opaque, mut known) = (EMPTY, false);
        if !guest.decomposited_blend {
            if rect_area(&bounds) - (rect_area(&self.bounds) + rect_area(&guest.bounds))
                > super::MERGE_SPARSITY_AREA_TOLERANCE * unit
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
        self.shown = union_rect(&self.shown, &guest.shown);
        self.opaque = opaque;
        self.known = known;
        self.has_text |= guest.has_text;
        self.ops.append(&mut guest.ops);
        self.from.append(&mut guest.from);
        true
    }
}

/// Moves the outermost transforms of `ops`.
fn nudge(ops: &mut [DrawOp], x: f32, y: f32) {
    for op in ops {
        match op {
            DrawOp::Transform(m, _) => (m.0[2], m.0[5]) = (m.0[2] + x, m.0[5] + y),
            DrawOp::Clip(_, inner) => nudge(inner, x, y),
            _ => {}
        }
    }
}

/// The layers of a group's chunks (LayerizeGroup), which may cover `limit`. `unknown` says
/// which chunks aren't known to be opaque whatever they paint.
fn pending(chunks: Vec<Chunk>, limit: &Rect, unknown: impl Fn(usize) -> bool) -> Vec<Pending> {
    group(chunks.into_iter().enumerate().collect(), limit, &unknown, 0)
}

/// `pending` for the chunks `depth` groups in.
fn group(
    chunks: Vec<(usize, Chunk)>,
    limit: &Rect,
    unknown: &dyn Fn(usize) -> bool,
    depth: usize,
) -> Vec<Pending> {
    let mut layers: Vec<Pending> = Vec::new();
    let mut effects = 0;
    let mut chunks = chunks.into_iter().peekable();
    while let Some((i, c)) = chunks.next() {
        if let Some(&own) = c.groups.get(depth) {
            let mut run = vec![(i, c)];
            while let Some(next) = chunks.next_if(|(_, c)| c.groups.get(depth) == Some(&own)) {
                run.push(next);
            }
            let mut inside = group(run, limit, unknown, depth + 1);
            // DecompositeEffect: only a group of one layer joins the ones before it
            if inside.len() == 1 && inside[0].emit == Emit::Group {
                let mut one = inside.remove(0);
                (one.bounds, one.frame) = (one.shown, FLAT);
                one.opaque = intersect(&one.opaque, &one.shown);
                join(&mut layers, one);
            } else {
                inside.iter_mut().for_each(|l| l.effect = usize::MAX);
                layers.append(&mut inside);
            }
            continue;
        }
        let mut new = match peel(&c.ops) {
            Some(DrawOp::Blend(b)) => {
                let (mode, alpha) = (b.mode, b.alpha);
                // DecompositeEffect: the dest must be one layer of the group's effect
                let decomposite = match layers.len() {
                    0 => true,
                    1 => layers[0].effect == 0,
                    _ => false,
                };
                let mut l = Pending::new(Chunk { ops: c.ops, ..c }, limit, depth > 0);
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
            Some(DrawOp::Backdrop(_) | DrawOp::Composited(_) | DrawOp::Projected(_)) => {
                effects += 1;
                let mut l = Pending::new(c, limit, depth > 0);
                l.effect = effects;
                l.emit = Emit::Raw;
                layers.push(l);
                continue;
            }
            _ => Pending::new(c, limit, depth > 0),
        };
        if unknown(i) {
            new.opaque = EMPTY;
        }
        new.from = vec![i];
        join(&mut layers, new);
    }
    layers
}

/// Merges a layer into the newest one it can, or leaves it over the ones it overlaps.
fn join(layers: &mut Vec<Pending>, mut new: Pending) {
    // nothing of it shows, so it is no layer
    if is_empty(&new.shown) && !layers.is_empty() {
        return;
    }
    for cand in layers.iter_mut().rev() {
        if cand.try_merge(&mut new) {
            return;
        }
        if new.overlaps(cand) {
            break;
        }
    }
    layers.push(new);
}

/// The chunks and the bounds of each layer a composited box's `chunks` make; None when some
/// are effects. `rounded` and the shadows of its decorations: as in `apart`.
pub fn partition(
    chunks: Vec<Chunk>,
    limit: Rect,
    rounded: bool,
) -> Option<Vec<(Vec<usize>, Rect)>> {
    let shadowed = matches!(chunks.first()?.ops.first(), Some(DrawOp::Shadow(_)));
    let layers = pending(chunks, &limit, |i| if i == 0 { shadowed } else { rounded });
    let plain = layers
        .iter()
        .all(|l| l.emit == Emit::Group && !l.decomposited_blend);
    plain.then(|| layers.into_iter().map(|l| (l.from, l.bounds)).collect())
}

/// Layerizes one effect group's chunks, whose layers may cover `limit`, and returns the
/// group's ops: the first layer's, then one CompositedOp per other layer.
pub fn layerize(chunks: Vec<Chunk>, limit: Rect) -> Vec<DrawOp> {
    let layers = pending(chunks, &limit, |_| false);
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
    for (i, mut l) in layers.into_iter().enumerate() {
        l.settle();
        l.ops = rejoin(l.ops);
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

/// The boxes among a composited box's `chunks` that Blink leaves in a layer of their own for
/// their transform. `rounded`: the box's overflow clip has corners, so what it cuts isn't
/// known to be opaque; `one_sided`: its back is hidden, and nothing with another transform
/// joins its layer.
pub fn apart(chunks: Vec<Chunk>, limit: Rect, rounded: bool, one_sided: bool) -> Vec<usize> {
    let mut layers: Vec<(Pending, Option<usize>)> = Vec::new();
    for (i, c) in chunks.into_iter().enumerate() {
        let turned = c.node.filter(|_| is_turned(&c.ops));
        let shadowed = matches!(c.ops.first(), Some(DrawOp::Shadow(_)));
        let mut new = Pending::new(c, &limit, false);
        if i == 0 && shadowed || i > 0 && rounded {
            new.opaque = EMPTY;
        }
        let mut merged = false;
        for (cand, alone) in layers.iter_mut().rev() {
            let apart = one_sided && turned != *alone;
            if !apart && cand.try_merge(&mut new) {
                *alone = None;
                merged = true;
                break;
            }
            if overlap(&new.bounds, &cand.bounds) {
                break;
            }
        }
        if !merged {
            layers.push((new, turned));
        }
    }
    layers.into_iter().filter_map(|l| l.1).collect()
}

fn is_turned(ops: &[DrawOp]) -> bool {
    match ops {
        [DrawOp::Clip(_, inner)] => is_turned(inner),
        [DrawOp::Transform(..)] => true,
        _ => false,
    }
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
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
    fn pieces_of_a_clip_side_by_side_share_it_again() {
        let clip =
            |l, ops| DrawOp::Clip(super::super::rrect::RRect::from_rect(r(l, 0., 9., 9.)), ops);
        // an empty record is a cut
        let mark = || DrawOp::Record(vec![CUT]);
        let ops = vec![clip(0., vec![mark(), CUT, mark()]), clip(20., vec![mark()])];
        let parts = split(ops);
        assert_eq!(parts.len(), 2, "a cut starts another chunk");
        let back = rejoin(parts.into_iter().flatten().collect());
        let sizes: Vec<usize> = back
            .iter()
            .map(|op| match op {
                DrawOp::Clip(_, inner) => inner.len(),
                _ => 0,
            })
            .collect();
        assert_eq!(sizes, [2, 1], "another clip stays apart");
    }

    #[test]
    fn decomposited_blend_drops_the_opaque_rect() {
        let mut home = Pending {
            bounds: r(0., 0., 100., 100.),
            shown: r(0., 0., 100., 100.),
            opaque: r(0., 0., 100., 100.),
            has_text: true,
            known: true,
            effect: 0,
            decomposited_blend: false,
            frame: FLAT,
            space: Space::default(),
            emit: Emit::Group,
            ops: vec![],
            from: vec![],
        };
        let mut blend = Pending {
            bounds: r(0., 0., 100., 50.),
            shown: r(0., 0., 100., 50.),
            opaque: EMPTY,
            has_text: false,
            known: true,
            effect: 0,
            decomposited_blend: true,
            frame: FLAT,
            space: Space::default(),
            emit: Emit::Group,
            ops: vec![],
            from: vec![],
        };
        assert!(home.try_merge(&mut blend));
        assert!(!home.known && is_empty(&home.opaque));
        // text on an opaque background can't join it any more
        let mut badge = Pending {
            bounds: r(10., 60., 30., 20.),
            shown: r(10., 60., 30., 20.),
            opaque: r(10., 60., 30., 20.),
            has_text: true,
            known: true,
            effect: 0,
            decomposited_blend: false,
            frame: FLAT,
            space: Space::default(),
            emit: Emit::Group,
            ops: vec![],
            from: vec![],
        };
        assert!(!home.try_merge(&mut badge));
    }
}
