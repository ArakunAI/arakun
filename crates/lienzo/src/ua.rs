//! The parts of Blink's user-agent stylesheet (html.css) that `style::ua_defaults` does not
//! hard-code, and the presentational attributes of legacy HTML
//! (HTMLElement::CollectStyleForPresentationAttribute and friends). Both come before the
//! author's rules, at the lowest priority.

use std::sync::OnceLock;

use scraper::ElementRef;

use crate::style::{Decl, Pseudo, Stylesheet};

/// html.css, the rules for elements and attributes `ua_defaults` leaves out.
const UA_CSS: &str = r#"
[hidden]:not([hidden="until-found"]) { display: none }
area, base, basefont, datalist, head, link, meta, noembed, noframes, param, rp, script, style, template, title { display: none }
dialog:not([open]) { display: none }
address, blockquote, center, dialog, div, figure, figcaption, footer, form, header, hr, legend, listing, main, p, plaintext, pre, search, xmp,
article, aside, h1, h2, h3, h4, h5, h6, hgroup, nav, section, ul, ol, menu, dir, dl, dt, dd, details, summary, fieldset, li, html, body, optgroup { display: block }
center { text-align: -webkit-center }
address, cite, dfn, em, i, var { font-style: italic }
tt, code, kbd, samp { font-family: monospace }
listing, plaintext, xmp { white-space: pre; font-family: monospace; margin-block-start: 1em; margin-block-end: 1em }
mark { background-color: yellow; color: black }
h1 { font-size: 2em; font-weight: bold; margin-block-start: 0.67em; margin-block-end: 0.67em }
h2 { font-size: 1.5em; font-weight: bold; margin-block-start: 0.83em; margin-block-end: 0.83em }
h3 { font-size: 1.17em; font-weight: bold; margin-block-start: 1em; margin-block-end: 1em }
h4 { font-weight: bold; margin-block-start: 1.33em; margin-block-end: 1.33em }
h5 { font-size: 0.83em; font-weight: bold; margin-block-start: 1.67em; margin-block-end: 1.67em }
h6 { font-size: 0.67em; font-weight: bold; margin-block-start: 2.33em; margin-block-end: 2.33em }
blockquote, dl, figure, p, pre { margin-block-start: 1em; margin-block-end: 1em }
blockquote, figure { margin-inline-start: 40px; margin-inline-end: 40px }
dd { margin-inline-start: 40px }
hr { margin: 0.5em auto; border: 1px inset; color: gray; overflow: hidden }
big { font-size: larger }
small { font-size: smaller }
s, strike, del { text-decoration: line-through }
u, ins { text-decoration: underline }
sub { vertical-align: sub; font-size: smaller }
sup { vertical-align: super; font-size: smaller }
nobr { white-space: nowrap }
table { display: table; border-collapse: separate; border-spacing: 2px; box-sizing: border-box; text-indent: initial }
thead { display: table-header-group; vertical-align: middle }
tbody { display: table-row-group; vertical-align: middle }
tfoot { display: table-footer-group; vertical-align: middle }
col { display: table-column }
colgroup { display: table-column-group }
tr { display: table-row; vertical-align: inherit }
td, th { display: table-cell; vertical-align: inherit; padding: 1px }
th { font-weight: bold; text-align: -internal-center }
caption { display: table-caption; text-align: -webkit-center }
li { display: list-item }
details > summary:first-of-type { display: list-item; list-style: disclosure-closed inside }
details[open] > summary:first-of-type { list-style-type: disclosure-open }
ul, menu, dir { list-style-type: disc }
ol { list-style-type: decimal }
ul ul, ol ul { list-style-type: circle }
ol ol ul, ol ul ul, ul ol ul, ul ul ul { list-style-type: square }
ul, ol, menu, dir { margin-block-start: 1em; margin-block-end: 1em; padding-inline-start: 40px }
ul ul, ul ol, ul menu, ul dir, ul dl, ol ul, ol ol, ol menu, ol dir, ol dl, menu ul, menu ol, menu menu, menu dir, menu dl,
dir ul, dir ol, dir menu, dir dir, dir dl, dl ul, dl ol, dl menu, dl dir, dl dl { margin-block-start: 0; margin-block-end: 0 }
fieldset { margin-left: 2px; margin-right: 2px; padding: 0.35em 0.75em 0.625em; border: 2px groove rgb(239, 239, 239) }
legend { padding-left: 2px; padding-right: 2px }
iframe { border: 2px inset rgb(118, 118, 118) }
svg { overflow: hidden }
img, video, canvas { overflow: clip }
input, textarea, select, button { margin: 0; font: 13.333333px Arial; letter-spacing: normal; word-spacing: normal; text-transform: none; text-indent: 0; text-shadow: none; text-align: start; color: black }
input { display: inline-block; padding: 1px 2px; border: 2px inset rgb(118, 118, 118); background-color: white; white-space: pre }
input[type="date"], input[type="time"], input[type="month"], input[type="week"], input[type="datetime-local"] { font-family: monospace; padding: 0 0 0 1px }
input[type="hidden"] { display: none }
input[type="submit"], input[type="button"], input[type="reset"], input[type="file"], input[type="color"], button { padding: 1px 6px; border: 2px outset black; background-color: rgb(239, 239, 239); text-align: center }
input[type="submit"], input[type="button"], input[type="reset"] { white-space: pre }
button { display: inline-block }
input[type="checkbox"] { margin: 3px 3px 3px 4px; padding: 0; border: none; background-color: transparent; box-sizing: border-box }
input[type="radio"] { margin: 3px 3px 0 5px; padding: 0; border: none; background-color: transparent; box-sizing: border-box }
select { display: inline-block; box-sizing: border-box; border: 1px solid rgb(118, 118, 118); background-color: rgb(239, 239, 239); white-space: pre }
textarea { display: inline-block; font-family: monospace; padding: 2px; border: 1px solid rgb(118, 118, 118); background-color: white; white-space: pre-wrap; overflow-wrap: break-word; resize: both }
input:disabled, textarea:disabled { color: rgb(84, 84, 84); background-color: rgba(239, 239, 239, 0.3); border-color: rgba(118, 118, 118, 0.3) }
input[type="submit"]:disabled, input[type="button"]:disabled, input[type="reset"]:disabled, button:disabled { color: rgba(16, 16, 16, 0.3); background-color: rgba(239, 239, 239, 0.3); border-color: rgba(118, 118, 118, 0.3) }
select:disabled { color: rgb(128, 128, 128); border-color: rgba(118, 118, 118, 0.3); opacity: 0.7 }
"#;

fn ua_sheet() -> &'static Stylesheet {
    static SHEET: OnceLock<Stylesheet> = OnceLock::new();
    SHEET.get_or_init(|| {
        let mut s = Stylesheet::parse(&[UA_CSS.to_string()]);
        s.inline = false;
        s
    })
}

/// Tags a browser shows as inline when nothing says otherwise. Unknown and custom
/// elements are inline too; `ua_defaults` and the UA sheet name the block ones.
pub fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "html"
            | "body"
            | "address"
            | "blockquote"
            | "center"
            | "dialog"
            | "div"
            | "figure"
            | "figcaption"
            | "footer"
            | "form"
            | "header"
            | "hr"
            | "legend"
            | "listing"
            | "main"
            | "p"
            | "plaintext"
            | "pre"
            | "search"
            | "xmp"
            | "article"
            | "aside"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "hgroup"
            | "nav"
            | "section"
            | "ul"
            | "ol"
            | "menu"
            | "dir"
            | "dl"
            | "dt"
            | "dd"
            | "details"
            | "summary"
            | "fieldset"
            | "li"
            | "optgroup"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "caption"
            | "col"
            | "colgroup"
            | "frameset"
            | "frame"
    )
}

/// The declarations the UA sheet and the presentational attributes give `el`, lowest
/// priority first.
/// The rules for a pseudo-element that has a box of its own in a control.
pub fn pseudo_decls(el: &ElementRef, pseudo: Pseudo) -> Vec<Decl<'static>> {
    // input_multiple_fields.css
    let boxes: &[(&'static str, &'static str)] = match pseudo {
        Pseudo::DateEdit => &[
            ("display", "inline-block"),
            ("flex", "1"),
            ("min-width", "0"),
            ("overflow", "hidden"),
        ],
        Pseudo::DateWrap => &[
            ("display", "inline-block"),
            ("padding", "1px 0"),
            ("white-space", "pre"),
        ],
        Pseudo::DateField(_) => &[("padding", "1px")],
        _ => &[],
    };
    if pseudo != Pseudo::Picker {
        return boxes
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
    }
    let e = el.value();
    let time = e
        .attr("type")
        .is_some_and(|t| t.eq_ignore_ascii_case("time"));
    let own = if time { CLOCK } else { CALENDAR };
    let hidden = e.attr("disabled").is_some() || e.attr("readonly").is_some();
    let hidden: &[_] = if hidden {
        &[("visibility", "hidden")]
    } else {
        &[]
    };
    let common = [
        ("display", "inline-block"),
        ("background-origin", "content-box"),
        ("background-repeat", "no-repeat"),
        ("background-size", "contain"),
    ];
    let all = common.iter().chain(own).chain(hidden);
    all.map(|(k, v)| ((*k).into(), (*v).into())).collect()
}

/// html.css's calendar_icon.svg and time_icon.svg.
const CALENDAR: &[(&str, &str)] = &[
    (
        "background-image",
        "url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='15' viewBox='0 0 24 24'%3E%3Cpath d='M20 3h-1V1h-2v2H7V1H5v2H4c-1.1 0-2 .9-2 2v16c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V5c0-1.1-.9-2-2-2zm0 18H4V8h16v13z'/%3E%3C/svg%3E\")",
    ),
    ("width", "1em"),
    ("height", "1em"),
    ("padding", "2px"),
];
const CLOCK: &[(&str, &str)] = &[
    (
        "background-image",
        "url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='14' height='14' viewBox='0 0 24 24'%3E%3Cpath d='M11.99 2C6.47 2 2 6.48 2 12s4.47 10 9.99 10C17.52 22 22 17.52 22 12S17.52 2 11.99 2zM12 20c-4.42 0-8-3.58-8-8s3.58-8 8-8 8 3.58 8 8-3.58 8-8 8z'/%3E%3Cpath d='M12.5 7H11v6l5.25 3.15.75-1.23-4.5-2.67z'/%3E%3C/svg%3E\")",
    ),
    ("width", "1.05em"),
    ("height", "1.05em"),
    ("margin-left", "8px"),
    ("padding", "3px"),
];

pub fn decls(el: &ElementRef) -> Vec<Decl<'static>> {
    let mut out = ua_sheet().matching_decls(el, Pseudo::None);
    hints(el, &mut out);
    out
}

/// "Rules for parsing a legacy colour value", enough for real pages: a bare hex triplet
/// gets its `#`.
fn legacy_color(v: &str) -> String {
    let v = v.trim();
    if (v.len() == 3 || v.len() == 6) && v.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{v}")
    } else {
        v.to_string()
    }
}

/// A dimension attribute (`width="80%"`, `height="20"`).
fn dimension(v: &str) -> Option<String> {
    let v = v.trim();
    let num: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if num.is_empty() {
        return None;
    }
    Some(if v[num.len()..].trim_start().starts_with('%') {
        format!("{num}%")
    } else {
        format!("{num}px")
    })
}

fn push(out: &mut Vec<Decl<'static>>, k: &str, v: String) {
    out.push((k.to_string().into(), v.into()));
}

fn hints(el: &ElementRef, out: &mut Vec<Decl<'static>>) {
    let e = el.value();
    let tag = e.name();
    let attr = |n: &str| e.attr(n);
    // html.css: [dir=rtl i] and [dir=ltr i]
    match attr("dir")
        .map(|d| d.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("rtl") => push(out, "direction", "rtl".into()),
        Some("ltr") => push(out, "direction", "ltr".into()),
        // dir=auto: the direction of the first strong character in the text
        Some("auto") => {
            let rtl = el.text().flat_map(|t| t.chars()).find_map(|c| {
                if crate::layout2::tree::is_rtl(c) {
                    Some(true)
                } else if c.is_alphabetic() {
                    Some(false)
                } else {
                    None
                }
            });
            push(
                out,
                "direction",
                if rtl == Some(true) { "rtl" } else { "ltr" }.into(),
            );
        }
        _ => {}
    }
    // the page lays an <svg> out and paints its box: its presentation attributes are CSS
    if tag == "svg" {
        let sizes = |k: &str| matches!(k, "width" | "height");
        for (k, v) in e
            .attrs()
            .filter(|(k, _)| sizes(k) || crate::svg::hints_box(k))
        {
            let bare = (sizes(k) || matches!(k, "font-size" | "letter-spacing"))
                && v.trim().parse::<f32>().is_ok();
            push(
                out,
                k,
                if bare {
                    format!("{v}px")
                } else {
                    v.to_string()
                },
            );
        }
    }
    if let Some(c) = attr("bgcolor")
        && matches!(
            tag,
            "body" | "table" | "tr" | "td" | "th" | "tbody" | "thead" | "tfoot"
        )
    {
        push(out, "background-color", legacy_color(c));
    }
    if tag == "body" {
        if let Some(c) = attr("text") {
            push(out, "color", legacy_color(c));
        }
        if let Some(b) = attr("background") {
            push(out, "background-image", format!("url(\"{b}\")"));
        }
        for (a, side) in [
            ("marginwidth", "left"),
            ("marginwidth", "right"),
            ("leftmargin", "left"),
            ("marginheight", "top"),
            ("marginheight", "bottom"),
            ("topmargin", "top"),
        ] {
            if let Some(d) = attr(a).and_then(dimension) {
                push(out, &format!("margin-{side}"), d);
            }
        }
    }
    if matches!(
        tag,
        "table"
            | "td"
            | "th"
            | "col"
            | "img"
            | "hr"
            | "iframe"
            | "embed"
            | "object"
            | "video"
            | "pre"
    ) && let Some(d) = attr("width").and_then(dimension)
    {
        push(out, "width", d);
    }
    if matches!(
        tag,
        "table" | "td" | "th" | "tr" | "img" | "iframe" | "embed" | "object" | "video"
    ) && let Some(d) = attr("height").and_then(dimension)
    {
        push(out, "height", d);
    }
    // align: text alignment on blocks and cells, centering for tables
    if let Some(a) = attr("align").map(|a| a.trim().to_ascii_lowercase()) {
        match tag {
            "table" if a == "center" => {
                push(out, "margin-left", "auto".into());
                push(out, "margin-right", "auto".into());
            }
            // HTML maps align=left|right on images, tables and embeds to float
            "table" | "img" | "iframe" | "embed" | "object" | "video"
                if a == "left" || a == "right" =>
            {
                push(out, "float", a.clone());
            }
            "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "td" | "th" | "tr"
            | "tbody" | "thead" | "tfoot" | "caption" | "legend" => {
                let v = match a.as_str() {
                    "center" | "middle" => "-webkit-center",
                    "left" => "-webkit-left",
                    "right" => "-webkit-right",
                    "justify" => "justify",
                    _ => "",
                };
                if !v.is_empty() {
                    push(out, "text-align", v.into());
                }
            }
            _ => {}
        }
    }
    if let Some(v) = attr("valign").map(|v| v.trim().to_ascii_lowercase())
        && matches!(
            tag,
            "td" | "th" | "tr" | "tbody" | "thead" | "tfoot" | "col"
        )
    {
        push(out, "vertical-align", v);
    }
    if matches!(tag, "ol" | "ul" | "li")
        && let Some(t) = attr("type")
    {
        let style = match t {
            "1" => "decimal".into(),
            "a" => "lower-alpha".into(),
            "A" => "upper-alpha".into(),
            "i" => "lower-roman".into(),
            "I" => "upper-roman".into(),
            t => t.to_ascii_lowercase(),
        };
        push(out, "list-style-type", style);
    }
    if matches!(tag, "td" | "th") && attr("nowrap").is_some() {
        push(out, "white-space", "nowrap".into());
    }
    if tag == "font" {
        if let Some(c) = attr("color") {
            push(out, "color", legacy_color(c));
        }
        if let Some(f) = attr("face") {
            push(out, "font-family", f.to_string());
        }
        if let Some(s) = attr("size") {
            // HTMLFontElement::CssValueFromFontSizeNumber
            let s = s.trim();
            let n: i32 = s.trim_start_matches(['+', '-']).parse().unwrap_or(3);
            let n = if s.starts_with('+') {
                3 + n
            } else if s.starts_with('-') {
                3 - n
            } else {
                n
            };
            let kw = [
                "x-small",
                "x-small",
                "small",
                "medium",
                "large",
                "x-large",
                "xx-large",
                "xxx-large",
            ];
            push(out, "font-size", kw[n.clamp(1, 7) as usize].into());
        }
    }
    // <table border bordercolor>: carved around it and its cells, solid with a color
    let border = |table: &ElementRef, width: Option<f32>, style: &str| {
        let e = table.value();
        let own = e.attr("border")?.trim().parse().unwrap_or(1.);
        let color = e.attr("bordercolor").map(legacy_color);
        let style = color.as_ref().map_or(style, |_| "solid");
        let w: f32 = width.unwrap_or(own);
        (own > 0.).then(|| format!("{w}px {style} {}", color.unwrap_or_default()))
    };
    if tag == "table" {
        if let Some(b) = border(el, None, "outset") {
            push(out, "border", b);
        }
        if let Some(s) = attr("cellspacing").and_then(dimension) {
            push(out, "border-spacing", s);
        }
    }
    // a cell takes its table's cellpadding and border
    if matches!(tag, "td" | "th")
        && let Some(table) = el
            .ancestors()
            .filter_map(ElementRef::wrap)
            .find(|a| a.value().name() == "table")
    {
        if let Some(p) = table.value().attr("cellpadding").and_then(dimension) {
            push(out, "padding", p);
        }
        if let Some(b) = border(&table, Some(1.), "inset") {
            push(out, "border", b);
        }
    }
    if tag == "hr" {
        let gray = || attr("noshade").map(|_| "rgb(128, 128, 128)".to_string());
        if let Some(c) = attr("color").map(legacy_color).or_else(gray) {
            push(out, "border-style", "solid".into());
            push(out, "border-color", c.clone());
            push(out, "background-color", c);
        }
        match attr("size").and_then(|s| s.trim().parse::<i32>().ok()) {
            Some(size) if size > 1 => push(out, "height", format!("{}px", size - 2)),
            Some(_) => push(out, "border-bottom-width", "0px".into()),
            None => {}
        }
        match attr("align")
            .map(|a| a.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("left") => push(out, "margin-left", "0px".into()),
            Some("right") => push(out, "margin-right", "0px".into()),
            _ => {}
        }
    }
    if tag == "img"
        && let Some(b) = attr("border").and_then(dimension)
    {
        push(out, "border", format!("{b} solid"));
    }
}
