//! Paint servers: what `fill` and `stroke` paint with.

use std::sync::Arc;

use super::*;
use crate::paint2::gradient::{Shader, Spread};

/// A resolved paint: a color or a paint server element.
pub(super) enum Server<'a> {
    Color(Rgba),
    Gradient(ElementRef<'a>),
    Pattern(ElementRef<'a>),
}

/// The id a `href` or `xlink:href` names in the document.
pub(super) fn href<'a>(el: &ElementRef<'a>) -> Option<&'a str> {
    let v = el.value();
    // the HTML parser files xlink:href under the XLink namespace as `href`
    v.attr("href")
        .or_else(|| v.attrs().find(|(k, _)| *k == "href").map(|a| a.1))?
        .trim()
        .strip_prefix('#')
}

/// The stops of a gradient: offsets clamped to [0, 1] and kept monotonic
/// (SVGGradientElement::BuildStops), colors, and their float alphas.
type Stops = (Vec<f32>, Vec<crate::paint2::Color>, Vec<f32>);

impl<'a> Rec<'a> {
    pub(super) fn resolve_paint(&self, p: &Paint, color: Rgba) -> Option<Server<'a>> {
        match p {
            Paint::None => None,
            Paint::Color(c) => Some(Server::Color(*c)),
            Paint::Current => Some(Server::Color(color)),
            Paint::Url(id, fb) => match self.find_id(id) {
                // SVGResources: a gradient element is the paint server; anything else (or a
                // missing one) falls back
                Some(e) if matches!(e.value().name(), "linearGradient" | "radialGradient") => {
                    Some(Server::Gradient(e))
                }
                Some(e) if e.value().name() == "pattern" => Some(Server::Pattern(e)),
                _ => fb.as_deref().and_then(|f| self.resolve_paint(f, color)),
            },
        }
    }

    /// The paint for a shape: the color (alpha times `opacity`), or a gradient shader whose
    /// local matrix maps gradient space to the device (before the tile translate).
    pub(super) fn paint_for(
        &self,
        server: &Server<'a>,
        opacity: f32,
        bbox: RF,
        mats: &[Matrix],
    ) -> Option<(crate::paint2::Color, Option<Arc<crate::paint2::Shader>>)> {
        let black = |a: f32| crate::paint2::Color {
            a,
            ..crate::paint2::Color::rgb(0, 0, 0)
        };
        match server {
            Server::Color(c) => {
                let mut color = css::to_paint(*c);
                color.a = c[3] * opacity;
                Some((color, None))
            }
            Server::Gradient(e) => {
                let mut m = Matrix::translate(0., 0.);
                for p in mats {
                    m = crate::paint2::shape::m44_concat(&m, p);
                }
                let sh = self.gradient(*e, bbox, &m)?;
                let sh = crate::paint2::Shader::Gradient(sh);
                Some((black(opacity), Some(Arc::new(sh))))
            }
            Server::Pattern(e) => {
                let sh = self.pattern_shader(*e, bbox, mats)?;
                // SVGObjectPainter::ApplyPaintResource: black, the alpha quantized to 8 bits
                let a = (opacity.clamp(0., 1.) * 255.).round() / 255.;
                Some((black(a), Some(Arc::new(sh))))
            }
        }
    }

    /// CollectGradientAttributes (following href) and LayoutSVGResource{Linear,Radial}
    /// Gradient: the geometry, the stops, the spread, and the gradient-space matrix (the
    /// bounding box mapping for objectBoundingBox, then gradientTransform) under `ctm`.
    fn gradient(&self, el: ElementRef<'a>, bbox: RF, ctm: &Matrix) -> Option<Shader> {
        const KEYS: &[&str] = &[
            "x1",
            "y1",
            "x2",
            "y2",
            "cx",
            "cy",
            "r",
            "fx",
            "fy",
            "fr",
            "gradientUnits",
            "gradientTransform",
            "spreadMethod",
        ];
        let mut attrs: HashMap<&str, &str> = HashMap::new();
        let mut stops: Option<ElementRef> = None;
        let mut cur = Some(el);
        let mut seen = Vec::new();
        while let Some(e) = cur {
            seen.push(e.id());
            for k in KEYS {
                if let Some(v) = e.value().attr(k) {
                    attrs.entry(k).or_insert(v);
                }
            }
            let is_stop = |c: ElementRef| c.value().name() == "stop";
            if stops.is_none() && e.children().filter_map(ElementRef::wrap).any(is_stop) {
                stops = Some(e);
            }
            cur = href(&e)
                .and_then(|id| self.find_id(id))
                .filter(|t| t.value().name().ends_with("Gradient") && !seen.contains(&t.id()));
        }
        let boxed = attrs.get("gradientUnits") != Some(&"userSpaceOnUse");
        if boxed && bbox.is_empty() {
            return None;
        }
        let (vw, vh) = self.viewport.get();
        // a coordinate, a fraction of `basis` in user space units, of 1 in the box's
        let coord = |k: &str, basis: f32| -> Option<f32> {
            Some(match length(attrs.get(k)?)? {
                Len::Pct(p) if boxed => p / 100.,
                l if boxed => l.resolve(1.),
                l => l.resolve(basis),
            })
        };
        let (offsets, colors, alphas) = self.stops(stops?)?;
        let spread = match attrs.get("spreadMethod") {
            Some(&"repeat") => Spread::Repeat,
            Some(&"reflect") => Spread::Reflect,
            _ => Spread::Pad,
        };
        let own = attrs
            .get("gradientTransform")
            .and_then(|t| parse_transform(t, false, (0., 0.)))
            .unwrap_or(Aff::I);
        let space = if boxed {
            clip::unit_box(&bbox).mul(&own)
        } else {
            own
        };
        let local = crate::paint2::shape::m44_concat(ctm, &space.to_matrix());
        let (fw, fh) = if boxed { (1., 1.) } else { (vw, vh) };
        if el.value().name() == "linearGradient" {
            let from = (coord("x1", vw).unwrap_or(0.), coord("y1", vh).unwrap_or(0.));
            let to = (coord("x2", vw).unwrap_or(fw), coord("y2", vh).unwrap_or(0.));
            return Some(Shader::svg_linear(
                from, to, &offsets, &colors, &alphas, spread, local,
            ));
        }
        let half = if boxed { 0.5 } else { self.diagonal() / 2. };
        let center = (
            coord("cx", vw).unwrap_or(fw / 2.),
            coord("cy", vh).unwrap_or(fh / 2.),
        );
        let r = coord("r", self.diagonal()).unwrap_or(half).max(0.);
        let focal = (
            coord("fx", vw).unwrap_or(center.0),
            coord("fy", vh).unwrap_or(center.1),
        );
        let fr = coord("fr", self.diagonal()).unwrap_or(0.).max(0.);
        Some(Shader::svg_radial(
            (focal, fr),
            (center, r),
            &offsets,
            &colors,
            &alphas,
            spread,
            local,
        ))
    }

    /// The stops of `el`, or None without any.
    fn stops(&self, el: ElementRef<'a>) -> Option<Stops> {
        let host = self.resource_style(&el)?;
        let (mut offsets, mut colors, mut alphas) = (vec![], vec![], vec![]);
        for stop in el
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|c| c.value().name() == "stop")
        {
            let (anim, _) = self.animations(&stop);
            let s = self.style(&stop, &host, &anim);
            let offset = anim
                .get("offset")
                .map(String::as_str)
                .or_else(|| stop.value().attr("offset"))
                .and_then(css::numeric)
                .map_or(0., |n| match n {
                    Num::Pct(p) => p as f32 / 100.,
                    Num::Number(x) => x as f32,
                    Num::Px(_) => 0.,
                });
            let prev = offsets.last().copied().unwrap_or(0f32);
            offsets.push(offset.clamp(0., 1.).max(prev));
            let c = match s.stop_color {
                Paint::Color(c) => c,
                Paint::Current => s.color,
                _ => [0., 0., 0., 1.],
            };
            let mut color = css::to_paint(c);
            // StopColorIncludingOpacity: the color's (parsed) alpha times stop-opacity
            alphas.push(color.css_alpha() * s.stop_opacity);
            color.a = c[3] * s.stop_opacity;
            colors.push(color);
        }
        (!offsets.is_empty()).then_some((offsets, colors, alphas))
    }
}
