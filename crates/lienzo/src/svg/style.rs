//! Computed style of SVG elements. Declarations come from the page's own cascade
//! (`crate::style::Stylesheet`), and its parser keeps the text properties, so a `<text>`
//! takes the same fonts, spacing and features as HTML text.

use std::collections::HashMap;
use std::rc::Rc;

use super::css::{self, Num, Rgba};
use crate::paint2::stroke::{Cap, Join};
use crate::raster::FillRule;
use crate::style::Computed;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Paint {
    None,
    Color(Rgba),
    Current,
    /// a paint server by id, with its fallback
    Url(String, Option<Box<Paint>>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Len {
    Px(f32),
    Pct(f32),
}

impl Len {
    pub(super) fn resolve(self, basis: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            Len::Pct(p) => p / 100. * basis,
        }
    }
}

pub(super) fn length(s: &str) -> Option<Len> {
    Some(match css::numeric(s)? {
        Num::Number(v) | Num::Px(v) => Len::Px(v as f32),
        Num::Pct(v) => Len::Pct(v as f32),
    })
}

/// `length` with `em` and `ex` measured by the element's own font size.
pub(super) fn font_length(s: &str, font_size: f32) -> Option<Len> {
    let t = s.trim();
    let em = |n: &str, k: f32| n.trim().parse::<f32>().ok().map(|n| Len::Px(n * k));
    if let Some(n) = t.strip_suffix("em").filter(|n| !n.ends_with('r')) {
        return em(n, font_size);
    }
    if let Some(n) = t.strip_suffix("ex") {
        return em(n, font_size / 2.);
    }
    length(t)
}

/// Where `text-anchor` puts a text chunk on its position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// `dominant-baseline`: the font's line that sits on the text position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Baseline {
    Alphabetic,
    /// half the x-height above the alphabetic baseline
    Middle,
    Central,
    Hanging,
    Mathematical,
    /// the top of the font's box
    Over,
    /// the bottom of the font's box
    Under,
}

/// `baseline-shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shift {
    None,
    Sub,
    Super,
    Len(Len),
}

/// The box `transform-origin` is measured in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TransformBox {
    ViewBox,
    FillBox,
}

#[derive(Clone, Debug)]
pub(super) struct Style {
    // inherited
    pub fill: Paint,
    pub fill_opacity: f32,
    pub fill_rule: FillRule,
    pub clip_rule: FillRule,
    pub stroke: Paint,
    pub stroke_opacity: f32,
    pub stroke_width: Len,
    pub cap: Cap,
    pub join: Join,
    pub miter: f32,
    pub dasharray: Option<Vec<Len>>,
    pub dashoffset: Len,
    pub color: Rgba,
    pub visible: bool,
    pub vars: Rc<HashMap<String, String>>,
    /// the text properties, as the page's cascade holds them
    pub text: Rc<Computed>,
    pub anchor: Anchor,
    pub baseline: Baseline,
    /// `paint-order` puts the stroke below the fill
    pub stroke_first: bool,
    /// inside a clip path: shapes draw as their silhouette
    pub silhouette: bool,
    /// `color-interpolation-filters: linearRGB`
    pub linear_filters: bool,
    // not inherited
    pub display_none: bool,
    pub opacity: f32,
    pub transform: Option<String>,
    pub transform_is_css: bool,
    pub transform_origin: Option<String>,
    pub transform_box: TransformBox,
    pub non_scaling_stroke: bool,
    /// `filter`, as written
    pub filter: Option<String>,
    /// `clip-path: url(#id)`
    pub clip_path: Option<String>,
    /// `mask: url(#id)`
    pub mask: Option<String>,
    /// `mask-type: alpha`, on the `<mask>` itself
    pub mask_alpha: bool,
    pub overflow_visible: bool,
    pub shift: Shift,
    pub stop_color: Paint,
    pub stop_opacity: f32,
    pub flood_color: Paint,
    pub flood_opacity: f32,
}

impl Style {
    pub(super) fn initial(
        color: Rgba,
        vars: Rc<HashMap<String, String>>,
        text: Rc<Computed>,
    ) -> Style {
        Style {
            fill: Paint::Color([0., 0., 0., 1.]),
            fill_opacity: 1.,
            fill_rule: FillRule::Winding,
            clip_rule: FillRule::Winding,
            stroke: Paint::None,
            stroke_opacity: 1.,
            stroke_width: Len::Px(1.),
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 4.,
            dasharray: None,
            dashoffset: Len::Px(0.),
            color,
            visible: true,
            vars,
            text,
            anchor: Anchor::Start,
            baseline: Baseline::Alphabetic,
            stroke_first: false,
            silhouette: false,
            linear_filters: true,
            display_none: false,
            opacity: 1.,
            transform: None,
            transform_is_css: false,
            transform_origin: None,
            transform_box: TransformBox::ViewBox,
            non_scaling_stroke: false,
            filter: None,
            clip_path: None,
            mask: None,
            mask_alpha: false,
            overflow_visible: false,
            shift: Shift::None,
            stop_color: Paint::Color([0., 0., 0., 1.]),
            stop_opacity: 1.,
            flood_color: Paint::Color([0., 0., 0., 1.]),
            flood_opacity: 1.,
        }
    }

    /// The style a child starts from: the inherited properties, the rest at their initial
    /// values.
    pub(super) fn inherit(&self) -> Style {
        Style {
            display_none: false,
            opacity: 1.,
            transform: None,
            transform_is_css: false,
            transform_origin: None,
            transform_box: TransformBox::ViewBox,
            non_scaling_stroke: false,
            filter: None,
            clip_path: None,
            mask: None,
            mask_alpha: false,
            overflow_visible: false,
            shift: Shift::None,
            stop_color: Paint::Color([0., 0., 0., 1.]),
            stop_opacity: 1.,
            flood_color: Paint::Color([0., 0., 0., 1.]),
            flood_opacity: 1.,
            ..self.clone()
        }
    }

    pub(super) fn font_size(&self) -> f32 {
        self.text.font_size
    }

    /// Takes property `k` from `from`: the parent for `inherit`, the initial style for
    /// `initial`.
    fn take(&mut self, from: &Style, k: &str) {
        match k {
            "fill" => self.fill = from.fill.clone(),
            "fill-opacity" => self.fill_opacity = from.fill_opacity,
            "fill-rule" => self.fill_rule = from.fill_rule,
            "clip-rule" => self.clip_rule = from.clip_rule,
            "stroke" => self.stroke = from.stroke.clone(),
            "stroke-opacity" => self.stroke_opacity = from.stroke_opacity,
            "stroke-width" => self.stroke_width = from.stroke_width,
            "stroke-linecap" => self.cap = from.cap,
            "stroke-linejoin" => self.join = from.join,
            "stroke-miterlimit" => self.miter = from.miter,
            "stroke-dasharray" => self.dasharray = from.dasharray.clone(),
            "stroke-dashoffset" => self.dashoffset = from.dashoffset,
            "color" => self.color = from.color,
            "visibility" => self.visible = from.visible,
            "text-anchor" => self.anchor = from.anchor,
            "dominant-baseline" => self.baseline = from.baseline,
            "paint-order" => self.stroke_first = from.stroke_first,
            "display" => self.display_none = from.display_none,
            "opacity" => self.opacity = from.opacity,
            "transform" => self.transform = from.transform.clone(),
            "transform-origin" => self.transform_origin = from.transform_origin.clone(),
            "transform-box" => self.transform_box = from.transform_box,
            "vector-effect" => self.non_scaling_stroke = from.non_scaling_stroke,
            "filter" => self.filter = from.filter.clone(),
            "clip-path" => self.clip_path = from.clip_path.clone(),
            "mask" => self.mask = from.mask.clone(),
            "overflow" => self.overflow_visible = from.overflow_visible,
            "baseline-shift" => self.shift = from.shift,
            "stop-color" => self.stop_color = from.stop_color.clone(),
            "stop-opacity" => self.stop_opacity = from.stop_opacity,
            "flood-color" => self.flood_color = from.flood_color.clone(),
            "flood-opacity" => self.flood_opacity = from.flood_opacity,
            "color-interpolation-filters" => self.linear_filters = from.linear_filters,
            _ => {}
        }
    }
}

/// The text properties the page's cascade computes (`crate::style::apply`).
fn is_text(k: &str) -> bool {
    k.starts_with("font")
        || k.starts_with("text-decoration")
        || matches!(
            k,
            "letter-spacing"
                | "text-transform"
                | "text-underline-offset"
                | "white-space"
                | "direction"
        )
}

/// The presentation attributes: properties an SVG element also takes as attributes.
const PRESENTATION: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "color",
    "display",
    "visibility",
    "overflow",
    "transform",
    "transform-origin",
    "vector-effect",
    "stop-color",
    "stop-opacity",
    "flood-color",
    "flood-opacity",
    "color-interpolation-filters",
    "clip-rule",
    "filter",
    "clip-path",
    "mask",
    "mask-type",
    "paint-order",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-stretch",
    "font-variant",
    "letter-spacing",
    "text-anchor",
    "text-decoration",
    "dominant-baseline",
    "baseline-shift",
    "direction",
];

pub(super) fn is_presentation(k: &str) -> bool {
    PRESENTATION.contains(&k)
}

/// Whether attribute `k` of an inline `<svg>` styles the box the page gives it: what the box
/// paints with, and the text properties its content inherits.
pub(crate) fn hints_box(k: &str) -> bool {
    is_presentation(k)
        && (is_text(k)
            || matches!(
                k,
                "opacity" | "color" | "display" | "visibility" | "filter" | "clip-path" | "mask"
            ))
}

/// Whether SVG elements take property `k`.
pub(crate) fn draws(k: &str) -> bool {
    is_presentation(k) || is_text(k) || k == "transform-box"
}

pub(super) fn opacity_value(v: &str) -> Option<f32> {
    Some(
        match css::numeric(v)? {
            Num::Pct(p) => p as f32 / 100.,
            Num::Number(x) => x as f32,
            Num::Px(_) => return None,
        }
        .clamp(0., 1.),
    )
}

/// The id in `url(#id)`, and what follows it.
fn url_id(v: &str) -> Option<(String, &str)> {
    let rest = v.trim().strip_prefix("url(")?;
    let close = rest.find(')')?;
    let id = rest[..close]
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim_start_matches('#')
        .to_string();
    Some((id, rest[close + 1..].trim()))
}

fn paint_value(v: &str, color: Rgba) -> Option<Paint> {
    let v = v.trim();
    if v == "none" {
        return Some(Paint::None);
    }
    if v.eq_ignore_ascii_case("currentcolor") {
        return Some(Paint::Current);
    }
    if let Some((id, fallback)) = url_id(v) {
        let fallback = paint_value(fallback, color).map(Box::new);
        return Some(Paint::Url(id, fallback));
    }
    css::color(v, color).map(Paint::Color)
}

fn rule(v: &str) -> FillRule {
    if v == "evenodd" {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    }
}

/// Applies one declaration (already free of var()) on `s`, inheriting from `parent`.
/// `attr`: it is a presentation attribute, whose lengths may leave out the unit.
pub(super) fn apply(s: &mut Style, parent: &Style, k: &str, v: &str, attr: bool) {
    let v = v.trim();
    if is_text(k) {
        let unitless =
            attr && matches!(k, "font-size" | "letter-spacing") && v.parse::<f32>().is_ok();
        let px;
        let v = if unitless {
            px = format!("{v}px");
            px.as_str()
        } else {
            v
        };
        crate::style::apply(Rc::make_mut(&mut s.text), &parent.text, k, v);
        return;
    }
    match v {
        "inherit" => return s.take(parent, k),
        "unset" | "revert" | "revert-layer" => return s.take(&parent.inherit(), k),
        "initial" => {
            let initial = Style::initial([0., 0., 0., 1.], s.vars.clone(), s.text.clone());
            return s.take(&initial, k);
        }
        _ => {}
    }
    match k {
        "fill" => {
            if let Some(p) = paint_value(v, s.color) {
                s.fill = p
            }
        }
        "stroke" => {
            if let Some(p) = paint_value(v, s.color) {
                s.stroke = p
            }
        }
        "stop-color" => {
            if let Some(p) = paint_value(v, s.color) {
                s.stop_color = p
            }
        }
        "fill-opacity" => s.fill_opacity = opacity_value(v).unwrap_or(s.fill_opacity),
        "stroke-opacity" => s.stroke_opacity = opacity_value(v).unwrap_or(s.stroke_opacity),
        "stop-opacity" => s.stop_opacity = opacity_value(v).unwrap_or(s.stop_opacity),
        "flood-color" => {
            if let Some(p) = paint_value(v, s.color) {
                s.flood_color = p
            }
        }
        "flood-opacity" => s.flood_opacity = opacity_value(v).unwrap_or(s.flood_opacity),
        "color-interpolation-filters" => s.linear_filters = !v.eq_ignore_ascii_case("sRGB"),
        "opacity" => s.opacity = opacity_value(v).unwrap_or(s.opacity),
        "fill-rule" => s.fill_rule = rule(v),
        "clip-rule" => s.clip_rule = rule(v),
        "stroke-width" => {
            if let Some(l) = font_length(v, s.font_size())
                .filter(|l| !matches!(l, Len::Px(x) | Len::Pct(x) if *x < 0.))
            {
                s.stroke_width = l
            }
        }
        "stroke-linecap" => {
            s.cap = match v {
                "round" => Cap::Round,
                "square" => Cap::Square,
                _ => Cap::Butt,
            }
        }
        "stroke-linejoin" => {
            s.join = match v {
                "round" => Join::Round,
                "bevel" => Join::Bevel,
                _ => Join::Miter,
            }
        }
        "stroke-miterlimit" => {
            if let Some(Num::Number(m)) = css::numeric(v) {
                s.miter = m as f32
            }
        }
        "stroke-dasharray" => {
            s.dasharray = if v == "none" {
                None
            } else {
                v.split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .map(length)
                    .collect()
            }
        }
        "stroke-dashoffset" => {
            if let Some(l) = length(v) {
                s.dashoffset = l
            }
        }
        "color" => {
            if let Some(c) = css::color(v, parent.color) {
                s.color = c
            }
        }
        "display" => s.display_none = v == "none",
        "visibility" => s.visible = v == "visible",
        "overflow" => s.overflow_visible = matches!(v, "visible" | "auto"),
        "transform" => s.transform = Some(v.to_string()),
        "transform-origin" => s.transform_origin = Some(v.to_string()),
        "transform-box" => {
            s.transform_box = if matches!(v, "fill-box" | "content-box" | "border-box") {
                TransformBox::FillBox
            } else {
                TransformBox::ViewBox
            }
        }
        "vector-effect" => s.non_scaling_stroke = v == "non-scaling-stroke",
        "filter" => s.filter = (v != "none").then(|| v.to_string()),
        "clip-path" => s.clip_path = url_id(v).map(|u| u.0),
        "mask" => s.mask = url_id(v).map(|u| u.0),
        "mask-type" => s.mask_alpha = v == "alpha",
        "paint-order" => {
            let at = |w: &str| v.split_whitespace().position(|x| x == w);
            s.stroke_first = match (at("stroke"), at("fill")) {
                (Some(stroke), Some(fill)) => stroke < fill,
                (stroke, _) => stroke.is_some(),
            }
        }
        "text-anchor" => {
            s.anchor = match v {
                "middle" => Anchor::Middle,
                "end" => Anchor::End,
                _ => Anchor::Start,
            }
        }
        "dominant-baseline" => {
            s.baseline = match v {
                "middle" => Baseline::Middle,
                "central" => Baseline::Central,
                "hanging" => Baseline::Hanging,
                "mathematical" => Baseline::Mathematical,
                "text-before-edge" | "text-top" => Baseline::Over,
                "text-after-edge" | "text-bottom" | "ideographic" => Baseline::Under,
                _ => Baseline::Alphabetic,
            }
        }
        "baseline-shift" => {
            s.shift = match v {
                "sub" => Shift::Sub,
                "super" => Shift::Super,
                "baseline" => Shift::None,
                v => font_length(v, s.font_size()).map_or(Shift::None, Shift::Len),
            }
        }
        _ => {}
    }
}
