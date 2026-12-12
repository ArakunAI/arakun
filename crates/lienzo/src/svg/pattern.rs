//! `<pattern>` paint servers as Blink and Skia paint them.
//!
//! LayoutSVGResourcePattern::BuildPatternData resolves the tile (patternUnits), the content
//! transform (viewBox, or patternContentUnits) and the pattern-space matrix
//! (patternTransform · translate(tile origin)); AsPaintRecord records the content element's
//! children under the content transform. PaintRecordPattern hands the record to a
//! PaintShader (kRasterAtScale, repeat in both directions), which software raster turns into
//! an SkPictureShader: CachedImageInfo::Make sizes an RGBA_8888 image to the tile scaled by
//! the total matrix's column lengths (SkMatrix::decomposeScale), rounded up, and draws the
//! picture into it through RectToRect(tile, image). The image is then sampled with repeat
//! tiling, bilinear (the pattern sets FilterQuality::kLow), under the local matrix scaled
//! back by 1 / tileScale. RGBA_8888 is not N32 on Linux, so the tile's solid colors blit in
//! the lowp raster pipeline and the image is sampled by the highp pipeline.

use super::*;
use crate::paint2::image::{Bitmap, Filter, ImageShader, TileMode};
use crate::paint2::shape::m44_concat;

/// SVGPatternElement::CollectPatternAttributes: the pattern's own attributes, then those of
/// each pattern it references (href) that it didn't set; the content is the first pattern in
/// the chain with an element child.
struct Attrs<'a> {
    attrs: HashMap<&'static str, String>,
    content: Option<ElementRef<'a>>,
}

const KEYS: [&str; 9] = [
    "x",
    "y",
    "width",
    "height",
    "viewBox",
    "preserveAspectRatio",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
];

/// SVGFitToViewBox: a viewBox of four numbers with non-negative size.
fn view_box(v: &str) -> Option<[f32; 4]> {
    let n = path::numbers(v);
    let [x, y, w, h] = n[..] else { return None };
    (w >= 0. && h >= 0.).then_some([x, y, w, h])
}

/// LayoutSVGResourceContainer's ObjectBoundingBoxUnitToUserUnits: a percentage resolves
/// against the dimension (FloatValueForLength), a number scales it.
fn obb_units(l: Len, dim: f32) -> f32 {
    match l {
        Len::Pct(p) => dim * p / 100.,
        Len::Px(v) => v * dim,
    }
}

/// FloatValueForLength against a viewport dimension.
fn user_units(l: Len, dim: f32) -> f32 {
    match l {
        Len::Pct(p) => dim * p / 100.,
        Len::Px(v) => v,
    }
}

impl<'a> Rec<'a> {
    fn pattern_attrs(&self, el: ElementRef<'a>) -> Attrs<'a> {
        let mut attrs: HashMap<&'static str, String> = HashMap::new();
        let mut content = None;
        let mut seen = Vec::new();
        let mut cur = Some(el);
        while let Some(e) = cur {
            seen.push(e.id());
            for k in KEYS {
                if attrs.contains_key(k) {
                    continue;
                }
                let Some(v) = e.value().attr(k) else { continue };
                if k == "viewBox" && view_box(v).is_none() {
                    continue;
                }
                attrs.insert(k, v.to_string());
            }
            if content.is_none() && e.children().any(|c| c.value().is_element()) {
                content = Some(e);
            }
            let href = e
                .value()
                .attr("href")
                .or_else(|| e.value().attr("xlink:href"))
                .and_then(|h| h.strip_prefix('#'));
            cur = href
                .and_then(|id| self.find_id(id))
                .filter(|t| t.value().name() == "pattern" && !seen.contains(&t.id()));
        }
        Attrs { attrs, content }
    }

    /// The computed style the pattern content's children inherit: the content element's
    /// own, through its ancestors from the root.
    fn resource_style(&self, el: &ElementRef<'a>) -> Option<Style> {
        let mut chain: Vec<ElementRef> = el
            .ancestors()
            .filter_map(ElementRef::wrap)
            .take_while(|a| a.id() != self.root.id())
            .collect();
        chain.reverse();
        let mut s = self.root_style.get()?.clone();
        for a in chain.iter().chain(std::iter::once(el)) {
            s = self.style(a, &s, &self.animations(a).0);
        }
        Some(s)
    }

    /// LayoutSVGResourcePattern::ApplyShader for a shape whose object bounding box is
    /// `bbox`, drawn under `mats`: the shader, or None when the pattern paints nothing.
    pub(super) fn pattern_shader(
        &self,
        el: ElementRef<'a>,
        bbox: RF,
        mats: &[Matrix],
    ) -> Option<crate::paint2::Shader> {
        // a pattern drawn inside its own tile is a cycle Blink refuses
        if self.pattern_depth >= 8 {
            return None;
        }
        let Attrs { attrs, content } = self.pattern_attrs(el);
        let content = content?;
        let unit = |k: &str| attrs.get(k).map(String::as_str);
        let obb = unit("patternUnits") != Some("userSpaceOnUse");
        if obb && bbox.is_empty() {
            return None;
        }
        // ResolveRectangle
        let len = |k: &str| attrs.get(k).and_then(|v| length(v)).unwrap_or(Len::Px(0.));
        let (x, y, w, h) = (len("x"), len("y"), len("width"), len("height"));
        let tile = if obb {
            let r = RF {
                x: obb_units(x, bbox.w),
                y: obb_units(y, bbox.h),
                w: obb_units(w, bbox.w).max(0.),
                h: obb_units(h, bbox.h).max(0.),
            };
            RF {
                x: r.x + bbox.x,
                y: r.y + bbox.y,
                ..r
            }
        } else {
            let (vw, vh) = self.viewport;
            RF {
                x: user_units(x, vw),
                y: user_units(y, vh),
                w: user_units(w, vw).max(0.),
                h: user_units(h, vh).max(0.),
            }
        };
        if tile.is_empty() {
            return None;
        }
        let content_tf = if let Some(vb) = attrs.get("viewBox").and_then(|v| view_box(v)) {
            // an empty viewBox disables the pattern
            if vb[2] == 0. || vb[3] == 0. {
                return None;
            }
            view_box_to_view(
                vb,
                unit("preserveAspectRatio").unwrap_or("xMidYMid meet"),
                (tile.w, tile.h),
            )
        } else if unit("patternContentUnits") == Some("objectBoundingBox") {
            Aff::scale(bbox.w as f64, bbox.h as f64)
        } else {
            Aff::I
        };
        let pt = attrs
            .get("patternTransform")
            .and_then(|t| parse_transform(t, false))
            .unwrap_or(Aff::I);
        pt.inverse()?;
        // the pattern space: PatternTransform · Translate(tile origin), as an SkMatrix
        let local = pt
            .mul(&Aff::translate(tile.x as f64, tile.y as f64))
            .to_matrix();

        // SkPictureShader::CachedImageInfo::Make for the total matrix (CTM · local matrix)
        // (the device scale factor heads the CTM)
        let k = crate::value::dsf();
        let mut ctm = if k == 1. {
            Matrix::translate(0., 0.)
        } else {
            Matrix::scale_translate(k, k, 0., 0.)
        };
        for m in mats {
            ctm = m44_concat(&ctm, m);
        }
        let total = Matrix::concat(&ctm, &local);
        let (tw, th) = picture_tile(&total, tile.w, tile.h)?;
        let scale = (tw as f32 / tile.w, th as f32 / tile.h);
        let to_image = Matrix::rect_to_rect(
            &Rect {
                left: 0.,
                top: 0.,
                right: tile.w,
                bottom: tile.h,
            },
            &Rect {
                left: 0.,
                top: 0.,
                right: tw as f32,
                bottom: th as f32,
            },
        );

        // the tile's record (AsPaintRecord: the content transform, then the children),
        // played into the image through RectToRect(tile, image)
        let v = &to_image.0;
        let to_image_aff = Aff([v[0] as f64, 0., 0., v[4] as f64, v[2] as f64, v[5] as f64]);
        let ids = std::cell::OnceCell::new();
        if let Some(m) = self.ids.get() {
            let _ = ids.set(m.clone());
        }
        let root_style = std::cell::OnceCell::new();
        if let Some(s) = self.root_style.get() {
            let _ = root_style.set(s.clone());
        }
        let sub = Rec {
            sheet: self.sheet,
            root: self.root,
            prefix: vec![to_image, content_tf.to_matrix()],
            prefix_aff: to_image_aff.mul(&content_tf),
            viewport: self.viewport,
            above: Aff::I,
            container_scale: self.container_scale,
            text: self.text,
            ids,
            root_style,
            pattern_depth: self.pattern_depth + 1,
            time_ms: self.time_ms,
        };
        let style = self.resource_style(&content)?;
        let mut ops = Vec::new();
        for c in content.children().filter_map(ElementRef::wrap) {
            sub.walk(c, &style, &Aff::I, &Aff::I, &mut ops, 0);
        }
        let mut bmp = Bitmap::new(tw, th);
        crate::paint2::raster_ops_rgba(&mut bmp, &ops);

        // image->makeShader(repeat, repeat, kLinear, Scale(1 / tileScale)) under the local
        // matrix, both concatenated onto the shape's matrices
        let lm = Matrix::scale_translate(1. / scale.0, 1. / scale.1, 0., 0.);
        let shader = ImageShader {
            image: std::sync::Arc::new(bmp),
            local: Matrix::concat(&local, &lm),
            tile: (TileMode::Repeat, TileMode::Repeat),
            filter: Filter::Linear,
            opaque: false,
            mats: mats.to_vec(),
        };
        Some(crate::paint2::Shader::Image(shader))
    }
}

/// CachedImageInfo::Make's tile size: the tile scaled by the matrix's rotation-invariant
/// scale (decomposeScale, or the differential area scale at the tile's center when that
/// fails), clamped to 2048² pixels, rounded up. None when empty.
fn picture_tile(total: &Matrix, w: f32, h: f32) -> Option<(i32, i32)> {
    let m = &total.0;
    // SkPoint::Length in float
    let length = |x: f32, y: f32| {
        let mag2 = x * x + y * y;
        if mag2.is_finite() {
            mag2.sqrt()
        } else {
            ((x as f64 * x as f64 + y as f64 * y as f64).sqrt()) as f32
        }
    };
    let (sx, sy) = (length(m[0], m[3]), length(m[1], m[4]));
    // SkScalarNearlyZero: |v| <= 1/4096
    let near_zero = |v: f32| v.abs() <= 1. / 4096.;
    let (sx, sy) = if !sx.is_finite() || !sy.is_finite() || near_zero(sx) || near_zero(sy) {
        // SkMatrixPriv::DifferentialAreaScale of an affine matrix: |det|
        let area = (m[0] * m[4] - m[1] * m[3]).abs();
        if !area.is_finite() || near_zero(area) {
            (1., 1.)
        } else {
            (area.sqrt(), area.sqrt())
        }
    } else {
        (sx, sy)
    };
    let (mut cw, mut ch) = (sx * w, sy * h);
    const MAX_AREA: f32 = 2048. * 2048.;
    let area = cw * ch;
    if area > MAX_AREA {
        let k = (MAX_AREA / area).sqrt();
        cw *= k;
        ch *= k;
    }
    let (tw, th) = (cw.ceil() as i32, ch.ceil() as i32);
    (tw > 0 && th > 0).then_some((tw, th))
}
