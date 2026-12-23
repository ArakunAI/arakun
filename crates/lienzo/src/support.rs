//! Which CSS declarations lienzo draws as a browser does.
//!
//! A declaration the engine does not take changes no pixel and fails nothing, so whoever
//! wrote it, often an agent that only sees its HTML, cannot tell it was dropped.
//! `problem` answers for one declaration; `Page::unsupported` for a page's elements.

use crate::style::{Computed, apply, font_relative_units, physical};
use crate::value::{Color, parse_color, parse_image, split_top, tokens};

/// Properties lienzo draws in HTML, each with a value unlike its initial one. A
/// declaration that changes nothing on a style that starts from the initial value, nor on
/// one that starts from this value, is one `apply` does not take.
const DRAWN: &[(&[&str], &str)] = &[
    (
        &[
            "top",
            "right",
            "bottom",
            "left",
            "inset",
            "width",
            "height",
            "min-width",
            "min-height",
            "max-width",
            "max-height",
            "margin",
            "margin-top",
            "margin-right",
            "margin-bottom",
            "margin-left",
            "padding",
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
            "margin-inline",
            "margin-block",
            "padding-inline",
            "padding-block",
            "border-spacing",
            "border-radius",
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
            "gap",
            "grid-gap",
            "row-gap",
            "grid-row-gap",
            "column-gap",
            "grid-column-gap",
            "flex-basis",
            "letter-spacing",
            "word-spacing",
            "text-indent",
            "line-height",
            "text-underline-offset",
            "text-decoration-thickness",
            "text-decoration-inset",
            "border-width",
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
            "outline-width",
            "outline-offset",
            "font-size",
            "vertical-align",
            "baseline-shift",
        ],
        "7px",
    ),
    (
        &[
            "border",
            "border-top",
            "border-right",
            "border-bottom",
            "border-left",
            "outline",
        ],
        "7px dashed #123456",
    ),
    (
        &[
            "border-style",
            "border-top-style",
            "border-right-style",
            "border-bottom-style",
            "border-left-style",
            "outline-style",
        ],
        "dashed",
    ),
    (
        &[
            "color",
            "background-color",
            "border-color",
            "border-top-color",
            "border-right-color",
            "border-bottom-color",
            "border-left-color",
            "outline-color",
            "text-decoration-color",
        ],
        "#123456",
    ),
    (
        &["background", "background-image", "mask", "mask-image"],
        "url(x.png)",
    ),
    (&["background-size", "mask-size"], "7px 9px"),
    (
        &["background-position", "mask-position", "object-position"],
        "7px 9px",
    ),
    (&["background-repeat", "mask-repeat"], "no-repeat"),
    (&["box-shadow", "text-shadow"], "1px 2px 3px #123456"),
    (&["-webkit-text-stroke"], "3px #123456"),
    (&["-webkit-text-stroke-width"], "3px"),
    (
        &["-webkit-text-stroke-color", "-webkit-text-fill-color"],
        "#123456",
    ),
    (&["paint-order"], "stroke"),
    (&["opacity", "flex", "flex-grow", "flex-shrink"], "0.5"),
    (&["order", "z-index"], "7"),
    (&["display"], "grid"),
    (&["float", "clear"], "right"),
    (&["position"], "absolute"),
    (&["direction"], "rtl"),
    (&["unicode-bidi"], "plaintext"),
    (&["caption-side"], "bottom"),
    (
        &["appearance", "-webkit-appearance", "-moz-appearance"],
        "none",
    ),
    (&["border-collapse"], "collapse"),
    (&["table-layout"], "fixed"),
    (&["aspect-ratio"], "7 / 3"),
    (&["clip"], "rect(1px, 2px, 3px, 4px)"),
    (&["box-sizing"], "border-box"),
    (&["overflow", "overflow-x", "overflow-y"], "hidden"),
    (&["isolation"], "isolate"),
    (&["contain"], "paint"),
    (&["visibility"], "hidden"),
    (&["transform"], "rotate(7deg)"),
    (&["translate"], "7px 9px"),
    (&["rotate"], "7deg"),
    (&["scale"], "0.7"),
    (&["will-change"], "transform"),
    (&["transform-origin"], "7px 9px"),
    (&["perspective", "-webkit-perspective"], "7px"),
    (
        &["perspective-origin", "-webkit-perspective-origin"],
        "7px 9px",
    ),
    (
        &["transform-style", "-webkit-transform-style"],
        "preserve-3d",
    ),
    (
        &["backface-visibility", "-webkit-backface-visibility"],
        "hidden",
    ),
    (&["mix-blend-mode"], "multiply"),
    (
        &["filter", "backdrop-filter", "-webkit-backdrop-filter"],
        "blur(7px)",
    ),
    (&["flex-direction"], "column"),
    (&["flex-wrap"], "wrap"),
    (&["flex-flow"], "column wrap"),
    (
        &[
            "justify-content",
            "align-items",
            "align-self",
            "align-content",
            "justify-items",
            "justify-self",
            "place-items",
            "place-content",
            "place-self",
        ],
        "center",
    ),
    (
        &[
            "grid-template-columns",
            "grid-template-rows",
            "grid-auto-columns",
            "grid-auto-rows",
        ],
        "7px 9px",
    ),
    (&["grid-auto-flow"], "column dense"),
    (
        &[
            "grid-row-start",
            "grid-column-start",
            "grid-row-end",
            "grid-column-end",
            "grid-row",
            "grid-column",
            "grid-area",
        ],
        "7",
    ),
    (&["grid-template-areas"], "\"a b\""),
    (&["grid-template", "grid"], "7px / 9px"),
    (&["object-fit"], "cover"),
    (&["clip-path", "-webkit-clip-path"], "circle(7px)"),
    (
        &[
            "background-origin",
            "background-clip",
            "-webkit-background-clip",
            "mask-origin",
            "mask-clip",
        ],
        "content-box",
    ),
    (
        &[
            "background-position-x",
            "background-position-y",
            "mask-position-x",
            "mask-position-y",
        ],
        "7px",
    ),
    (&["mask-composite"], "exclude"),
    (&["line-clamp", "-webkit-line-clamp"], "7"),
    (&["-webkit-box-orient"], "vertical"),
    (&["image-rendering"], "pixelated"),
    (&["font-family"], "x"),
    (&["font-weight"], "700"),
    (&["font-style"], "italic"),
    (&["font-stretch", "font-width"], "75%"),
    (&["font"], "italic 700 7px/9px x"),
    (&["font-kerning"], "none"),
    (
        &[
            "font-synthesis",
            "font-synthesis-weight",
            "font-synthesis-style",
        ],
        "none",
    ),
    (&["font-variant", "font-variant-numeric"], "tabular-nums"),
    (&["font-variant-ligatures"], "no-common-ligatures"),
    (&["font-variant-east-asian"], "jis78"),
    (&["font-feature-settings"], "\"tnum\""),
    (&["text-transform"], "uppercase"),
    (&["text-align", "text-align-last"], "center"),
    (&["text-justify"], "none"),
    (&["white-space", "text-wrap"], "nowrap"),
    (&["text-wrap-mode"], "nowrap"),
    (&["text-wrap-style"], "balance"),
    (&["text-overflow"], "ellipsis"),
    (&["word-break"], "break-all"),
    (&["overflow-wrap", "word-wrap"], "anywhere"),
    (&["tab-size", "-moz-tab-size"], "7"),
    (&["writing-mode", "-webkit-writing-mode"], "vertical-rl"),
    (&["text-orientation", "-webkit-text-orientation"], "upright"),
    (&["text-decoration", "text-decoration-line"], "underline"),
    (&["text-decoration-style"], "wavy"),
    (&["text-decoration-skip-ink"], "all"),
    (&["text-decoration-skip-spaces"], "all"),
    (&["text-underline-position"], "under"),
    (
        &["box-decoration-break", "-webkit-box-decoration-break"],
        "clone",
    ),
    (&["list-style", "list-style-type"], "none"),
    (&["list-style-position"], "inside"),
    (&["quotes"], "\"a\" \"b\""),
    (&["alignment-baseline"], "middle"),
    (&["content"], "\"x\""),
    (&["counter-reset", "counter-increment"], "x"),
    (&["animation"], "x 7s"),
];

/// Properties that show nothing in a still picture of a page nobody is using, or that only
/// other media and engines read: leaving them out changes no pixel.
fn shows_nothing(k: &str) -> bool {
    matches!(
        k,
        "cursor"
            | "pointer-events"
            | "user-select"
            | "touch-action"
            | "resize"
            | "caret-color"
            | "content-visibility"
            | "contain-intrinsic-size"
            | "container"
            | "container-type"
            | "container-name"
            | "color-scheme"
            | "text-rendering"
            | "font-smooth"
            | "font-optical-sizing"
            | "font-display"
            | "hyphens"
            | "orphans"
            | "widows"
            | "interpolate-size"
            | "print-color-adjust"
            | "text-size-adjust"
            | "forced-color-adjust"
            | "image-orientation"
            | "speak"
    ) || [
        "transition",
        "scroll",
        "overscroll",
        "animation-",
        "page-break",
        "break-",
        "view-transition",
        "view-timeline",
        "anchor-",
        "-ms-",
        "-o-",
        "-moz-",
        "--",
    ]
    .iter()
    .any(|p| k.starts_with(p))
        // a vendor's own spelling, but for the ones pages rely on to look right
        || k.starts_with("-webkit-")
            && !matches!(
                k,
                "-webkit-box-reflect"
            )
            && !DRAWN.iter().any(|(ks, _)| ks.contains(&k))
}

/// Properties `apply` keeps for something other than drawing, or that the layout and the
/// painting do not read yet.
#[cfg(test)]
const KEPT: &[&str] = &[
    "resize",
    "pointer-events",
    "columns",
    "column-count",
    "column-width",
];

/// The problem of a property the engine does not know.
const NOT_SUPPORTED: &str = "not supported";

/// Whether `k: v` asks for what a page without the declaration already has.
fn is_initial(k: &str, v: &str) -> bool {
    matches!(
        v,
        "none"
            | "normal"
            | "auto"
            | "0"
            | "0px"
            | "clip"
            | "initial"
            | "inherit"
            | "unset"
            | "revert"
            | "revert-layer"
            | "border-box"
            | "separate"
            | "visible"
            | "flat"
            | "currentcolor"
            | "currentColor"
    ) || matches!(
        (k, v),
        ("background-attachment", "scroll" | "local")
            | ("mask-mode", "match-source" | "alpha")
            | ("zoom" | "scale" | "column-count" | "columns", "1")
            | ("rotate", "0deg")
            | ("translate", "0 0" | "0px 0px")
            | ("writing-mode" | "-webkit-writing-mode", "horizontal-tb")
            | ("text-orientation", "mixed")
            | ("column-fill", "balance")
    )
}

/// Why lienzo does not draw `k: v` as a browser would, or None when it does. `v` is free
/// of `var()`.
pub(crate) fn problem(k: &str, v: &str) -> Option<String> {
    // the mask properties are the same with and without the prefix
    let k = k
        .strip_prefix("-webkit-")
        .filter(|m| m.starts_with("mask"))
        .unwrap_or(k);
    if shows_nothing(k) {
        return None;
    }
    let v = font_relative_units(v.trim(), 8., 8.);
    let v = v.as_ref();
    if let Some(part) = partly(k, v) {
        return Some(part);
    }
    if is_initial(k, v) {
        return None;
    }
    let Some((_, sample)) = DRAWN.iter().find(|(ks, _)| ks.contains(&k)) else {
        return Some(NOT_SUPPORTED.into());
    };
    let parent = Computed::root();
    let ignored = |start: Computed| {
        let mut c = start.clone();
        apply(&mut c, &parent, k, v);
        format!("{c:?}") == format!("{start:?}")
    };
    let mut other = Computed::root();
    apply(&mut other, &parent, k, sample);
    (ignored(Computed::root()) && ignored(other))
        .then(|| "the value is not supported or not valid".into())
}

/// Whether `text`, a piece of a page's HTML or CSS, may ask for something lienzo does not
/// draw. A quick look without the page, that takes text for CSS now and then:
/// `Page::unsupported` says what it is.
pub fn suspect(text: &str) -> bool {
    let marks = [
        "& ",
        "&:",
        "&.",
        "::",
        ":nth-",
        ":lang(",
        ":dir(",
        "@container",
        "@scope",
        "@property",
        "@counter-style",
        "<progress",
        "<meter",
        "<iframe",
        "<object",
        "<embed",
        "<input",
        "<select",
        "foreignObject",
        "textPath",
        "animateMotion",
        "<marker",
        "<fe",
    ];
    marks.iter().any(|m| text.contains(m))
        || text
            .split([';', '{', '}', '"', '\'', '<', '>'])
            .filter_map(|d| d.split_once(':'))
            .any(|(k, v)| {
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim().trim_end_matches("!important").trim_end();
                let named = !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
                if !named || v.is_empty() {
                    return false;
                }
                // what a var() holds is not known here: only the property is
                let v = if v.contains("var(") { "x" } else { v };
                if matches!(k.as_str(), "font-family" | "font") {
                    return true;
                }
                physical(&k, v).into_iter().any(|(k, own)| {
                    problem(k, &own).is_some_and(|p| v != "x" || p == NOT_SUPPORTED)
                })
            })
}

/// Values `apply` keeps as written, or reads only in part.
fn partly(k: &str, v: &str) -> Option<String> {
    let images = |v: &str| -> Vec<String> {
        split_top(v, ',')
            .iter()
            .flat_map(|layer| tokens(layer.trim()))
            .filter(|t| {
                t.contains('(')
                    && !["calc(", "min(", "max(", "clamp("]
                        .iter()
                        .any(|f| t.starts_with(f))
            })
            .collect()
    };
    let has = |word: &str| tokens(v).iter().any(|t| t == word);
    let not_drawn: Vec<String> = match k {
        "background" | "background-image" | "mask" | "mask-image" => images(v)
            .into_iter()
            .filter(|t| parse_image(t, 16., Color::BLACK).is_none() && parse_color(t).is_none())
            .collect(),
        "content" | "list-style" => images(v)
            .into_iter()
            .filter(|t| t.starts_with("url(") || t.contains("gradient("))
            .collect(),
        "transform" => tokens(v)
            .into_iter()
            .filter(|t| {
                t.contains('(') && crate::transform2::parse_3d(t, 100., 100., 16.).is_none()
            })
            .collect(),
        "filter" if !matches!(v, "none" | "initial" | "inherit") && !crate::filters::draws(v) => {
            tokens(v)
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => tokens(v)
            .into_iter()
            .filter(|t| t.contains('(') && !t.starts_with("blur("))
            .collect(),
        _ => Vec::new(),
    };
    if !not_drawn.is_empty() {
        let mut names: Vec<String> = not_drawn.iter().map(|t| function_name(t)).collect();
        names.dedup();
        return Some(format!("{} is not drawn", names.join(", ")));
    }
    let part = match k {
        "background" if has("fixed") => "the background scrolls with the page",
        "mask" if has("luminance") => "the mask uses the alpha channel",
        "outline" | "outline-style" if has("auto") => "auto is drawn as a solid line",
        "visibility" if v == "collapse" => "read as visible",
        "border-radius" if v.contains('/') => "corners are drawn round, not elliptical",
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius"
            if tokens(v).len() > 1 =>
        {
            "corners are drawn round, not elliptical"
        }
        _ => return None,
    };
    Some(part.into())
}

/// `conic-gradient(…)` as `conic-gradient()`.
fn function_name(t: &str) -> String {
    match t.split_once('(') {
        Some((name, _)) => format!("{name}()"),
        None => t.to_string(),
    }
}

/// Whether an element is drawn empty, or not at all.
fn undrawn_element(el: &scraper::ElementRef<'_>, in_svg: bool) -> bool {
    let e = el.value();
    match e.name() {
        "foreignObject" | "textPath" | "animateMotion" | "marker" => in_svg,
        "feConvolveMatrix" | "feDiffuseLighting" | "feImage" | "feSpecularLighting" | "feTile" => {
            in_svg
        }
        "progress" | "meter" | "iframe" | "object" | "embed" => !in_svg,
        "input" => matches!(
            e.attr("type").map(str::to_ascii_lowercase).as_deref(),
            Some("range" | "color" | "file")
        ),
        "select" => e.attr("multiple").is_some() || e.attr("size").is_some_and(|n| n.trim() != "1"),
        _ => false,
    }
}

/// Whether `family` is a generic one, or comes with some operating system: a page that
/// names it takes what the machine has.
fn comes_with_a_system(family: &str) -> bool {
    const NAMES: [&str; 48] = [
        "-apple-system",
        "blinkmacsystemfont",
        "system-ui",
        "ui-",
        "sans-serif",
        "serif",
        "monospace",
        "cursive",
        "fantasy",
        "math",
        "emoji",
        "segoe",
        "sf ",
        "sfmono",
        "sf-",
        "new york",
        "helvetica",
        "arial",
        "times",
        "courier",
        "georgia",
        "verdana",
        "tahoma",
        "trebuchet",
        "menlo",
        "monaco",
        "consolas",
        "cascadia",
        "lucida",
        "cambria",
        "calibri",
        "candara",
        "constantia",
        "palatino",
        "book antiqua",
        "garamond",
        "baskerville",
        "avenir",
        "futura",
        "optima",
        "charter",
        "iowan",
        "apple ",
        "comic sans",
        "impact",
        "liberation",
        "dejavu",
        "noto ",
    ];
    let family = family.to_lowercase();
    NAMES.iter().any(|n| family.starts_with(n))
}

/// The family a list names first, when none of those it names before the ones that come
/// with a system is there to draw with.
fn missing_font<'a>(families: &'a [String], brings: &dyn Fn(&str) -> bool) -> Option<&'a str> {
    let mut named = families.iter().take_while(|f| !comes_with_a_system(f));
    let first = named.next()?;
    let there = |f: &String| brings(f) || crate::layout2::fonts::installed(f);
    (!there(first) && !named.any(there)).then_some(first)
}

/// Something a page asks for that lienzo does not draw as a browser would.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    /// The first element it applies to (None: a rule of the page's stylesheets).
    pub node: Option<crate::embed::NodeRef>,
    /// The declaration, selector, at-rule or tag as written.
    pub css: String,
    pub problem: String,
    /// How many elements it applies to.
    pub count: usize,
}

/// What lienzo does not draw in a page: the rules its sheet leaves out, then the elements
/// and the declarations that win the cascade on each drawn element, in document order.
/// Also the fonts it names and neither brings (`brings`) nor finds on this machine.
pub(crate) fn page(
    sheet: &crate::style::Stylesheet,
    nodes: &[(
        crate::embed::NodeRef,
        scraper::ElementRef<'_>,
        Option<usize>,
    )],
    brings: &dyn Fn(&str) -> bool,
) -> Vec<Unsupported> {
    use crate::style::{Display, Pseudo, compute, substitute_vars, viewport_units};
    let mut out: Vec<Unsupported> = Vec::new();
    for (css, problem) in sheet.unread() {
        if !out.iter().any(|u| u.css == css) {
            out.push(Unsupported {
                node: None,
                css: css.to_string(),
                problem: problem.to_string(),
                count: 0,
            });
        }
    }
    let mut at: rustc_hash::FxHashMap<(String, String), Option<usize>> = Default::default();
    // each node's computed style (None: not drawn) and whether it is inside an <svg>
    let mut styles: Vec<Option<(Computed, bool)>> = Vec::with_capacity(nodes.len());
    let root = Computed::root();
    for (n, el, parent) in nodes {
        let above = match parent {
            Some(p) => styles[*p].as_ref(),
            None => Some(&(root.clone(), false)),
        };
        let tag = el.value().name();
        let Some((above, in_svg)) = above.map(|a| (a.0.clone(), a.1)) else {
            styles.push(None);
            continue;
        };
        let c = compute(sheet, el, Pseudo::None, &above);
        if c.display == Display::None || matches!(tag, "head" | "script" | "style" | "template") {
            styles.push(None);
            continue;
        }
        let mut add = |css: String, problem: &str| match out.iter_mut().find(|u| u.css == css) {
            Some(u) => u.count += 1,
            None => out.push(Unsupported {
                node: Some(*n),
                css,
                problem: problem.into(),
                count: 1,
            }),
        };
        if undrawn_element(el, in_svg) {
            add(format!("<{tag}>"), "not drawn");
        }
        if c.font_family != above.font_family
            && let Some(family) = missing_font(&c.font_family, brings)
        {
            add(
                format!("font-family: {family}"),
                "no such font: add its Google Fonts <link> or an @font-face",
            );
        }
        if !in_svg {
            for pseudo in [Pseudo::None, Pseudo::Before, Pseudo::After] {
                if pseudo != Pseudo::None && !sheet.has_pseudo(el, pseudo) {
                    continue;
                }
                let mut last: Vec<(String, String)> = Vec::new();
                for (k, v, _) in sheet.matching_flagged(el, pseudo) {
                    last.retain(|(l, _)| *l != k);
                    last.push((k.into_owned(), v.into_owned()));
                }
                for (k, v) in last {
                    let slot = at.entry((k.clone(), v.clone())).or_insert_with(|| {
                        let value = substitute_vars(&v, &c.vars, 0)?;
                        let value = viewport_units(&value, sheet.viewport);
                        let found = if tag == "svg" && crate::svg::draws(&k) {
                            None
                        } else {
                            physical(&k, &value)
                                .into_iter()
                                .find_map(|(k, v)| problem(k, &v))
                        };
                        found.map(|problem| {
                            out.push(Unsupported {
                                node: Some(*n),
                                css: format!("{k}: {v}"),
                                problem,
                                count: 0,
                            });
                            out.len() - 1
                        })
                    });
                    if let Some(i) = slot {
                        out[*i].count += 1;
                    }
                }
            }
        }
        styles.push(Some((c, in_svg || tag == "svg")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::{Options, Page};

    /// A property the engine starts to take must be added to the report, or it warns about
    /// something it draws.
    #[test]
    fn every_property_the_engine_takes_is_in_the_report() {
        let source = include_str!("style.rs");
        let apply = &source[source.find("pub fn apply(").unwrap()..];
        let apply = &apply[..apply.find("\n}\n").unwrap()];
        let mut names = Vec::new();
        for line in apply.lines() {
            // the arms of its `match`, at their own indentation
            let Some(arm) = line
                .strip_prefix("        ")
                .filter(|l| l.starts_with('"') || l.starts_with("| \""))
            else {
                continue;
            };
            let pattern = arm.split("=>").next().unwrap();
            names.extend(pattern.split('"').skip(1).step_by(2));
        }
        assert!(names.len() > 150, "read {} properties", names.len());
        let missing: Vec<_> = names
            .into_iter()
            .filter(|k| {
                !DRAWN.iter().any(|(ks, _)| ks.contains(k))
                    && !KEPT.contains(k)
                    && !k.starts_with("-webkit-mask")
            })
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
        for (ks, sample) in DRAWN {
            for k in *ks {
                assert_eq!(problem(k, sample), None, "{k}: {sample}");
            }
        }
    }

    #[test]
    fn a_problem_names_what_is_left_out() {
        let ignored = "the value is not supported or not valid";
        for (k, v, expected) in [
            ("width", "calc((100% - 20px) / 3)", None),
            ("max-width", "46ch", None),
            ("transform", "translate3d(0, 0, 0) rotate(3deg)", None),
            ("cursor", "pointer", None),
            ("scroll-snap-type", "x mandatory", None),
            ("-webkit-font-smoothing", "antialiased", None),
            ("zoom", "1", None),
            ("filter", "blur(4px) saturate(2)", None),
            ("-webkit-mask-image", "linear-gradient(red, blue)", None),
            ("width", "min(100%, 640px)", Some(ignored)),
            ("widht", "4px", Some("not supported")),
            ("font", "600 15px/1", Some(ignored)),
            ("columns", "2", Some("not supported")),
            ("writing-mode", "vertical-rl", None),
            ("mask-mode", "luminance", Some("not supported")),
            (
                "transform",
                "perspective(9px) rotateX(3deg) spin(2)",
                Some("spin() is not drawn"),
            ),
            (
                "backdrop-filter",
                "blur(8px) saturate(1.8)",
                Some("saturate() is not drawn"),
            ),
            ("content", "url(x.png)", Some("url() is not drawn")),
            (
                "outline",
                "2px auto red",
                Some("auto is drawn as a solid line"),
            ),
            (
                "border-radius",
                "9px / 4px",
                Some("corners are drawn round, not elliptical"),
            ),
        ] {
            assert_eq!(problem(k, v).as_deref(), expected, "{k}: {v}");
        }
    }

    #[test]
    fn a_font_nobody_brings_is_reported_where_it_is_first_named() {
        let of = |head: &str, css: &str| {
            let html = format!("{head}<style>{css}</style><p>a <b>b</b></p><i>c</i>");
            let page = Page::new(&html, &Options::default());
            page.unsupported(1440, 900)
                .into_iter()
                .map(|u| (u.css, u.count))
                .collect::<Vec<_>>()
        };
        let link = "<link rel=stylesheet href='https://fonts.googleapis.com/css2?family=Geist'>";
        let missing = |css: &str| vec![(css.to_string(), 1)];
        assert_eq!(
            of("", "body{font:16px Geist,sans-serif} b{color:red}"),
            missing("font-family: Geist")
        );
        assert_eq!(of(link, "body{font-family:Geist,sans-serif}"), []);
        // a font that is brought stands in for the one before it
        assert_eq!(of(link, "body{font-family:'Nope 7',Geist,serif}"), []);
        assert_eq!(
            of(link, "body{font-family:'Nope 7',Arial,Geist}"),
            missing("font-family: Nope 7")
        );
        for stack in [
            "system-ui",
            "-apple-system, 'SF Pro Text', 'Segoe UI', Roboto, sans-serif",
            "ui-monospace, Menlo, monospace",
        ] {
            assert_eq!(
                of("", &format!("body{{font-family:{stack}}}")),
                [],
                "{stack}"
            );
        }
    }

    #[test]
    fn a_piece_of_a_page_is_suspect_when_it_may_not_be_drawn() {
        for quiet in [
            "Pro plan: $20 a month",
            "color: red; padding: 4px 8px",
            "<p style=\"color:var(--x);margin-inline:auto\">Hi</p>",
            ".a{transition:all .2s;cursor:pointer}",
            "a &amp; b",
        ] {
            assert!(!suspect(quiet), "{quiet}");
        }
        for text in [
            "font-family: Nope, sans-serif",
            "border-image: linear-gradient(red, blue) 1",
            "<p style=\"offset-path:var(--x)\">Hi</p>",
            ".a{&:first-child{top:0}}",
            "width: min(100%, 640px);",
            "<input type=range>",
        ] {
            assert!(suspect(text), "{text}");
        }
    }

    #[test]
    fn a_page_reports_each_thing_once_with_its_first_element() {
        let html = "<style>
            .card { color: red; & b { top: 0 } margin: 1px }
            @media print { .card:lang(es) { top: 0 } }
            @container (min-width: 400px) { .card { top: 0 } }
            .card:nth-child(2 of .card) { top: 0 }
            .card:hover, .card:not(:hover), .card::selection { top: 0 }
            input::-webkit-slider-thumb { top: 0 }
            p { zoom: 2; cursor: pointer }
            i { display: none; zoom: 3 }
            </style><div class=card><p>a</p><p>b</p><i>c</i><input type=range><svg><foreignObject>
            <p>d</p></foreignObject></svg></div>";
        let page = Page::new(html, &Options::default());
        let found: Vec<_> = page
            .unsupported(1440, 900)
            .into_iter()
            .map(|u| (u.node.map(|n| page.path(n)), u.css, u.count))
            .collect();
        let of = |path: &[u32], css: &str, count| (Some(path.to_vec()), css.to_string(), count);
        let rule = |css: &str| (None, css.to_string(), 0);
        assert_eq!(
            found,
            [
                rule(".card { & b }"),
                rule("@container (min-width: 400px)"),
                rule(".card:nth-child(2 of .card)"),
                rule("input::-webkit-slider-thumb"),
                of(&[1, 0, 0], "zoom: 2", 2),
                of(&[1, 0, 3], "<input>", 1),
                of(&[1, 0, 4, 0], "<foreignObject>", 1),
            ]
        );
    }
}
