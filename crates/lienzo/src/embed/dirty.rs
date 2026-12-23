//! What changed between two layouts of a page, as regions to repaint.
//!
//! Each painted fragment gets a key (its element's identity: tag and attributes, the
//! ordinal among elements alike, and its ordinal among the element's fragments) and a
//! signature of everything its pixels depend on: its rect and transform, the paint
//! properties of its style, its glyphs or replaced content, and the effects and clips of
//! the boxes above it. Fragments whose signature changed, that appeared or went away, or
//! that moved in paint order relative to the others dirty their ink bounds, old and new.
//! A change to the box whose background covers the canvas dirties the whole page.

use std::hash::{Hash, Hasher};

use rustc_hash::{FxHashMap, FxHasher};

use super::inspect::DocMap;
use crate::layout2::FragKind;
use crate::layout2::tree::Kind;
use crate::render2::Snapshot;
use crate::style::{Computed, Position};

/// A layout reduced to what the comparison needs.
pub(super) struct Sigs {
    recs: Vec<RecSig>,
    canvas: u64,
    viewport: (i32, i32),
    scale: u32,
}

struct RecSig {
    key: (u64, u32, u32),
    sig: u64,
    /// the fragment draws pixels of its own
    paints: bool,
    /// ink bounds in page CSS px (left, top, right, bottom)
    bounds: [f32; 4],
    /// a backdrop filter: what it shows depends on what is behind it, within `bounds`
    backdrop: bool,
}

fn hf(h: &mut FxHasher, v: f32) {
    v.to_bits().hash(h);
}

struct DebugHash<'a>(&'a mut FxHasher);

impl std::fmt::Write for DebugHash<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        s.hash(self.0);
        Ok(())
    }
}

fn hd(h: &mut FxHasher, v: &impl std::fmt::Debug) {
    use std::fmt::Write;
    let _ = write!(DebugHash(h), "{v:?}");
}

/// What a fragment of a box with style `s` looks like (not where: rects come apart).
/// Text fragments depend on the font and the text's color and decorations; box
/// fragments on backgrounds, borders and shadows (and the color only for what paints
/// with `currentColor` at paint time: inline SVG and form controls).
fn paint_hash(s: &Computed, text: bool, replaced: bool) -> u64 {
    let mut h = FxHasher::default();
    let c4 = |h: &mut FxHasher, c: &crate::value::Color| {
        hf(h, c.r);
        hf(h, c.g);
        hf(h, c.b);
        hf(h, c.a);
    };
    s.visibility_hidden.hash(&mut h);
    if text {
        c4(&mut h, &s.color);
        hd(&mut h, &s.text_shadow);
        hd(&mut h, &(s.text_fill, s.text_stroke, s.stroke_first));
        s.font_family.hash(&mut h);
        hf(&mut h, s.font_size);
        s.font_weight.hash(&mut h);
        s.italic.hash(&mut h);
        hf(&mut h, s.font_stretch);
        hf(&mut h, s.letter_spacing);
        for d in s.decos.iter() {
            (d.lines, d.style).hash(&mut h);
            c4(&mut h, &d.color);
        }
        s.skip_ink.hash(&mut h);
        return h.finish();
    }
    if replaced || s.control != 0 {
        c4(&mut h, &s.color);
    }
    // a side's color shows only where it has a width (a side without a color follows
    // currentColor, which a color change moves)
    let shown = s
        .border_color
        .iter()
        .zip(&s.border_width)
        .filter(|(_, w)| **w > 0.)
        .map(|(c, _)| c);
    for c in std::iter::once(&s.background_color).chain(shown) {
        c4(&mut h, c);
    }
    for v in s.border_width.iter().chain(&s.border_radius) {
        hf(&mut h, *v);
    }
    s.border_style.hash(&mut h);
    hd(&mut h, &s.background);
    hd(&mut h, &s.box_shadow);
    if s.outline.drawn_width() > 0 {
        hd(&mut h, &s.outline);
        c4(&mut h, &s.color);
    }
    s.object_fit.hash(&mut h);
    for l in [s.object_position.0, s.object_position.1] {
        let (a, b) = match l {
            crate::value::Len::Px(v) => (0., v),
            crate::value::Len::Pct(p) => (p, 0.),
            crate::value::Len::Calc(p, v) => (p, v),
            crate::value::Len::Auto | crate::value::Len::Size(_) => (f32::NAN, f32::NAN),
        };
        hf(&mut h, a);
        hf(&mut h, b);
    }
    (s.control, s.control_checked, s.control_disabled).hash(&mut h);
    (s.appearance_none, s.resize).hash(&mut h);
    h.finish()
}

/// Whether the box applies effects or clips to what it contains (or starts a layer).
fn has_effects(s: &Computed) -> bool {
    s.opacity < 1.
        || s.filter.is_some()
        || s.clip_path.is_some()
        || s.mask.has_image()
        || s.mix_blend_mode.is_some()
        || s.backdrop_blur > 0.
        || s.isolate
        || s.transforms()
        || s.holds_3d()
        || s.backface_hidden
        || s.will_change != Default::default()
        || s.clips()
        || s.position != Position::Static
}

fn effects_hash(s: &Computed, h: &mut FxHasher) {
    hf(h, s.opacity);
    s.filter.hash(h);
    if let Some(p) = &s.clip_path {
        hd(h, p);
    }
    if s.mask.has_image() {
        hd(h, &s.mask);
    }
    s.mix_blend_mode.hash(h);
    hf(h, s.backdrop_blur);
    (s.isolate, s.overflow, s.z_index, s.z_auto).hash(h);
    hd(h, &s.position);
    s.transform.hash(h);
    s.moves.hash(h);
    s.transform_origin.hash(h);
    s.perspective.map(f32::to_bits).hash(h);
    s.perspective_origin.hash(h);
    (s.preserve_3d, s.backface_hidden, s.will_change).hash(h);
    if s.clips() {
        for v in s.border_width.iter().chain(&s.border_radius) {
            hf(h, *v);
        }
    }
}

impl Sigs {
    pub(super) fn of(snap: &Snapshot, map: &DocMap, html: &str) -> Sigs {
        let tree = &snap.tree;
        let n = tree.boxes.len();
        // each box's first record: its rect for the clips it makes
        let mut box_rec: Vec<Option<usize>> = vec![None; n];
        for (i, r) in snap.hits.iter().enumerate() {
            box_rec[r.node].get_or_insert(i);
        }
        // the effects and clips above each box (and its own), and how far filters there
        // spread its pixels; parents come before children in the box tree
        let mut ctx = vec![0u64; n];
        let mut reach = vec![0f32; n];
        for b in 0..n {
            let bx = &tree.boxes[b];
            let (pc, pr) = bx.parent.map_or((0, 0.), |p| (ctx[p], reach[p]));
            let s = &bx.style;
            if matches!(bx.kind, Kind::Element | Kind::Replaced(_)) && has_effects(s) {
                let mut h = FxHasher::default();
                pc.hash(&mut h);
                effects_hash(s, &mut h);
                if s.clips()
                    && let Some(i) = box_rec[b]
                {
                    let r = &snap.hits[i];
                    r.rect.iter().for_each(|v| hf(&mut h, *v));
                    hd(&mut h, &r.xform);
                }
                ctx[b] = h.finish();
                reach[b] = pr
                    + s.filter
                        .as_deref()
                        .map_or(0., |f| crate::filters::reach(f, s.font_size));
            } else {
                ctx[b] = pc;
                reach[b] = pr;
            }
        }
        let mut styles: FxHashMap<(*const Computed, bool), u64> = FxHashMap::default();
        let mut owner_of_box: Vec<Option<Option<u32>>> = vec![None; n];
        let mut ordinal: FxHashMap<u32, u32> = FxHashMap::default();
        let mut recs = Vec::with_capacity(snap.hits.len());
        let mut canvas = 0u64;
        for r in &snap.hits {
            let bx = &tree.boxes[r.node];
            let s = &bx.style;
            let replaced = matches!(bx.kind, Kind::Replaced(_));
            let symbol = matches!(bx.kind, Kind::Symbol(_));
            let text = r.kind == FragKind::Text;
            let ph = *styles
                .entry((std::rc::Rc::as_ptr(s), text))
                .or_insert_with(|| paint_hash(s, text, replaced || symbol));
            let owner = *owner_of_box[r.node]
                .get_or_insert_with(|| map.node_of_box(snap, r.node).map(|n| n.0));
            let ident = owner.map_or((u64::MAX, 0), |o| map.ident(o));
            let ord = ordinal.entry(owner.unwrap_or(u32::MAX)).or_insert(0);
            let key = (ident.0, ident.1, *ord);
            *ord += 1;
            if Some(r.node) == snap.canvas_box {
                let mut h = FxHasher::default();
                ph.hash(&mut h);
                ctx[r.node].hash(&mut h);
                key.hash(&mut h);
                canvas = h.finish();
                recs.push(RecSig {
                    key,
                    sig: 0,
                    paints: false,
                    bounds: [0.; 4],
                    backdrop: false,
                });
                continue;
            }
            let paints = !s.visibility_hidden
                && match r.kind {
                    // text without a color of its own can still cast a shadow or cut a
                    // background
                    FragKind::Text => r.glyphs.as_ref().is_some_and(|g| !g.is_empty()),
                    _ => {
                        replaced
                            || symbol
                            || (s.control != 0 && !s.appearance_none)
                            || s.resize
                            || s.background_color.a > 0.
                            || s.background.has_image()
                            || !s.box_shadow.is_empty()
                            || s.outline.drawn_width() > 0
                            || s.border_width.iter().any(|&w| w > 0.)
                    }
                };
            let backdrop = s.backdrop_blur > 0. && r.kind == FragKind::Box;
            if !paints && !backdrop {
                recs.push(RecSig {
                    key,
                    sig: 0,
                    paints: false,
                    bounds: [0.; 4],
                    backdrop: false,
                });
                continue;
            }
            let mut h = FxHasher::default();
            (r.kind as u8).hash(&mut h);
            ph.hash(&mut h);
            ctx[r.node].hash(&mut h);
            r.rect.iter().for_each(|v| hf(&mut h, *v));
            hd(&mut h, &r.xform);
            if let Kind::Symbol(shape) = bx.kind {
                hd(&mut h, &shape);
            }
            if let Some(g) = &r.glyphs {
                for gl in g.iter() {
                    (
                        gl.id,
                        gl.dx,
                        gl.dy,
                        gl.adv,
                        gl.face.file,
                        gl.face.weight.to_bits(),
                    )
                        .hash(&mut h);
                }
            }
            if replaced && let Some(o) = owner {
                // what the image or inline SVG shows: its source as written
                match map.src_outer(o) {
                    Some(range) => html[range].hash(&mut h),
                    None => ident.hash(&mut h),
                }
            }
            // ink: shadows and an outline around the box, a little around glyphs
            let [x, y, w, hh] = r.rect;
            let (mut l, mut t, mut rr, mut b) = (x, y, x + w, y + hh);
            let shadows = if r.kind == FragKind::Text {
                &s.text_shadow
            } else {
                &s.box_shadow
            };
            let base = if r.kind == FragKind::Text {
                2. + s.text_stroke.0
            } else {
                s.outline.reach()
            };
            l -= base;
            t -= base;
            rr += base;
            b += base;
            for sh in shadows.iter().filter(|sh| !sh.inset) {
                let e = (3. * (sh.blur * 0.5)).ceil() + sh.spread.max(0.);
                l = l.min(x - base - e + sh.x);
                t = t.min(y - base - e + sh.y);
                rr = rr.max(x + w + base + e + sh.x);
                b = b.max(y + hh + base + e + sh.y);
            }
            let pts = [(l, t), (rr, t), (l, b), (rr, b)]
                .map(|(px, py)| r.xform.map(px as f64, py as f64));
            let e = reach[r.node] + if backdrop { 3. * s.backdrop_blur } else { 0. };
            let bounds = [
                pts.iter().map(|p| p.0 as f32).fold(f32::MAX, f32::min) - e,
                pts.iter().map(|p| p.1 as f32).fold(f32::MAX, f32::min) - e,
                pts.iter().map(|p| p.0 as f32).fold(f32::MIN, f32::max) + e,
                pts.iter().map(|p| p.1 as f32).fold(f32::MIN, f32::max) + e,
            ];
            recs.push(RecSig {
                key,
                sig: h.finish(),
                paints,
                bounds,
                backdrop,
            });
        }
        Sigs {
            recs,
            canvas,
            viewport: snap.viewport,
            scale: snap.scale.to_bits(),
        }
    }
}

/// The regions (left, top, right, bottom in page CSS px) whose pixels can differ between
/// the layouts `old` and `new`; None when the whole page can.
pub(super) fn diff(old: &Sigs, new: &Sigs) -> Option<Vec<[f32; 4]>> {
    if old.viewport != new.viewport || old.scale != new.scale || old.canvas != new.canvas {
        return None;
    }
    let mut dirty: Vec<[f32; 4]> = Vec::new();
    let index: FxHashMap<(u64, u32, u32), usize> = new
        .recs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.paints || r.backdrop)
        .map(|(i, r)| (r.key, i))
        .collect();
    let mut matched = vec![false; new.recs.len()];
    // (old index, new index) of fragments that stayed the same
    let mut same: Vec<usize> = Vec::new();
    for o in old.recs.iter().filter(|r| r.paints || r.backdrop) {
        match index.get(&o.key) {
            Some(&j) => {
                matched[j] = true;
                if new.recs[j].sig == o.sig {
                    same.push(j);
                } else {
                    dirty.push(o.bounds);
                    dirty.push(new.recs[j].bounds);
                }
            }
            None => dirty.push(o.bounds),
        }
    }
    for (j, r) in new.recs.iter().enumerate() {
        if (r.paints || r.backdrop) && !matched[j] {
            dirty.push(r.bounds);
        }
    }
    // fragments that kept their look but changed places in paint order: the ones off a
    // longest increasing run of new indices
    for j in off_longest_run(&same) {
        dirty.push(new.recs[j].bounds);
    }
    // a backdrop filter shows what changed behind it
    for r in old.recs.iter().chain(&new.recs).filter(|r| r.backdrop) {
        if dirty.iter().any(|d| meets(d, &r.bounds)) {
            dirty.push(r.bounds);
        }
    }
    dirty.retain(|d| d[2] > d[0] && d[3] > d[1]);
    Some(dirty)
}

fn meets(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The values of `seq` that are not on one of its longest increasing subsequences.
fn off_longest_run(seq: &[usize]) -> Vec<usize> {
    // patience sorting with back links
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![usize::MAX; seq.len()];
    for i in 0..seq.len() {
        let pos = tails.partition_point(|&t| seq[t] < seq[i]);
        if pos > 0 {
            prev[i] = tails[pos - 1];
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }
    let mut on = vec![false; seq.len()];
    let mut k = tails.last().copied().unwrap_or(usize::MAX);
    while k != usize::MAX {
        on[k] = true;
        k = prev[k];
    }
    seq.iter()
        .zip(on)
        .filter(|(_, on)| !on)
        .map(|(&v, _)| v)
        .collect()
}

/// `rects` (page CSS px) as device pixel rects (x, y, width, height) at `scale`, with a
/// pixel of antialiasing around, clipped to the `w`×`h` page and merged where they
/// overlap.
pub(super) fn to_device(rects: &[[f32; 4]], scale: f32, w: u32, h: u32) -> Vec<[u32; 4]> {
    let mut out: Vec<[i64; 4]> = rects
        .iter()
        .map(|r| {
            let f = |v: f32| (v * scale).floor() as i64 - 1;
            let c = |v: f32| (v * scale).ceil() as i64 + 1;
            [
                f(r[0]).max(0),
                f(r[1]).max(0),
                c(r[2]).min(w as i64),
                c(r[3]).min(h as i64),
            ]
        })
        .filter(|r| r[2] > r[0] && r[3] > r[1])
        .collect();
    // merge overlapping rects until none overlap
    let mut changed = true;
    while changed {
        changed = false;
        let mut i = 0;
        while i < out.len() {
            let mut j = i + 1;
            while j < out.len() {
                let (a, b) = (out[i], out[j]);
                if a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3] {
                    out[i] = [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ];
                    out.swap_remove(j);
                    changed = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
    }
    out.into_iter()
        .map(|r| {
            [
                r[0] as u32,
                r[1] as u32,
                (r[2] - r[0]) as u32,
                (r[3] - r[1]) as u32,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_run_keeps_most_in_place() {
        assert_eq!(off_longest_run(&[0, 1, 2, 3]), Vec::<usize>::new());
        assert_eq!(off_longest_run(&[0, 3, 1, 2]), vec![3]);
        assert_eq!(off_longest_run(&[]), Vec::<usize>::new());
    }

    #[test]
    fn device_rects_merge_and_clip() {
        let r = to_device(
            &[[0., 0., 10., 10.], [5., 5., 20., 20.], [50., 50., 60., 60.]],
            2.,
            100,
            100,
        );
        assert_eq!(r, vec![[0, 0, 41, 41], [99, 99, 1, 1]]);
    }

    /// What changing `before` into `after` repaints in a 200×200 page.
    fn repainted(before: &str, after: &str) -> Vec<[u32; 4]> {
        let page = |body: &str| format!("<body style='margin:0;height:200px'>{body}");
        let mut p = crate::embed::Page::new(&page(before), &Default::default());
        p.record(200, 200, 0., 1.);
        p.edit(&page(after), 200, 200, 0., 1.).dirty
    }

    fn covered(rects: &[[u32; 4]], x: u32, y: u32) -> bool {
        rects
            .iter()
            .any(|&[l, t, w, h]| x >= l && x < l + w && y >= t && y < t + h)
    }

    #[test]
    fn a_changed_outline_repaints_as_far_as_it_reached_and_reaches() {
        let boxed =
            |css: &str| format!("<div style='margin:50px;width:20px;height:20px;{css}'></div>");
        let ringed = boxed("outline:5px solid red;outline-offset:5px");
        for (a, b) in [(ringed.clone(), boxed("")), (boxed(""), ringed)] {
            let dirty = repainted(&a, &b);
            // the line is from 40 to 80
            assert!(
                covered(&dirty, 41, 41) && covered(&dirty, 78, 78),
                "{dirty:?}"
            );
            assert!(!covered(&dirty, 150, 150), "{dirty:?}");
        }
    }

    #[test]
    fn a_changed_clip_path_repaints_what_it_covered_and_covers() {
        let boxed = |inset: &str| {
            format!(
                "<div style='width:100px;height:100px;background:red;clip-path:inset({inset})'></div>"
            )
        };
        for (a, b) in [("0", "40px"), ("40px", "0")] {
            let dirty = repainted(&boxed(a), &boxed(b));
            assert!(
                covered(&dirty, 5, 5) && covered(&dirty, 95, 95),
                "{dirty:?}"
            );
            assert!(!covered(&dirty, 150, 150), "{dirty:?}");
        }
    }

    #[test]
    fn a_list_bullet_counts_as_painting() {
        let list = |color: &str| {
            format!(
                "<ul style='margin:0;font:16px/20px sans-serif'><li style='color:{color}'></ul>"
            )
        };
        // nothing but the bullet, in the list's 40px of padding
        let dirty = repainted(&list("black"), &list("red"));
        assert!((20..40).any(|x| covered(&dirty, x, 10)), "{dirty:?}");
        assert!(!covered(&dirty, 100, 100), "{dirty:?}");
    }
}
