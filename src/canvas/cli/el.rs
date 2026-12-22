//! The element commands of `arakun canvas`: `find`, `el`, `set`, `mv-el`, `rm-el`,
//! `dup-el` and the crop
//! of `shot --el`. They lay the frame out here with lienzo, as the Canvas tab does, find
//! elements by their path (`1.0.2`, child indices from `<html>`) and change them with the
//! tab's edits (`canvas::element`), sent as one `patch_html` of exactly the bytes they
//! change.

use std::sync::Arc;

use lienzo::embed::{Edit, NodeRef, Page, source};
use rayon::prelude::*;
use serde_json::{Value, json};

use super::{
    Args, Ctx, Fail, For, Res, canvas_id, canvas_state, client, fetch_frame, find_page, parse,
    undrawn,
};
use crate::canvas::element::{self, Session};
use crate::canvas::props::{self, Kind};
use crate::canvas::query::{self, Selector, fmt_path};

/// This group's lines in `arakun canvas --help`, under "Elements".
pub(super) const HELP: &str =
    "  find <frame> <text> | --css SEL     path tag#id.class x,y wxh \"own text\"
  find --canvas C [--page P] <text>   every frame of it: frame:path …
  el <frame> <path> [--styles key|box|text|all] [--full]
                                      its HTML and computed styles
  set <frame> <path…> [--style p=v]… [--text T] [--attr n=v]…
                                      one patch; prints the new lines
  mv-el <frame> <path> --into <path> [--index N]
                                      move it in the HTML; prints its new path
  rm-el <frame> <path…>               remove them from the HTML, in one patch
  dup-el <frame> <path>               copy it after itself; prints the copy
  e.g. find F 'Sign in', then: set F 1.0.5 --style color=#f00
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "find",
        "arakun canvas find <frame> <text> [--limit N] [--canvas C]\n\
arakun canvas find <frame> --css SELECTOR [--limit N] [--canvas C]\n\
arakun canvas find --canvas C [--page P] <text> | --css SELECTOR [--limit N]\n  \
Elements whose own text holds <text> (any case), or that SELECTOR matches, in\n  \
document order; one line each: path tag#id.class x,y wxh \"text\". The path\n  \
(1.0.2: child indices from <html>) is what el, set, mv-el and shot --el take;\n  \
edits to style or text keep it. Selectors: tag * .class #id [attr] [attr=v]\n  \
(^= $= *= ~=) :first-child :last-child :only-child :nth-child(an+b|odd|even),\n  \
descendant (space), child (>) and lists (,). x,y wxh is the border box in the\n  \
frame's px. With --canvas and no frame, every HTML frame (of page P) is\n  \
searched and lines start with frame:path. 20 lines by default (--limit 0: all).\n  \
Nothing found exits 1.\n",
    ),
    (
        "el",
        "arakun canvas el <frame> <path> [--styles key|box|text|all] [--full] [--canvas C]\n  \
The element's line (as find prints it), its HTML as the frame has it (cut at\n  \
2000 bytes unless --full) and computed styles as prop:value. key (default): the\n  \
usual ones, initial values left out; box: layout; text: type; all: everything.\n  \
Colors print as hex.\n",
    ),
    (
        "set",
        "arakun canvas set <frame> <path…> [--style prop=value]… [--text T]\n                  \
[--attr name=value | --attr name=]… [--canvas C]\n\
arakun canvas set <frame>:<path>… [same flags]\n  \
Changes the elements at the paths (from find) in one patch_html of exactly\n  \
the bytes it changes: --style sets a declaration of the inline style (an\n  \
empty value removes it; a bare number is px for lengths, hex needs no #),\n  \
--text replaces the element's text (only an element without child\n  \
elements; a newline is a <br>), --attr sets an attribute (name= removes it).\n  \
Every path gets the same changes; frame:path targets may span frames of one\n  \
canvas, in one batch. Prints each element's new line with the computed value\n  \
of each property set (an inline style a stylesheet !important beats shows\n  \
here), then the seq. Paths stay valid after it.\n",
    ),
    (
        "mv-el",
        "arakun canvas mv-el <frame> <path> --into <path> [--index N] [--canvas C]\n  \
Moves the element's HTML into the element at --into, before its child N\n  \
(counted from 0 as they are now; default: after the last), as one patch. HTML\n  \
rules apply as when dragging in the Canvas tab: no block in a paragraph, list\n  \
items only in lists, nothing into itself. Prints the element's line at its new\n  \
path, then the seq. Other paths after it in the old or new parent shift.\n",
    ),
    (
        "rm-el",
        "arakun canvas rm-el <frame> <path…> [--canvas C]\n\
arakun canvas rm-el <frame>:<path>… [--canvas C]\n  \
Removes the elements' HTML (with their line when one is alone on it) in one\n  \
patch, as Delete does in the Canvas tab; what is inside one goes with it. Prints\n  \
the line each had, then the seq. Later siblings' paths drop by one.\n",
    ),
    (
        "dup-el",
        "arakun canvas dup-el <frame> <path> [--canvas C]\n  \
Puts a copy of the element's HTML right after it (on its own line when the\n  \
element has one) in one patch, as Ctrl+D does in the Canvas tab. Prints the\n  \
copy's line at its path, then the seq. Later siblings' paths grow by one.\n",
    ),
];

/// The most of an element's HTML `el` prints without `--full`.
const OUTER_MAX: usize = 2000;
/// The longest text snippet on a line.
const SNIPPET: usize = 40;
/// Lines `find` prints without `--limit`.
const LIMIT: usize = 20;

/// What the server's frames resolve relative URLs against, as in the app.
fn base_url() -> String {
    format!("{}/", client::base_url())
}

/// `html` laid out at `w`×`h` for the element tools; an error instead of a crash when
/// lienzo chokes on it.
pub(super) fn open(id: &str, html: &str, w: f64, h: f64) -> Res<Session> {
    let base = base_url();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Session::open(
            id.to_string(),
            Arc::from(html),
            w.ceil() as u32,
            h.ceil() as u32,
            Some(&base),
            1.,
            0.,
        )
    }))
    .map_err(|_| Fail::Msg(format!("lienzo could not lay out frame {id} (it panicked)")))
}

/// A frame from the server, laid out.
pub(super) struct Laid {
    pub canvas: String,
    pub info: client::FrameInfo,
    pub session: Session,
}

impl Laid {
    fn page(&self) -> &Page {
        self.session.page()
    }

    /// The element at `path`, or an error that says how to find one.
    fn node(&self, path: &[u32]) -> Res<NodeRef> {
        self.page().node_at_path(path).ok_or_else(|| {
            Fail::Msg(format!(
                "no element at {} in frame {}; `arakun canvas find {} <text>` prints paths",
                fmt_path(path),
                self.info.id,
                self.info.id
            ))
        })
    }
}

pub(super) fn lay_out<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    a: &Args,
    use_: For,
) -> Res<Laid> {
    let canvas = match a.val("--canvas") {
        Some(c) => Some(canvas_id(ctx, c)?),
        None => None,
    };
    let f = fetch_frame(ctx, frame, canvas.as_deref(), use_)?.value;
    if f.info.kind == "scene" {
        return Err(Fail::Msg(format!(
            "{frame} is a scene frame; elements are in HTML frames only"
        )));
    }
    let session = open(&f.info.id, &f.source, f.info.w, f.info.h)?;
    Ok(Laid {
        canvas: f.canvas,
        info: f.info,
        session,
    })
}

/// A path argument, or a usage error for `cmd`.
fn need_path(cmd: &'static str, s: &str) -> Res<Vec<u32>> {
    query::parse_path(s).ok_or_else(|| {
        Fail::Usage(
            cmd,
            format!("{s}: a path is child indices like 1.0.2, as `find` prints them"),
        )
    })
}

/// `F:1.0.2` (as `find --canvas` prints it) as the frame and the path.
fn split_target(s: &str) -> Option<(&str, Vec<u32>)> {
    let (frame, path) = s.split_once(':')?;
    Some((frame, query::parse_path(path)?)).filter(|(f, _)| !f.is_empty())
}

// ── one element as a line ───────────────────────────────────────────────────

/// What a line says about an element.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hit {
    pub path: Vec<u32>,
    pub tag: String,
    pub label: String,
    /// Its border box in the frame's CSS px; None when it has no box.
    pub rect: Option<[f32; 4]>,
    pub text: String,
}

impl Hit {
    pub fn of(page: &Page, n: NodeRef) -> Hit {
        Hit {
            path: page.path(n),
            tag: page.tag(n).to_string(),
            label: query::label(page, n),
            rect: page.boxes(n).map(|b| b.border.bounds()),
            text: query::own_text(page, n),
        }
    }

    /// `path  tag#id.class  x,y wxh  "text"`, the path after `prefix` (a frame and `:`).
    pub fn line(&self, prefix: &str) -> String {
        let rect = match self.rect {
            Some([x, y, w, h]) => format!(
                "{},{} {}x{}",
                x.round() as i64,
                y.round() as i64,
                w.round() as i64,
                h.round() as i64
            ),
            None => "hidden".into(),
        };
        let mut out = format!("{prefix}{}  {}  {rect}", fmt_path(&self.path), self.label);
        if !self.text.is_empty() {
            let t = match self.text.char_indices().nth(SNIPPET) {
                Some((i, _)) => format!("{}…", &self.text[..i]),
                None => self.text.clone(),
            };
            out.push_str(&format!("  \"{t}\""));
        }
        out
    }

    pub fn json(&self, frame: Option<&str>) -> Value {
        let mut v = json!({
            "path": fmt_path(&self.path),
            "label": self.label,
            "tag": self.tag,
            "box": self.rect.map(|r| r.map(|x| (x as f64 * 100.).round() / 100.)),
            "text": self.text,
        });
        if let Some(f) = frame {
            v["frame"] = json!(f);
        }
        v
    }
}

// ── find ────────────────────────────────────────────────────────────────────

/// A frame's hits (the frame named when searching a canvas).
type Group = (Option<String>, Vec<Hit>);
/// The hits a frame printed, and how many there were.
type Found = (Vec<Hit>, usize);

enum Query {
    Text(String),
    Css(Selector),
}

impl Query {
    fn run(&self, page: &Page) -> Vec<NodeRef> {
        match self {
            Query::Text(t) => query::find_text(page, t),
            Query::Css(s) => query::find_css(page, s),
        }
    }

    /// Whether a frame's source can hold a match at all: a cheap test before laying it
    /// out. Text with characters HTML escapes is not tested.
    fn may_match(&self, source: &str) -> bool {
        match self {
            Query::Text(t) if !t.contains(['&', '<', '>', '"', '\'']) => {
                let low = source.to_lowercase();
                t.to_lowercase().split_whitespace().all(|w| low.contains(w))
            }
            _ => true,
        }
    }

    fn describe(&self) -> String {
        match self {
            Query::Text(t) => format!("text \"{t}\""),
            Query::Css(_) => "the selector".into(),
        }
    }
}

fn need_limit(cmd: &'static str, a: &Args) -> Res<usize> {
    match a.val("--limit") {
        Some(s) => s
            .parse::<usize>()
            .map(|n| if n == 0 { usize::MAX } else { n })
            .map_err(|_| Fail::Usage(cmd, format!("--limit {s}: a count (0: all)"))),
        None => Ok(LIMIT),
    }
}

pub(super) fn find<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "find",
        args,
        &["--css", "--limit", "--canvas", "--page"],
        &[],
    )?;
    let limit = need_limit("find", &a)?;
    let css = a
        .val("--css")
        .map(|s| Selector::parse(s).map_err(|e| Fail::Usage("find", e)))
        .transpose()?;
    let (frame, q) = match (css, a.pos.as_slice()) {
        (Some(sel), [frame]) => (Some(frame.clone()), Query::Css(sel)),
        (Some(sel), []) => (None, Query::Css(sel)),
        (None, [frame, text]) => (Some(frame.clone()), Query::Text(text.clone())),
        (None, [text]) => (None, Query::Text(text.clone())),
        _ => return Err(Fail::Usage("find", String::new())),
    };
    if let Query::Text(t) = &q
        && t.trim().is_empty()
    {
        return Err(Fail::Usage("find", "the text can't be empty".into()));
    }
    let Some(frame) = frame else {
        let Some(canvas) = a.val("--canvas").map(str::to_string) else {
            return Err(Fail::Usage(
                "find",
                "find <frame> <text>, or --canvas C to search every frame".into(),
            ));
        };
        return find_in_canvas(ctx, &canvas, a.val("--page"), &q, limit);
    };
    if a.val("--page").is_some() {
        return Err(Fail::Usage(
            "find",
            "--page goes with --canvas C and no frame".into(),
        ));
    }
    let laid = lay_out(ctx, &frame, &a, For::Read)?;
    let page = laid.page();
    let found = q.run(page);
    if found.is_empty() {
        return Err(Fail::Msg(format!(
            "nothing in frame {frame} matches {}",
            q.describe()
        )));
    }
    let hits: Vec<Hit> = found
        .iter()
        .take(limit)
        .map(|&n| Hit::of(page, n))
        .collect();
    print_hits(ctx, &[(None, hits)], found.len())
}

/// Lines (or a JSON array) for the hits of each frame, and a last line when `total`
/// is more than were printed.
fn print_hits<W: std::io::Write>(ctx: &mut Ctx<W>, groups: &[Group], total: usize) -> Res {
    let shown: usize = groups.iter().map(|(_, h)| h.len()).sum();
    if ctx.json {
        let all: Vec<Value> = groups
            .iter()
            .flat_map(|(f, hits)| hits.iter().map(move |h| h.json(f.as_deref())))
            .collect();
        return ctx.json(&json!({"elements": all, "total": total}));
    }
    let mut out = String::new();
    for (f, hits) in groups {
        let prefix = f.as_ref().map(|f| format!("{f}:")).unwrap_or_default();
        for h in hits {
            out.push_str(&h.line(&prefix));
            out.push('\n');
        }
    }
    if total > shown {
        out.push_str(&format!("… {} more; --limit 0 prints all\n", total - shown));
    }
    ctx.print(&out)
}

fn find_in_canvas<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    canvas: &str,
    page: Option<&str>,
    q: &Query,
    limit: usize,
) -> Res {
    let state = canvas_state(ctx, canvas)?.value;
    let page = page.map(|p| find_page(&state, p)).transpose()?;
    let frames: Vec<&client::FrameInfo> = state
        .frames
        .iter()
        .filter(|f| f.kind != "scene" && page.is_none_or(|p| f.page == p.id))
        .collect();
    let ids: Vec<String> = frames.iter().map(|f| f.id.clone()).collect();
    let sources = ctx.client()?.frame_sources(&state.id, &ids)?;
    let work: Vec<(&client::FrameInfo, &str)> = frames
        .iter()
        .filter_map(|f| {
            let s = sources.iter().find(|s| s.id == f.id)?;
            q.may_match(&s.source).then_some((*f, s.source.as_str()))
        })
        .collect();
    // Each frame laid out on its own thread: the pages never leave it, only the lines.
    let results: Vec<(String, Res<Found>)> = work
        .par_iter()
        .map(|(f, source)| {
            let r = open(&f.id, source, f.w, f.h).map(|s| {
                let page = s.page();
                let found = q.run(page);
                let hits = found
                    .iter()
                    .take(limit)
                    .map(|&n| Hit::of(page, n))
                    .collect();
                (hits, found.len())
            });
            (f.id.clone(), r)
        })
        .collect();
    let mut groups = Vec::new();
    let (mut total, mut shown) = (0, 0);
    for (id, r) in results {
        match r {
            Ok((hits, n)) => {
                total += n;
                let room = limit.saturating_sub(shown);
                let hits: Vec<_> = hits.into_iter().take(room).collect();
                shown += hits.len();
                if !hits.is_empty() {
                    groups.push((Some(id), hits));
                }
            }
            Err(e) => eprintln!("arakun canvas find: skipped frame {id}: {e:?}"),
        }
    }
    if total == 0 {
        return Err(Fail::Msg(format!(
            "nothing in the {} frames of {} matches {}",
            frames.len(),
            state.name,
            q.describe()
        )));
    }
    print_hits(ctx, &groups, total)
}

// ── el ──────────────────────────────────────────────────────────────────────

/// The properties `el` prints by default, left out when they hold their initial value.
const KEY_STYLES: &[&str] = &[
    "display",
    "position",
    "width",
    "height",
    "margin",
    "padding",
    "gap",
    "flex-direction",
    "justify-content",
    "align-items",
    "color",
    "background-color",
    "background-image",
    "font-family",
    "font-size",
    "font-weight",
    "line-height",
    "text-align",
    "border-width",
    "border-color",
    "border-radius",
    "box-shadow",
    "opacity",
];

const BOX_STYLES: &[&str] = &[
    "display",
    "position",
    "width",
    "height",
    "box-sizing",
    "margin",
    "padding",
    "gap",
    "flex-direction",
    "flex-wrap",
    "justify-content",
    "align-items",
    "align-self",
    "flex",
    "border-width",
    "border-style",
    "border-color",
    "border-radius",
    "overflow",
    "z-index",
];

const TEXT_STYLES: &[&str] = &[
    "color",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "line-height",
    "letter-spacing",
    "text-align",
    "text-transform",
    "white-space",
    "text-shadow",
];

/// Whether a computed value is the initial one, so the default list leaves it out.
fn initial(prop: &str, v: &str) -> bool {
    let zero = |v: &str| v.split_whitespace().all(|p| p == "0px" || p == "0");
    match prop {
        "margin" | "padding" | "border-width" | "border-radius" => zero(v),
        "opacity" => v == "1",
        "position" => v == "static",
        "text-align" => v == "start",
        "flex-direction" => v == "row",
        "background-color" => props::parse_color(v).is_some_and(|c| c[3] == 0),
        "gap" => v == "normal" || zero(v),
        "justify-content" | "align-items" | "line-height" => v == "normal",
        "background-image" | "box-shadow" => v == "none",
        _ => false,
    }
}

/// A computed color (or four) as hex: `#ffb547` reads shorter than `rgb(255, 181, 71)`.
fn short_color(v: &str) -> String {
    let s = props::sides(v);
    let hex = s.map(|c| props::shown(Kind::Color, &c));
    if hex.iter().all(|h| *h == hex[0]) {
        hex[0].clone()
    } else {
        hex.join(" ")
    }
}

/// The computed styles `group` names (key, box, text or all), as (property, value).
fn styles(page: &Page, n: NodeRef, group: &str) -> Vec<(&'static str, String)> {
    let computed = page.computed(n);
    let pick: Option<&[&str]> = match group {
        "box" => Some(BOX_STYLES),
        "text" => Some(TEXT_STYLES),
        "all" => None,
        _ => Some(KEY_STYLES),
    };
    let no_border = computed
        .iter()
        .any(|(k, v)| *k == "border-width" && initial(k, v));
    let mut out: Vec<(&'static str, String)> = match pick {
        None => computed,
        Some(list) => list
            .iter()
            .filter_map(|p| computed.iter().find(|(k, _)| k == p).cloned())
            .collect(),
    };
    if group == "key" {
        out.retain(|(k, v)| !initial(k, v) && !(*k == "border-color" && no_border));
    }
    for (k, v) in &mut out {
        *v = short_value(k, v);
    }
    out
}

/// A computed value as `el` and `set` print it: colors as hex, lengths to a tenth of
/// a px (`56.8px`, not `56.797px`).
fn short_value(prop: &str, v: &str) -> String {
    if prop.ends_with("color") {
        return short_color(v);
    }
    if !v.contains("px") {
        return v.to_string();
    }
    v.split(' ')
        .map(|w| {
            let (body, tail) = w.find("px").map_or((w, ""), |i| (&w[..i], &w[i..]));
            match body.parse::<f32>() {
                Ok(n) if body.contains('.') => {
                    format!("{}{tail}", props::num((n * 10.).round() / 10.))
                }
                _ => w.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `prop:value` pairs two spaces apart, wrapped near 100 columns.
fn style_block(styles: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut line = String::new();
    for (k, v) in styles {
        let item = format!("{k}:{v}");
        if !line.is_empty() && line.len() + 2 + item.len() > 100 {
            out.push_str(&line);
            out.push('\n');
            line.clear();
        }
        if !line.is_empty() {
            line.push_str("  ");
        }
        line.push_str(&item);
    }
    if !line.is_empty() {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// `outer` cut near `OUTER_MAX` bytes with a note of what was left out.
fn clip_outer(outer: &str, full: bool) -> String {
    if full || outer.len() <= OUTER_MAX {
        return outer.to_string();
    }
    let mut i = OUTER_MAX;
    while !outer.is_char_boundary(i) {
        i -= 1;
    }
    format!(
        "{}\n<!-- … {} more bytes; --full prints all -->",
        &outer[..i],
        outer.len() - i
    )
}

/// `<frame> <path>` or `<frame>:<path>` as the frame and the path.
fn frame_and_path(cmd: &'static str, pos: &[String]) -> Res<(String, Vec<u32>)> {
    match pos {
        [t] => split_target(t)
            .map(|(f, p)| (f.to_string(), p))
            .ok_or_else(|| Fail::Usage(cmd, format!("{t}: give <frame> <path>"))),
        [f, p] => Ok((f.clone(), need_path(cmd, p)?)),
        [] => Err(Fail::Usage(cmd, "which frame and element?".into())),
        _ => Err(Fail::Usage(cmd, "one frame and one path".into())),
    }
}

pub(super) fn el<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("el", args, &["--styles", "--canvas"], &["--full"])?;
    let (frame, path) = frame_and_path("el", &a.pos)?;
    let group = a.val("--styles").unwrap_or("key");
    if !matches!(group, "key" | "box" | "text" | "all") {
        return Err(Fail::Usage(
            "el",
            format!("--styles {group}: key, box, text or all"),
        ));
    }
    let laid = lay_out(ctx, &frame, &a, For::Read)?;
    let n = laid.node(&path)?;
    let page = laid.page();
    let outer = page
        .source(n)
        .map(|s| page.html()[s.outer()].to_string())
        .unwrap_or_default();
    let hit = Hit::of(page, n);
    let st = styles(page, n, group);
    if ctx.json {
        let mut v = hit.json(Some(&laid.info.id));
        v["html"] = json!(outer);
        v["styles"] = Value::Object(
            st.into_iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect(),
        );
        return ctx.json(&v);
    }
    let mut out = hit.line("");
    out.push('\n');
    if outer.is_empty() {
        out.push_str("(the parser implied this element: it has no HTML of its own)\n");
    } else {
        out.push_str(&clip_outer(&outer, a.has("--full")));
        out.push('\n');
    }
    out.push_str(&style_block(&st));
    ctx.print(&out)
}

// ── set ─────────────────────────────────────────────────────────────────────

/// What `set` changes on each element.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Changes {
    /// Declarations of the inline style, in order; an empty value removes one.
    pub styles: Vec<(String, String)>,
    pub text: Option<String>,
    /// Attributes; None removes one.
    pub attrs: Vec<(String, Option<String>)>,
}

impl Changes {
    /// The changes the flags of `set` ask for, values as the Canvas tab reads them.
    fn from_args(a: &Args) -> Result<Changes, String> {
        let mut out = Changes::default();
        for (name, v) in &a.vals {
            match *name {
                "--style" => {
                    let (prop, value) = v
                        .split_once(['=', ':'])
                        .ok_or_else(|| format!("--style {v}: expected prop=value"))?;
                    let prop = prop.trim().to_ascii_lowercase();
                    let body = prop
                        .strip_prefix("--")
                        .unwrap_or(prop.strip_prefix('-').unwrap_or(&prop));
                    if body.is_empty()
                        || !body.starts_with(|c: char| c.is_ascii_alphabetic())
                        || !body.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                    {
                        return Err(format!("--style {v}: {prop} is not a property name"));
                    }
                    let value = props::css(props::kind_of(&prop), value)
                        .ok_or_else(|| format!("--style {v}: a value can't hold ; {{ }} < or >"))?;
                    out.styles.push((prop, value));
                }
                "--text" => {
                    if out.text.is_some() {
                        return Err("one --text".into());
                    }
                    out.text = Some(v.clone());
                }
                "--attr" => {
                    let (attr, value) = v.split_once('=').ok_or_else(|| {
                        format!("--attr {v}: expected name=value (name= removes it)")
                    })?;
                    let attr = attr.trim().to_ascii_lowercase();
                    if attr.is_empty()
                        || !attr.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                        || !attr.chars().all(|c| {
                            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')
                        })
                    {
                        return Err(format!("--attr {v}: {attr} is not an attribute name"));
                    }
                    let value = (!value.is_empty()).then(|| value.to_string());
                    out.attrs.push((attr, value));
                }
                _ => {}
            }
        }
        if out.styles.is_empty() && out.text.is_none() && out.attrs.is_empty() {
            return Err("give --style prop=value, --text T or --attr name=value".into());
        }
        Ok(out)
    }

    /// The edits that make these changes to element `n` of `page`, as the Canvas tab
    /// makes them: the style as one new `style` attribute, each attribute, the text.
    pub fn edits(&self, page: &Page, n: NodeRef) -> Result<Vec<Edit>, String> {
        if page.source(n).is_none() {
            return Err("the parser implied it, so it has no HTML of its own to change".into());
        }
        let mut out = Vec::new();
        let style_attr = self.attrs.iter().rev().find(|(k, _)| k == "style");
        if !self.styles.is_empty() || style_attr.is_some() {
            let mut style = match style_attr {
                Some((_, v)) => v.clone().unwrap_or_default(),
                None => page.attr(n, "style").unwrap_or_default().to_string(),
            };
            for (prop, value) in &self.styles {
                style = source::set_declaration(&style, prop, value);
            }
            let value = (!style.trim().is_empty()).then_some(style.as_str());
            out.extend(page.set_attr(n, "style", value));
        }
        let mut seen: Vec<&str> = Vec::new();
        for (k, v) in self.attrs.iter().rev() {
            if k == "style" || seen.contains(&k.as_str()) {
                continue;
            }
            seen.push(k);
            out.extend(page.set_attr(n, k, v.as_deref()));
        }
        if let Some(text) = &self.text {
            let tag = page.tag(n);
            if source::is_void(tag) {
                return Err(format!("a <{tag}> holds no text"));
            }
            if !page.children(n).iter().all(|&c| page.tag(c) == "br") {
                return Err(
                    "it holds other elements; set the text of the one that holds it (find prints their paths)"
                        .into(),
                );
            }
            out.extend(element::text_edit(page, n, text));
        }
        Ok(out)
    }

    /// The computed values of the properties set, to show what took effect.
    fn shown(&self, page: &Page, n: NodeRef) -> String {
        let computed = page.computed(n);
        let mut out = String::new();
        for (prop, _) in &self.styles {
            if let Some((k, v)) = computed.iter().find(|(k, _)| k == prop) {
                out.push_str(&format!("  {k}:{}", short_value(k, v)));
            }
        }
        out
    }
}

/// The edits for every target of a frame, refused when two of them touch the same
/// bytes (a text set on an element and a change inside it).
fn frame_edits(page: &Page, nodes: &[(Vec<u32>, NodeRef)], ch: &Changes) -> Res<Vec<Edit>> {
    let mut all: Vec<(&[u32], Edit)> = Vec::new();
    for (path, n) in nodes {
        let edits = ch
            .edits(page, *n)
            .map_err(|e| Fail::Msg(format!("{}: {e}", fmt_path(path))))?;
        all.extend(edits.into_iter().map(|e| (path.as_slice(), e)));
    }
    all.sort_by_key(|(_, e)| (e.range.start, e.range.end));
    for w in all.windows(2) {
        let ((pa, a), (pb, b)) = (&w[0], &w[1]);
        if a.range.end > b.range.start {
            return Err(Fail::Msg(if pa == pb {
                format!(
                    "{}: two of the changes touch the same HTML; make them in two calls",
                    fmt_path(pa)
                )
            } else {
                format!(
                    "the changes to {} and {} touch the same HTML (one is inside the other); make them in two calls",
                    fmt_path(pa),
                    fmt_path(pb)
                )
            }));
        }
    }
    Ok(all.into_iter().map(|(_, e)| e).collect())
}

/// The frames and paths `set` changes: `<frame> <path…>`, or `<frame>:<path>…` (as
/// `find --canvas` prints them), in order, a frame's paths together.
fn set_targets(cmd: &'static str, pos: &[String]) -> Res<Vec<(String, Vec<Vec<u32>>)>> {
    let mut out: Vec<(String, Vec<Vec<u32>>)> = Vec::new();
    let mut add = |frame: &str, path: Vec<u32>| match out.iter_mut().find(|(f, _)| f == frame) {
        Some((_, paths)) => {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        None => out.push((frame.to_string(), vec![path])),
    };
    match pos.first() {
        None => return Err(Fail::Usage(cmd, "which frame and elements?".into())),
        Some(first) if split_target(first).is_some() => {
            for t in pos {
                let (f, p) = split_target(t).ok_or_else(|| {
                    Fail::Usage(cmd, format!("{t}: give every target as <frame>:<path>"))
                })?;
                add(f, p);
            }
        }
        Some(frame) => {
            if pos.len() < 2 {
                return Err(Fail::Usage(
                    cmd,
                    "which element? give its path from find".into(),
                ));
            }
            for p in &pos[1..] {
                add(frame, need_path(cmd, p)?);
            }
        }
    }
    Ok(out)
}

/// A failed patch: what it means when the finds came from the frame a moment ago.
fn explain_patch(e: client::Error) -> Fail {
    match &e {
        client::Error::Op { code, .. } if code == "no_match" || code == "ambiguous" => {
            Fail::Msg("nothing changed: the frame changed while this ran; run it again".into())
        }
        client::Error::Conflict { .. } => Fail::Msg(
            "nothing changed: another client changed the frame meanwhile; run it again".into(),
        ),
        _ => Fail::Client(e),
    }
}

/// Lays `html`, the frame's edited HTML, out in place of what `laid` holds. Run before
/// the edit is sent: a failure here means nothing was written.
fn relayout(laid: &mut Laid, html: &str) -> Res {
    let (w, h) = (laid.info.w.ceil() as u32, laid.info.h.ceil() as u32);
    let html: Arc<str> = Arc::from(html);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        laid.session.apply(html, w, h, None, 0.)
    }))
    .map(|_| ())
    .map_err(|_| Fail::Msg("nothing changed: lienzo could not lay the edited frame out".into()))
}

pub(super) fn set<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "set",
        args,
        &["--style", "--text", "--attr", "--canvas"],
        &[],
    )?;
    let ch = Changes::from_args(&a).map_err(|e| Fail::Usage("set", e))?;
    let targets = set_targets("set", &a.pos)?;
    let prefixed = targets.len() > 1 || a.pos.first().is_some_and(|p| split_target(p).is_some());
    struct Planned {
        laid: Laid,
        nodes: Vec<(Vec<u32>, NodeRef)>,
        patch: Option<element::Patch>,
    }
    let mut plans = Vec::new();
    for (frame, paths) in &targets {
        let laid = lay_out(ctx, frame, &a, For::Write)?;
        if laid.info.locked {
            return Err(Fail::Msg(format!(
                "frame {frame} is locked; unlock it in the Canvas tab first"
            )));
        }
        let nodes = paths
            .iter()
            .map(|p| laid.node(p).map(|n| (p.clone(), n)))
            .collect::<Res<Vec<_>>>()?;
        let edits = frame_edits(laid.page(), &nodes, &ch)?;
        let patch = element::patch(laid.page().html(), &edits);
        plans.push(Planned { laid, nodes, patch });
    }
    let canvas = plans[0].laid.canvas.clone();
    if plans.iter().any(|p| p.laid.canvas != canvas) {
        return Err(Fail::Msg(
            "the frames are on different canvases; set them one canvas at a time".into(),
        ));
    }
    let ops: Vec<Value> = plans
        .iter()
        .filter_map(|p| {
            let patch = p.patch.as_ref()?;
            Some(
                client::Op::PatchHtml {
                    frame: p.laid.info.id.clone(),
                    edits: patch
                        .forward
                        .iter()
                        .map(|e| (e.find.clone(), e.replace.clone()))
                        .collect(),
                }
                .to_json(),
            )
        })
        .collect();
    // Lay the new HTML out before sending it, so a page lienzo can't lay out stops
    // the command with nothing written. Style, attribute and text edits keep every path.
    for p in &mut plans {
        if let Some(patch) = &p.patch {
            let (w, h) = (p.laid.info.w, p.laid.info.h);
            let look = patch
                .forward
                .iter()
                .any(|e| lienzo::embed::suspect(&e.replace));
            let before = look.then(|| undrawn::of(p.laid.page(), w, h));
            relayout(&mut p.laid, &patch.html)?;
            if let Some(before) = before {
                undrawn::warn(&undrawn::added(&before, undrawn::of(p.laid.page(), w, h)));
            }
        }
    }
    // One frame: refuse if it changed after the source read here.
    let base = (plans.len() == 1).then(|| plans[0].laid.info.rev);
    let applied = if ops.is_empty() {
        None
    } else {
        Some(
            ctx.client()?
                .submit(&canvas, &ops, base)
                .map_err(explain_patch)?,
        )
    };
    let mut lines = String::new();
    let mut elements = Vec::new();
    for p in &plans {
        let Planned { laid, nodes, .. } = p;
        let page = laid.page();
        let prefix = if prefixed {
            format!("{}:", laid.info.id)
        } else {
            String::new()
        };
        for (path, _) in nodes.iter() {
            let Some(n) = page.node_at_path(path) else {
                continue;
            };
            let hit = Hit::of(page, n);
            lines.push_str(&hit.line(&prefix));
            lines.push_str(&ch.shown(page, n));
            lines.push('\n');
            elements.push(hit.json(Some(&laid.info.id)));
        }
    }
    if ctx.json {
        return ctx.json(&json!({
            "seq": applied.as_ref().map(|a| a.value.seq),
            "changed": applied.is_some(),
            "elements": elements,
        }));
    }
    match &applied {
        Some(r) => lines.push_str(&format!("ok seq {}\n", r.value.seq)),
        None => lines.push_str("ok nothing to change\n"),
    }
    ctx.print(&lines)
}

// ── mv-el ───────────────────────────────────────────────────────────────────

/// The edits that move element `path` into `into` before its child at `index` (the
/// end when None), refused as a drag in the tab refuses it; with the path it lands at.
fn move_edits(
    page: &Page,
    path: &[u32],
    into: &[u32],
    index: Option<usize>,
) -> Result<(Vec<Edit>, Vec<u32>), String> {
    let n = page
        .node_at_path(path)
        .ok_or_else(|| format!("no element at {}", fmt_path(path)))?;
    let parent = page
        .node_at_path(into)
        .ok_or_else(|| format!("no element at {}", fmt_path(into)))?;
    if let Some(why) = element::drop_refusal(page, n, parent) {
        return Err(format!(
            "a <{}> can't go into the <{}> at {}: {why}",
            page.tag(n),
            page.tag(parent),
            fmt_path(into)
        ));
    }
    let count = page.children(parent).len();
    let index = index.unwrap_or(count);
    if index > count {
        return Err(format!(
            "--index {index}: the <{}> at {} has {count} children (0 to {count})",
            page.tag(parent),
            fmt_path(into)
        ));
    }
    let edits = page
        .move_node(n, parent, index)
        .ok_or("it can't move there: an element on the way has no HTML of its own")?;
    Ok((edits, element::moved_path(path, into, index)))
}

pub(super) fn mv_el<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("mv-el", args, &["--into", "--index", "--canvas"], &[])?;
    let (frame, path) = frame_and_path("mv-el", &a.pos)?;
    let into = a
        .val("--into")
        .ok_or_else(|| Fail::Usage("mv-el", "--into <path> is required".into()))
        .and_then(|p| need_path("mv-el", p))?;
    let index = a
        .val("--index")
        .map(|s| {
            s.parse::<usize>()
                .map_err(|_| Fail::Usage("mv-el", format!("--index {s}: a position from 0")))
        })
        .transpose()?;
    let mut laid = lay_out_unlocked(ctx, &frame, &a)?;
    laid.node(&path)?;
    laid.node(&into)?;
    let (edits, landed) = move_edits(laid.page(), &path, &into, index).map_err(Fail::Msg)?;
    let Some(patch) = element::patch(laid.page().html(), &edits) else {
        let line = Hit::of(laid.page(), laid.node(&path)?).line("");
        return ctx.print(&format!("{line}\nok already there\n"));
    };
    let seq = send_patch(ctx, &mut laid, &patch)?;
    let page = laid.page();
    let hit = page.node_at_path(&landed).map(|n| Hit::of(page, n));
    if ctx.json {
        return ctx.json(&json!({
            "seq": seq,
            "path": fmt_path(&landed),
            "element": hit.map(|h| h.json(Some(&laid.info.id))),
        }));
    }
    let line = hit.map_or_else(|| fmt_path(&landed), |h| h.line(""));
    ctx.print(&format!("{line}\nok seq {seq}\n"))
}

/// Lays the frame out as `patch` leaves it, then sends the patch, refused if the frame
/// changed after it was read; the seq it got. A page lienzo can't lay out stops it with
/// nothing written.
fn send_patch<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    laid: &mut Laid,
    patch: &element::Patch,
) -> Res<u64> {
    let op = client::Op::PatchHtml {
        frame: laid.info.id.clone(),
        edits: patch
            .forward
            .iter()
            .map(|e| (e.find.clone(), e.replace.clone()))
            .collect(),
    };
    relayout(laid, &patch.html)?;
    let r = ctx
        .client()?
        .submit(&laid.canvas, &[op.to_json()], Some(laid.info.rev))
        .map_err(explain_patch)?;
    Ok(r.value.seq)
}

/// A frame with elements to change, laid out; refused when it is locked.
fn lay_out_unlocked<W: std::io::Write>(ctx: &mut Ctx<W>, frame: &str, a: &Args) -> Res<Laid> {
    let laid = lay_out(ctx, frame, a, For::Write)?;
    if laid.info.locked {
        return Err(Fail::Msg(format!(
            "frame {frame} is locked; unlock it in the Canvas tab first"
        )));
    }
    Ok(laid)
}

// ── rm-el and dup-el ────────────────────────────────────────────────────────

pub(super) fn rm_el<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("rm-el", args, &["--canvas"], &[])?;
    let targets = set_targets("rm-el", &a.pos)?;
    let [(frame, paths)] = targets.as_slice() else {
        return Err(Fail::Usage("rm-el", "one frame at a time".into()));
    };
    let mut laid = lay_out_unlocked(ctx, frame, &a)?;
    let page = laid.page();
    let gone: Vec<Hit> = element::outermost(paths)
        .iter()
        .map(|p| laid.node(p).map(|n| Hit::of(page, n)))
        .collect::<Res<_>>()?;
    let edits = element::remove_edits(page, paths).map_err(Fail::Msg)?;
    let Some(patch) = element::patch(page.html(), &edits) else {
        return ctx.print("ok nothing to change\n");
    };
    let seq = send_patch(ctx, &mut laid, &patch)?;
    if ctx.json {
        let removed: Vec<Value> = gone.iter().map(|h| h.json(Some(&laid.info.id))).collect();
        return ctx.json(&json!({ "seq": seq, "removed": removed }));
    }
    let mut out: String = gone.iter().map(|h| h.line("") + "\n").collect();
    out.push_str(&format!("ok seq {seq}\n"));
    ctx.print(&out)
}

pub(super) fn dup_el<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("dup-el", args, &["--canvas"], &[])?;
    let (frame, path) = frame_and_path("dup-el", &a.pos)?;
    let mut laid = lay_out_unlocked(ctx, &frame, &a)?;
    laid.node(&path)?;
    let (edits, landed) =
        element::duplicate_edits(laid.page(), std::slice::from_ref(&path)).map_err(Fail::Msg)?;
    let landed = landed.into_iter().next().unwrap_or_default();
    let Some(patch) = element::patch(laid.page().html(), &edits) else {
        return ctx.print("ok nothing to change\n");
    };
    let seq = send_patch(ctx, &mut laid, &patch)?;
    let page = laid.page();
    let hit = page.node_at_path(&landed).map(|n| Hit::of(page, n));
    if ctx.json {
        return ctx.json(&json!({
            "seq": seq,
            "path": fmt_path(&landed),
            "element": hit.map(|h| h.json(Some(&laid.info.id))),
        }));
    }
    let line = hit.map_or_else(|| fmt_path(&landed), |h| h.line(""));
    ctx.print(&format!("{line}\nok seq {seq}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HTML: &str = "<body style='margin:0'>\
        <div class=bar style='display:flex;gap:8px;padding:10px'>\
        <span>Plan</span><button class='btn primary' style='color:#fff;background:#7c5cff;padding:4px 12px;border:0'>Upgrade</button></div>\
        <p id=note style='margin:0'>Hidden <b>bits</b></p></body>";

    fn session() -> Session {
        open("f", HTML, 400., 200.).unwrap()
    }

    #[test]
    fn a_hit_is_one_short_line() {
        let s = session();
        let p = s.page();
        let btn = query::find_text(p, "upgrade")[0];
        let h = Hit::of(p, btn);
        assert_eq!(fmt_path(&h.path), "1.0.1");
        let line = h.line("");
        assert!(line.starts_with("1.0.1  button.btn.primary  "), "{line}");
        assert!(line.ends_with("  \"Upgrade\""), "{line}");
        assert!(h.line("F1:").starts_with("F1:1.0.1  "));
        let long = Hit {
            text: "x".repeat(100),
            ..h.clone()
        };
        assert!(long.line("").ends_with("…\""));
        let hidden = Hit { rect: None, ..h };
        assert!(hidden.line("").contains("  hidden  "));
    }

    #[test]
    fn key_styles_leave_out_initial_values() {
        let s = session();
        let p = s.page();
        let btn = query::find_text(p, "upgrade")[0];
        let st = styles(p, btn, "key");
        let get = |k: &str| st.iter().find(|(p, _)| *p == k).map(|(_, v)| v.as_str());
        assert_eq!(get("color"), Some("#ffffff"));
        assert_eq!(get("background-color"), Some("#7c5cff"));
        assert_eq!(get("padding"), Some("4px 12px"));
        assert_eq!(get("margin"), None);
        assert_eq!(get("border-color"), None);
        assert_eq!(get("opacity"), None);
        let text = styles(p, btn, "text");
        assert!(text.iter().all(|(k, _)| TEXT_STYLES.contains(k)));
        assert!(styles(p, btn, "all").len() > st.len());
        let block = style_block(&st);
        assert!(block.lines().all(|l| l.len() <= 140), "{block}");
        assert!(block.contains("color:#ffffff"), "{block}");
    }

    #[test]
    fn values_print_short() {
        assert_eq!(short_value("width", "56.797px"), "56.8px");
        assert_eq!(short_value("padding", "8px 14.25px"), "8px 14.3px");
        assert_eq!(short_value("color", "rgb(255, 0, 0)"), "#ff0000");
        assert_eq!(
            short_value("font-family", "Inter, sans-serif"),
            "Inter, sans-serif"
        );
        assert!(initial("gap", "0px") && initial("gap", "normal") && !initial("gap", "8px"));
    }

    #[test]
    fn outer_html_is_clipped_with_a_note() {
        assert_eq!(clip_outer("<p>a</p>", false), "<p>a</p>");
        let big = format!("<p>{}</p>", "é".repeat(OUTER_MAX));
        let c = clip_outer(&big, false);
        assert!(
            c.len() < big.len() && c.contains("--full prints all"),
            "{}",
            c.len()
        );
        assert_eq!(clip_outer(&big, true), big);
    }

    #[test]
    fn targets_are_a_frame_and_a_path() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            frame_and_path("el", &s(&["F1", "1.0.2"])).unwrap(),
            ("F1".into(), vec![1, 0, 2])
        );
        assert_eq!(
            frame_and_path("el", &s(&["F1:1.0"])).unwrap(),
            ("F1".into(), vec![1, 0])
        );
        for bad in [
            &["F1"][..],
            &["F1", "x.y"],
            &[],
            &["a", "1", "2"],
            &[":1.0"],
        ] {
            assert!(
                matches!(frame_and_path("el", &s(bad)), Err(Fail::Usage("el", _))),
                "{bad:?}"
            );
        }
    }

    fn args(v: &[&str]) -> Args {
        let v: Vec<String> = v.iter().map(|x| x.to_string()).collect();
        parse("set", &v, &["--style", "--text", "--attr", "--canvas"], &[]).unwrap()
    }

    #[test]
    fn set_reads_styles_text_and_attributes() {
        let ch = Changes::from_args(&args(&[
            "--style",
            "color=f00",
            "--style",
            "padding: 8 16",
            "--style",
            "--accent=#fff",
            "--text",
            "Go",
            "--attr",
            "title=Hi",
            "--attr",
            "hidden=",
        ]))
        .unwrap();
        assert_eq!(
            ch.styles,
            vec![
                ("color".into(), "#f00".into()),
                ("padding".into(), "8px 16px".into()),
                ("--accent".into(), "#fff".into())
            ]
        );
        assert_eq!(ch.text.as_deref(), Some("Go"));
        assert_eq!(
            ch.attrs,
            vec![("title".into(), Some("Hi".into())), ("hidden".into(), None)]
        );
        for bad in [
            &["--style", "color"][..],
            &["--style", "co lor=red"],
            &["--style", "color=red;x:y"],
            &["--attr", "x"],
            &["--attr", "1x=2"],
            &["--text", "a", "--text", "b"],
            &[],
        ] {
            assert!(Changes::from_args(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn set_makes_one_exact_patch_that_finds_each_change_once() {
        // three identical buttons: the patch must change only the second
        let html = "<body><div><button class=b>Buy</button><button class=b>Buy</button><button class=b>Buy</button></div></body>";
        let s = open("f", html, 400., 200.).unwrap();
        let p = s.page();
        let second = p.node_at_path(&[1, 0, 1]).unwrap();
        let ch = Changes::from_args(&args(&[
            "--style",
            "color=#f00",
            "--style",
            "font-size=20",
            "--attr",
            "data-x=1",
            "--text",
            "Now",
        ]))
        .unwrap();
        let edits = frame_edits(p, &[(vec![1, 0, 1], second)], &ch).unwrap();
        let patch = element::patch(html, &edits).unwrap();
        assert!(
            patch
                .html
                .starts_with("<body><div><button class=b>Buy</button><button class=b "),
            "{}",
            patch.html
        );
        assert!(
            patch
                .html
                .ends_with(">Now</button><button class=b>Buy</button></div></body>"),
            "{}",
            patch.html
        );
        // applied in order, each find occurs once where it is applied
        let mut cur = html.to_string();
        for e in &patch.forward {
            assert_eq!(cur.matches(e.find.as_str()).count(), 1, "{e:?}");
            cur = cur.replacen(e.find.as_str(), &e.replace, 1);
        }
        assert_eq!(
            crate::canvas::model::apply_edits(html, &patch.forward).as_deref(),
            Ok(patch.html.as_str())
        );
        // the new page has the same paths, the first and last buttons untouched
        let s2 = open("f", &patch.html, 400., 200.).unwrap();
        let p2 = s2.page();
        let n = p2.node_at_path(&[1, 0, 1]).unwrap();
        assert_eq!(query::own_text(p2, n), "Now");
        assert_eq!(p2.attr(n, "data-x"), Some("1"));
        assert_eq!(
            short_color(&p2.computed_value(n, "color").unwrap()),
            "#ff0000"
        );
        assert_eq!(p2.computed_value(n, "font-size").as_deref(), Some("20px"));
        for i in [0, 2] {
            let b = p2.node_at_path(&[1, 0, i]).unwrap();
            assert_eq!(
                (p2.attr(b, "style"), query::own_text(p2, b).as_str()),
                (None, "Buy")
            );
        }
        assert!(ch.shown(p2, n).contains("color:#ff0000"));
    }

    #[test]
    fn set_applies_the_same_change_to_many_and_refuses_overlaps() {
        let html = "<body><ul><li>a</li><li>b</li></ul><p>x <b>y</b></p></body>";
        let s = open("f", html, 400., 200.).unwrap();
        let p = s.page();
        let at = |path: &[u32]| (path.to_vec(), p.node_at_path(path).unwrap());
        let ch = Changes::from_args(&args(&["--style", "color=blue"])).unwrap();
        let edits = frame_edits(p, &[at(&[1, 0, 0]), at(&[1, 0, 1])], &ch).unwrap();
        let out = element::patch(html, &edits).unwrap().html;
        assert_eq!(out.matches("style=\"color:blue\"").count(), 2, "{out}");
        // text on the list and a style on its item touch the same bytes
        let text = Changes::from_args(&args(&["--text", "z", "--style", "color=red"])).unwrap();
        let e = frame_edits(p, &[at(&[1, 0]), at(&[1, 0, 0])], &text).unwrap_err();
        assert!(
            matches!(&e, Fail::Msg(m) if m.contains("holds other elements")),
            "{e:?}"
        );
        let li_text = Changes::from_args(&args(&["--text", "z"])).unwrap();
        assert!(frame_edits(p, &[at(&[1, 0, 0])], &li_text).is_ok());
        // a paragraph with a <b> in it holds other elements
        assert!(frame_edits(p, &[at(&[1, 1])], &li_text).is_err());
    }

    #[test]
    fn set_targets_group_paths_by_frame() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            set_targets("set", &v(&["F", "1.0", "1.2", "1.0"])).unwrap(),
            vec![("F".to_string(), vec![vec![1, 0], vec![1, 2]])]
        );
        assert_eq!(
            set_targets("set", &v(&["A:1.0", "B:1", "A:1.1"])).unwrap(),
            vec![
                ("A".to_string(), vec![vec![1, 0], vec![1, 1]]),
                ("B".to_string(), vec![vec![1]])
            ]
        );
        for bad in [&[][..], &["F"], &["F", "x"], &["A:1.0", "1.1"]] {
            assert!(
                matches!(set_targets("set", &v(bad)), Err(Fail::Usage("set", _))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn mv_el_moves_where_html_allows_and_reports_the_new_path() {
        let html = "<body><div id=a><span>1</span><span>2</span></div>\
                    <ul id=l><li>x</li><li>y</li></ul><p id=p>text</p></body>";
        let s = open("f", html, 400., 300.).unwrap();
        let p = s.page();
        // the first span to the end of its div
        let (edits, landed) = move_edits(p, &[1, 0, 0], &[1, 0], None).unwrap();
        let out = element::patch(html, &edits).unwrap().html;
        assert!(
            out.contains("<div id=a><span>2</span><span>1</span></div>"),
            "{out}"
        );
        assert_eq!(landed, vec![1, 0, 1]);
        let moved = open("f", &out, 400., 300.).unwrap();
        let n = moved.page().node_at_path(&landed).unwrap();
        assert_eq!(query::own_text(moved.page(), n), "1");
        // the paragraph to the front of the body: the others shift down one
        let (edits, landed) = move_edits(p, &[1, 2], &[1], Some(0)).unwrap();
        let out = element::patch(html, &edits).unwrap().html;
        assert!(out.starts_with("<body><p id=p>text</p><div"), "{out}");
        assert_eq!(landed, vec![1, 0]);
        // a span into the list, a list item into the paragraph, the div into itself
        let why = |path: &[u32], into: &[u32]| move_edits(p, path, into, None).unwrap_err();
        assert!(why(&[1, 0, 0], &[1, 1]).contains("HTML doesn't allow"));
        assert!(why(&[1, 1, 0], &[1, 2]).contains("HTML doesn't allow"));
        assert!(why(&[1, 0], &[1, 0, 1]).contains("inside itself"));
        assert!(why(&[1, 0], &[0]).contains("body"));
        assert!(
            move_edits(p, &[1, 0, 0], &[1, 0], Some(9))
                .unwrap_err()
                .contains("--index 9")
        );
        // already where it is: no change
        let (edits, _) = move_edits(p, &[1, 0, 1], &[1, 0], None).unwrap();
        assert!(element::patch(html, &edits).is_none());
    }

    #[test]
    fn mv_el_needs_a_target() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for bad in [
            &["F", "1.0"][..],
            &["F", "1.0", "--into", "x"],
            &["F", "1.0", "--into", "1", "--index", "-1"],
        ] {
            assert!(
                matches!(mv_el(&mut ctx, &v(bad)), Err(Fail::Usage("mv-el", _))),
                "{bad:?}"
            );
        }
        assert!(ctx.client.is_none());
    }

    #[test]
    fn rm_el_and_dup_el_need_targets_in_one_frame() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            out: Vec::new(),
            known: Default::default(),
        };
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for bad in [&[][..], &["F"], &["F", "x"], &["F:1.0", "G:1.1"]] {
            assert!(
                matches!(rm_el(&mut ctx, &v(bad)), Err(Fail::Usage("rm-el", _))),
                "{bad:?}"
            );
        }
        for bad in [&[][..], &["F"], &["F", "1.0", "1.1"], &["F", "x"]] {
            assert!(
                matches!(dup_el(&mut ctx, &v(bad)), Err(Fail::Usage("dup-el", _))),
                "{bad:?}"
            );
        }
        assert!(ctx.client.is_none());
    }

    #[test]
    fn a_cheap_test_skips_frames_without_the_text() {
        let q = Query::Text("Upgrade now".into());
        assert!(q.may_match("<b>UPGRADE</b> <i>now</i>"));
        assert!(!q.may_match("<b>Cancel</b>"));
        assert!(Query::Text("a & b".into()).may_match("nothing"));
        assert!(Query::Css(Selector::parse("p").unwrap()).may_match(""));
    }
}
