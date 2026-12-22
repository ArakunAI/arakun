//! `clip-path` and `mask` references: ClipPathClipper and SVGMaskPainter.

use super::*;
use crate::paint2::{ClipPathOp, MaskOp};

/// The region a `<mask>` or a `<filter>` covers, in the element's user space. Without
/// attributes it is the object bounding box and 10 % more on each side.
pub(super) fn region(el: &ElementRef, units: &str, object: RF, viewport: (f32, f32)) -> RF {
    let user = el.value().attr(units) == Some("userSpaceOnUse");
    let side = |k: &str, default: f32, base: f32, size: f32| -> f32 {
        match el.value().attr(k).and_then(length) {
            Some(Len::Pct(p)) => base + p / 100. * size,
            Some(Len::Px(v)) if user => v,
            Some(Len::Px(v)) => base + v * size,
            None => base + default * size,
        }
    };
    let b = if user {
        RF {
            x: 0.,
            y: 0.,
            w: viewport.0,
            h: viewport.1,
        }
    } else {
        object
    };
    RF {
        x: side("x", -0.1, b.x, b.w),
        y: side("y", -0.1, b.y, b.h),
        w: side("width", 1.2, 0., b.w).max(0.),
        h: side("height", 1.2, 0., b.h).max(0.),
    }
}

/// The unit square mapped to `b`: `objectBoundingBox` content units.
pub(super) fn unit_box(b: &RF) -> Aff {
    Aff::translate(b.x as f64, b.y as f64).mul(&Aff::scale(b.w as f64, b.h as f64))
}

/// Twice the signed area the points of `p` go around: its sign is the path's direction.
fn turn(p: &Path) -> f32 {
    let n = p.pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p.pts[i], p.pts[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum()
}

/// One path that covers what `paths` cover together, where concatenating them does it:
/// nonzero contours that go around the same way, or shapes that don't touch.
fn joined(paths: &[(Path, RF)]) -> Option<Path> {
    let (first, rest) = paths.split_first()?;
    let apart = (0..paths.len()).all(|i| {
        paths[i + 1..].iter().all(|(_, b)| {
            let a = &paths[i].1;
            a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y
        })
    });
    let rule = first.0.fill;
    let same = rest.iter().all(|(p, _)| p.fill == rule);
    let way = turn(&first.0) >= 0.;
    let along = rule == FillRule::Winding && rest.iter().all(|(p, _)| (turn(p) >= 0.) == way);
    if !same || !(apart || along) {
        return None;
    }
    let mut out = first.0.clone();
    for (p, _) in rest {
        out.append(p);
    }
    Some(out)
}

impl<'a> Rec<'a> {
    /// The transforms above an element whose space is `ctm`.
    pub(super) fn mats(&self, ctm: &Aff) -> Vec<Matrix> {
        let mut mats = self.prefix.clone();
        mats.push(self.above.mul(ctm).to_matrix());
        mats
    }

    /// `ops` clipped to `r`, a rect in the space of `ctm`.
    pub(super) fn clip_rect(&self, ctm: &Aff, r: &RF, ops: Vec<DrawOp>) -> DrawOp {
        let rect = Rect {
            left: r.x,
            top: r.y,
            right: r.right(),
            bottom: r.bottom(),
        };
        let op = ClipPathOp {
            mats: self.mats(ctm),
            rect: Some(rect),
            path: None,
        };
        DrawOp::ClipPath(Box::new(op), ops)
    }

    /// `mask: url(#id)`: `ops` in a layer the mask's own drawing cuts (DstIn) by its
    /// luminance, or its alpha with `mask-type: alpha`, inside the mask's region.
    pub(super) fn masked(
        &self,
        mask: ElementRef<'a>,
        ctm: &Aff,
        object: Option<RF>,
        alpha: f32,
        ops: Vec<DrawOp>,
        depth: u32,
    ) -> Vec<DrawOp> {
        let (Some(object), Some(style)) = (object, self.resource_style(&mask)) else {
            return Vec::new();
        };
        let boxed = |k: &str| mask.value().attr(k) == Some("objectBoundingBox");
        // MaskClip: the region, on whole units of the element's space
        let region = region(&mask, "maskUnits", object, self.viewport.get());
        let Some(region) = region.enclosing() else {
            return Vec::new();
        };
        let space = if boxed("maskContentUnits") {
            ctm.mul(&unit_box(&object))
        } else {
            *ctm
        };
        let mut content = Vec::new();
        self.once(mask, || {
            for c in mask.children().filter_map(ElementRef::wrap) {
                self.walk(c, &style, &space, &Aff::I, &mut content, depth + 1);
            }
        });
        let bounds = self.device_rect(ctm, &region);
        let op = MaskOp {
            alpha,
            bounds,
            content: ops,
            mask_bounds: bounds,
            mask: content,
            luminance: !style.mask_alpha,
        };
        vec![self.clip_rect(ctm, &region, vec![DrawOp::Mask(Box::new(op))])]
    }

    /// `clip-path: url(#id)`: the clipPath's shapes become a ClipPathOp (anti-aliased)
    /// around the element's painting, outside its effects (ClipPathClipper::PathBasedClip);
    /// one a path can't hold (text, clipped children) cuts as a mask.
    pub(super) fn clipped(
        &self,
        s: &Style,
        ctm: &Aff,
        object: Option<RF>,
        ops: Vec<DrawOp>,
        depth: u32,
    ) -> Vec<DrawOp> {
        let Some(clip) = s
            .clip_path
            .as_deref()
            .and_then(|id| self.find_id(id))
            .filter(|e| e.value().name() == "clipPath")
        else {
            return ops;
        };
        let Some(mut host) = self.resource_style(&clip) else {
            return ops;
        };
        host.silhouette = true;
        let space = if clip.value().attr("clipPathUnits") == Some("objectBoundingBox") {
            match object {
                Some(b) if !b.is_empty() => ctm.mul(&unit_box(&b)),
                _ => return Vec::new(),
            }
        } else {
            *ctm
        };
        let own = self.own_transform(&host, &[], || None);
        // the clipPath's own clip narrows it
        let ops = if host.clip_path.is_some() {
            self.once(clip, || self.clipped(&host, &space, object, ops, depth))
                .unwrap_or_default()
        } else {
            ops
        };
        match self.clip_shapes(&clip, &host, &own) {
            // a clipPath with no shapes clips everything away
            Some(shapes) if shapes.is_empty() => Vec::new(),
            Some(shapes) => match joined(&shapes) {
                Some(path) => vec![self.clip_op(&space, &shapes, path, ops)],
                None => self.cut_by(clip, &host, &space.mul(&own), ops, depth),
            },
            None => self.cut_by(clip, &host, &space.mul(&own), ops, depth),
        }
    }

    /// UpdateClipPathClip: a clip node whose rect is the path itself when PathToRRect sees a
    /// rect (SkPath::isRect) or rrect, else the enclosing rect of the clip's bounding box,
    /// with the path on top (cc: ClipRectOp, then ClipPathOp).
    fn clip_op(&self, space: &Aff, shapes: &[(Path, RF)], path: Path, ops: Vec<DrawOp>) -> DrawOp {
        let mats = self.mats(space);
        let as_rect = path.as_rect();
        let bbox = shapes.iter().map(|s| s.1).reduce(RF::union);
        let op = ClipPathOp {
            mats,
            rect: as_rect.or_else(|| {
                bbox.and_then(|b| b.enclosing()).map(|b| Rect {
                    left: b.x,
                    top: b.y,
                    right: b.right(),
                    bottom: b.bottom(),
                })
            }),
            path: as_rect.is_none().then_some(path),
        };
        DrawOp::ClipPath(Box::new(op), ops)
    }

    /// The clipPath's shapes as paths in its content's space with their boxes, or None when
    /// one of them is not a plain shape.
    fn clip_shapes(
        &self,
        clip: &ElementRef<'a>,
        host: &Style,
        own: &Aff,
    ) -> Option<Vec<(Path, RF)>> {
        let mut out = Vec::new();
        for c in clip.children().filter_map(ElementRef::wrap) {
            let (anim, anim_tf) = self.animations(&c);
            let mut el = c;
            let mut s = self.style(&c, host, &anim);
            if s.display_none {
                continue;
            }
            let mut t = own.mul(&self.own_transform(&s, &anim_tf, || None));
            if c.value().name() == "use" {
                let Some(target) = href(&c).and_then(|id| self.find_id(id)) else {
                    continue;
                };
                let (vw, vh) = self.viewport.get();
                let at = |n: &str, b: f32| self.len_attr(&c, &anim, n, b).unwrap_or(0.) as f64;
                s = self.style(&target, &s, &HashMap::new());
                t = t
                    .mul(&Aff::translate(at("x", vw), at("y", vh)))
                    .mul(&self.own_transform(&s, &[], || None));
                el = target;
            }
            if el.value().name() == "text" || s.clip_path.is_some() {
                return None;
            }
            // LayoutSVGResourceClipper: displayed, visible shapes only
            if s.display_none || !s.visible {
                continue;
            }
            let Some(g) = self.geometry(&el, &anim) else {
                continue;
            };
            let bbox = self.fill_box(el.value().name(), &g)?.mapped(&t);
            let mut p = match g {
                Geom::Path(p) => p,
                Geom::Rect(r) => crate::paint2::rrect::rect_path(&r),
                Geom::Oval(r) => crate::paint2::rrect::oval_path(&r),
            };
            // SVGGeometryElement::ToClipPath: the shape's transform, the clip-rule
            if t != Aff::I {
                p = path::transformed(&p, &t.to_matrix());
            }
            p.fill = s.clip_rule;
            out.push((p, bbox));
        }
        Some(out)
    }

    /// A clip as a mask: the silhouettes of the clipPath's children cut `ops`.
    fn cut_by(
        &self,
        clip: ElementRef<'a>,
        host: &Style,
        space: &Aff,
        ops: Vec<DrawOp>,
        depth: u32,
    ) -> Vec<DrawOp> {
        let mut mask = Vec::new();
        self.once(clip, || {
            for c in clip.children().filter_map(ElementRef::wrap) {
                self.walk(c, host, space, &Aff::I, &mut mask, depth + 1);
            }
        });
        let bounds = ops_bounds(&ops);
        vec![DrawOp::Mask(Box::new(MaskOp {
            alpha: 1.,
            bounds,
            content: ops,
            mask_bounds: bounds,
            mask,
            luminance: false,
        }))]
    }
}
