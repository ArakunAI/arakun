//! `new`, `put`, `edit`, `apply`, `mv`, `rm` and `dup`: the commands that change frames.

use std::io::{IsTerminal as _, Write as _};

use serde_json::Value;

use super::{
    Args, Ctx, Fail, For, Res, applied, canvas_id, canvas_state, fetch_frame, find_page,
    frame_canvas, learn, need_point, need_seq, need_size, num, one_pos, parse, parse_point,
    stdin_text, table,
};
use crate::canvas::client::{self, Applied, CanvasState, Op};

/// This group's lines in `arakun canvas --help`, under "Write".
pub(super) const HELP: &str = "  new <canvas> --name N --size WxH [--at x,y] [--page P]
                                      < frame.html | --empty
  put <frame> < frame.html            replace the HTML
  edit <frame> --find A --replace B [--find C --replace D …]
                                      find/replace pairs, all or nothing
  new, put, edit: a local file in src= or url() is uploaded and rewritten to
  /assets/<hash>.<ext>; unknown /assets/ URLs warn (--strict: fail)
  apply <ops.jsonl|-> [--canvas C]    a batch of ops in one transaction
  mv <frame> [--at x,y] [--size WxH] [--page P]
  rm <frame> [--yes]
  dup <frame…> [--at x,y | --offset dx,dy] [--name N] [--page P]
                                      copies; prints: id x,y wxh name
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "new",
        "arakun canvas new <canvas> --name N --size WxH [--at x,y] [--page P] [--strict]\n                   < frame.html | --empty\n  Adds an HTML frame; prints: id page x,y wxh seq.\n  The HTML comes on stdin; an empty stdin is an error. --empty makes a blank\n  frame instead and does not read stdin.\n  Without --at it goes right of the page's frames; without --page, on the first.\n  Pictures: see `put`.\n",
    ),
    (
        "put",
        "arakun canvas put <frame> [--canvas C] [--strict] < frame.html\n  Replaces the frame's HTML; prints the new seq.\n  Pictures (new, put and edit's --replace): a src=\"…\" or url(…) that names a file\n  here (absolute, ~/ or relative to the current folder) is uploaded, as `up`\n  does, and becomes /assets/<hash>.<ext>. A path that is no file, and an\n  /assets/ URL the server does not have, print a warning on stderr; --strict\n  makes any warning an error that changes nothing.\n  CSS that lienzo does not draw and fonts nobody brings are a warning too.\n",
    ),
    (
        "edit",
        "arakun canvas edit <frame> --find A --replace B [--find C --replace D …]\n                   [--canvas C] [--base SEQ] [--strict]\n  One patch_html with every pair, applied in order, all or nothing. Each find\n  must occur exactly once. --base SEQ: refuse if another client changed the\n  frame after SEQ. An empty --replace deletes. Pictures in --replace: see `put`.\n",
    ),
    (
        "apply",
        "arakun canvas apply <ops.jsonl|-> [--canvas C] [--base SEQ]\n  Ops, one JSON object per line (or a JSON array), in one transaction.\n  Prints: index op id per op, then the seq. Without --canvas, the canvas of\n  the first op's \"frame\". `arakun canvas guide ops` lists the ops.\n",
    ),
    (
        "mv",
        "arakun canvas mv <frame> [--at x,y] [--size WxH] [--page P] [--canvas C]\n  Moves, resizes and/or moves to another page, in one batch.\n",
    ),
    (
        "rm",
        "arakun canvas rm <frame> [--yes] [--canvas C]\n  Deletes a frame. Asks first; --yes skips that (required without a terminal).\n",
    ),
    (
        "dup",
        "arakun canvas dup <frame…> [--at x,y | --offset dx,dy] [--name N] [--page P]\n                  [--canvas C]\n  Copies frames (HTML or scene) in one batch; prints one line per copy:\n  id x,y wxh name. By default the copies go right of the frames level with them,\n  100 px apart, keeping their layout. --at: the copies' top-left. --offset: moved\n  by dx,dy. --name: the copy's name (one frame only; default \"<name> copy\").\n  --page: onto that page.\n",
    ),
];

/// Where a new frame goes when no --at is given: right of the page's frames, level
/// with the topmost, 100 px apart.
pub(super) fn next_spot(state: &CanvasState, page: &str) -> (f64, f64) {
    let frames: Vec<_> = state.frames.iter().filter(|f| f.page == page).collect();
    if frames.is_empty() {
        return (0., 0.);
    }
    let right = frames.iter().map(|f| f.x + f.w).fold(f64::MIN, f64::max);
    let top = frames.iter().map(|f| f.y).fold(f64::MAX, f64::min);
    ((right + 100.).round(), top)
}

/// The HTML for `new`: what was piped on stdin, or nothing with `--empty`, which
/// does not read stdin so an open but silent pipe cannot hang it.
fn new_html(empty: bool, stdin: impl FnOnce() -> Res<Option<String>>) -> Res<String> {
    if empty {
        return Ok(String::new());
    }
    stdin()?.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
        Fail::Usage(
            "new",
            "no HTML on stdin: pipe it in (< frame.html), or pass --empty for a blank frame".into(),
        )
    })
}

pub(super) fn new_frame<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "new",
        args,
        &["--name", "--size", "--at", "--page"],
        &["--strict", "--empty"],
    )?;
    let canvas = one_pos("new", &a, "canvas")?;
    let name = a
        .val("--name")
        .ok_or_else(|| Fail::Usage("new", "--name is required".into()))?
        .to_string();
    let (w, h) =
        need_size("new", &a)?.ok_or_else(|| Fail::Usage("new", "--size is required".into()))?;
    let at = need_point("new", &a)?;
    let html = new_html(a.has("--empty"), stdin_text)?;
    let html = super::images::ready(ctx, &html, a.has("--strict"))?;
    super::undrawn::check(&html, w, h, a.has("--strict"))?;
    let state = canvas_state(ctx, &canvas)?.value;
    let page = match a.val("--page") {
        Some(p) => find_page(&state, p)?.clone(),
        None => state
            .pages
            .first()
            .cloned()
            .ok_or_else(|| Fail::Msg(format!("{} has no pages", state.name)))?,
    };
    let (x, y) = at.unwrap_or_else(|| next_spot(&state, &page.id));
    let op = Op::CreateFrame {
        page: Some(page.id.clone()),
        name,
        x,
        y,
        w,
        h,
        html,
    };
    let r = ctx.client()?.apply(&state.id, &[op])?;
    let id = r
        .value
        .results
        .first()
        .and_then(|x| x.id.clone())
        .unwrap_or_default();
    if !id.is_empty() {
        ctx.known.add_frame(&id, &state.id);
    }
    if ctx.json {
        return ctx.json(&r.json);
    }
    ctx.print(&format!(
        "{id} page {} at {},{} {}x{} seq {}\n",
        page.id,
        num(x),
        num(y),
        num(w),
        num(h),
        r.value.seq
    ))
}

pub(super) fn put<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("put", args, &["--canvas"], &["--strict"])?;
    let frame = one_pos("put", &a, "frame")?;
    let html = stdin_text()?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Fail::Usage("put", "pipe the HTML on stdin: put <frame> < f.html".into()))?;
    let html = super::images::ready(ctx, &html, a.has("--strict"))?;
    // the frame's size is not known here; it only picks the @media rules
    super::undrawn::check(&html, 1440., 900., a.has("--strict"))?;
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let r = ctx
        .client()?
        .apply(&canvas, &[Op::SetHtml { frame, html }])?;
    applied(ctx, &r)
}

pub(super) fn edit<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "edit",
        args,
        &["--find", "--replace", "--canvas", "--base"],
        &["--strict"],
    )?;
    let frame = one_pos("edit", &a, "frame")?;
    let mut pairs = edit_pairs(&a).map_err(|e| Fail::Usage("edit", e))?;
    for (_, replace) in &mut pairs {
        *replace = super::images::ready(ctx, replace, a.has("--strict"))?;
    }
    let base = need_seq("edit", &a)?;
    let canvas = frame_canvas(ctx, &frame, &a)?;
    // Most edits bring nothing to look at: they are sent without reading the frame.
    if pairs.iter().any(|(_, r)| lienzo::embed::suspect(r)) {
        let f = fetch_frame(ctx, &frame, Some(&canvas), For::Write)?.value;
        // a find that does not match is the server's to explain
        if let Some(html) = patched(&f.source, &pairs) {
            super::undrawn::check_edit(&f.source, &html, f.info.w, f.info.h, a.has("--strict"))?;
        }
    }
    let op = Op::PatchHtml {
        frame: frame.clone(),
        edits: pairs.clone(),
    };
    let r = match ctx.client()?.submit(&canvas, &[op.to_json()], base) {
        Ok(r) => r,
        Err(e) => return Err(explain_edit(e, &frame, &pairs)),
    };
    if ctx.json {
        return ctx.json(&r.json);
    }
    let n = pairs.len();
    ctx.print(&format!(
        "ok {n} edit{} seq {}\n",
        if n == 1 { "" } else { "s" },
        r.value.seq
    ))
}

/// The find/replace pairs of `edit`, in order: every --find followed by its --replace.
fn edit_pairs(a: &Args) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    let mut find: Option<&str> = None;
    for (name, v) in &a.vals {
        match (*name, find) {
            ("--find", None) => {
                if v.is_empty() {
                    return Err("--find can't be empty".into());
                }
                find = Some(v);
            }
            ("--find", Some(_)) => return Err("each --find needs a --replace after it".into()),
            ("--replace", Some(f)) => {
                pairs.push((f.to_string(), v.clone()));
                find = None;
            }
            ("--replace", None) => return Err("--replace without a --find before it".into()),
            _ => {}
        }
    }
    if find.is_some() {
        return Err("the last --find has no --replace".into());
    }
    if pairs.is_empty() {
        return Err("give at least one --find A --replace B".into());
    }
    Ok(pairs)
}

/// A failed patch_html, with the find that failed and what to do about it.
fn explain_edit(e: client::Error, frame: &str, pairs: &[(String, String)]) -> Fail {
    let client::Error::Op {
        code,
        edit: Some(i),
        ..
    } = &e
    else {
        return Fail::Client(e);
    };
    let Some((find, _)) = pairs.get(*i) else {
        return Fail::Client(e);
    };
    let hint = match code.as_str() {
        "no_match" => format!(
            "check the exact text with: arakun canvas cat {frame} | grep -nF '{}'",
            snippet(find).chars().take(30).collect::<String>()
        ),
        "ambiguous" => "make that find longer so it occurs once".into(),
        _ => String::new(),
    };
    Fail::Msg(format!(
        "nothing changed: --find #{} ({code}): \"{}\"; {hint}",
        i + 1,
        snippet(find)
    ))
}

/// `source` with every pair applied in order, as the server does it; None when a find
/// does not occur exactly once.
fn patched(source: &str, pairs: &[(String, String)]) -> Option<String> {
    let mut html = source.to_string();
    for (find, replace) in pairs {
        let mut at = html.match_indices(find.as_str()).map(|(i, _)| i);
        let i = at.next().filter(|_| at.next().is_none())?;
        html.replace_range(i..i + find.len(), replace);
    }
    Some(html)
}

/// A find text or a declaration as a message quotes it: one line, at most 60 characters.
pub(super) fn snippet(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 60 {
        format!("{}…", one.chars().take(60).collect::<String>())
    } else {
        one
    }
}

pub(super) fn apply<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("apply", args, &["--canvas", "--base"], &[])?;
    let file = one_pos("apply", &a, "file")?;
    let base = need_seq("apply", &a)?;
    let text = if file == "-" {
        stdin_text()?.unwrap_or_default()
    } else {
        std::fs::read_to_string(&file).map_err(|e| Fail::Msg(format!("{file}: {e}")))?
    };
    let ops = parse_ops(&text).map_err(|e| Fail::Msg(format!("{file}: {e}")))?;
    let canvas = match a.val("--canvas") {
        Some(c) => canvas_id(ctx, c)?,
        None => {
            let frame = ops
                .iter()
                .find_map(|o| o.get("frame").and_then(Value::as_str))
                .ok_or_else(|| {
                    Fail::Usage(
                        "apply",
                        "no op names a frame to find the canvas by; pass --canvas C".into(),
                    )
                })?
                .to_string();
            frame_canvas(ctx, &frame, &a)?
        }
    };
    let r = ctx.client()?.submit(&canvas, &ops, base)?;
    learn(ctx, &canvas, &ops, &r.value);
    if ctx.json {
        return ctx.json(&r.json);
    }
    ctx.print(&fmt_applied(&ops, &r.value))
}

/// Ops from a JSONL file (blank lines and `#` or `//` lines skipped) or a JSON array.
fn parse_ops(text: &str) -> Result<Vec<Value>, String> {
    let trimmed = text.trim_start();
    if trimmed.starts_with('[') {
        let v: Value = serde_json::from_str(trimmed).map_err(|e| format!("the JSON array: {e}"))?;
        let ops = v.as_array().cloned().unwrap_or_default();
        return check_ops(ops);
    }
    let mut ops = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let v: Value = serde_json::from_str(line).map_err(|e| format!("line {}: {e}", i + 1))?;
        ops.push(v);
    }
    check_ops(ops)
}

fn check_ops(ops: Vec<Value>) -> Result<Vec<Value>, String> {
    if ops.is_empty() {
        return Err("no ops in the input".into());
    }
    if ops.len() > 1000 {
        return Err(format!("{} ops; a batch takes at most 1000", ops.len()));
    }
    if let Some(i) = ops
        .iter()
        .position(|o| o.get("op").and_then(Value::as_str).is_none())
    {
        return Err(format!("op {i} has no \"op\" field"));
    }
    Ok(ops)
}

/// `index op id` per op of an applied batch, then its seq.
fn fmt_applied(ops: &[Value], applied: &Applied) -> String {
    let rows: Vec<Vec<String>> = ops
        .iter()
        .enumerate()
        .map(|(i, o)| {
            vec![
                i.to_string(),
                o.get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_string(),
                applied
                    .results
                    .get(i)
                    .and_then(|r| r.id.clone())
                    .unwrap_or_default(),
            ]
        })
        .collect();
    format!("{}ok seq {}\n", table(&rows), applied.seq)
}

pub(super) fn mv<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("mv", args, &["--at", "--size", "--page", "--canvas"], &[])?;
    let frame = one_pos("mv", &a, "frame")?;
    let at = need_point("mv", &a)?;
    let wh = need_size("mv", &a)?;
    if at.is_none() && wh.is_none() && a.val("--page").is_none() {
        return Err(Fail::Usage("mv", "give --at, --size or --page".into()));
    }
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let mut ops = Vec::new();
    if let Some(p) = a.val("--page") {
        let state = ctx.client()?.canvas(&canvas)?.value;
        let page = find_page(&state, p)?.id.clone();
        ops.push(Op::SetPage {
            frame: frame.clone(),
            page,
        });
    }
    if let Some((x, y)) = at {
        ops.push(Op::Move {
            frame: frame.clone(),
            x,
            y,
        });
    }
    if let Some((w, h)) = wh {
        ops.push(Op::Resize {
            frame: frame.clone(),
            w,
            h,
        });
    }
    let r = ctx.client()?.apply(&canvas, &ops)?;
    applied(ctx, &r)
}

pub(super) fn rm<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("rm", args, &["--canvas"], &["--yes"])?;
    let frame = one_pos("rm", &a, "frame")?;
    let canvas = if a.has("--yes") {
        frame_canvas(ctx, &frame, &a)?
    } else {
        if !std::io::stdin().is_terminal() {
            return Err(Fail::Usage(
                "rm",
                "deleting needs --yes when stdin is not a terminal".into(),
            ));
        }
        let given = match a.val("--canvas") {
            Some(c) => Some(canvas_id(ctx, c)?),
            None => None,
        };
        let f = fetch_frame(ctx, &frame, given.as_deref(), For::Write)?.value;
        eprint!(
            "delete frame {} \"{}\" ({}x{}) from canvas {}? [y/N] ",
            f.info.id,
            f.info.name,
            num(f.info.w),
            num(f.info.h),
            f.canvas
        );
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(Fail::Msg("not deleted".into()));
        }
        f.canvas
    };
    let r = ctx.client()?.apply(
        &canvas,
        &[Op::Delete {
            frame: frame.clone(),
        }],
    )?;
    ctx.known.drop_frame(&frame);
    applied(ctx, &r)
}

/// Space between a frame and the one placed next to it.
const GAP: f64 = 100.;

/// How far copies of `sel` move when placed on `page` without --at or --offset: right of
/// every frame of that page level with them (any part of their height), `GAP` apart. On
/// another page with nothing level with them, they keep their place.
fn dup_offset(state: &CanvasState, sel: &[&client::FrameInfo], page: &str) -> (f64, f64) {
    let x0 = sel.iter().map(|f| f.x).fold(f64::MAX, f64::min);
    let y0 = sel.iter().map(|f| f.y).fold(f64::MAX, f64::min);
    let y1 = sel.iter().map(|f| f.y + f.h).fold(f64::MIN, f64::max);
    let right = state
        .frames
        .iter()
        .filter(|f| f.page == page && f.y < y1 && f.y + f.h > y0)
        .map(|f| f.x + f.w)
        .fold(f64::MIN, f64::max);
    if right == f64::MIN {
        return (0., 0.);
    }
    ((right + GAP - x0).round(), 0.)
}

pub(super) fn dup<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "dup",
        args,
        &["--at", "--offset", "--name", "--page", "--canvas"],
        &[],
    )?;
    if a.pos.is_empty() {
        return Err(Fail::Usage("dup", "which frames?".into()));
    }
    let at = need_point("dup", &a)?;
    let offset = a
        .val("--offset")
        .map(|s| {
            parse_point(s)
                .ok_or_else(|| Fail::Usage("dup", format!("--offset {s}: expected dx,dy")))
        })
        .transpose()?;
    if at.is_some() && offset.is_some() {
        return Err(Fail::Usage("dup", "--at or --offset, not both".into()));
    }
    if a.val("--name").is_some() && a.pos.len() > 1 {
        return Err(Fail::Usage(
            "dup",
            "--name names one copy: give one frame".into(),
        ));
    }
    let canvas = frame_canvas(ctx, &a.pos[0], &a)?;
    let state = ctx.client()?.canvas(&canvas)?.value;
    let mut sel = Vec::new();
    for id in &a.pos {
        let f = state.frames.iter().find(|f| f.id == *id).ok_or_else(|| {
            Fail::Msg(format!(
                "no frame {id} on {} ({}); frames copied together share a canvas",
                state.name, state.id
            ))
        })?;
        sel.push(f);
    }
    let page = match a.val("--page") {
        Some(p) => find_page(&state, p)?.id.clone(),
        None => sel[0].page.clone(),
    };
    let x0 = sel.iter().map(|f| f.x).fold(f64::MAX, f64::min);
    let y0 = sel.iter().map(|f| f.y).fold(f64::MAX, f64::min);
    let (dx, dy) = match (at, offset) {
        (Some((x, y)), _) => (x - x0, y - y0),
        (_, Some(d)) => d,
        _ => dup_offset(&state, &sel, &page),
    };
    let ids: Vec<String> = sel.iter().map(|f| f.id.clone()).collect();
    let sources = ctx.client()?.frame_sources(&state.id, &ids)?;
    let mut ops = Vec::new();
    let mut placed = Vec::new();
    for f in &sel {
        let source = sources
            .iter()
            .find(|s| s.id == f.id)
            .map(|s| s.source.clone())
            .ok_or_else(|| Fail::Msg(format!("could not read frame {}", f.id)))?;
        let name = a
            .val("--name")
            .map_or_else(|| format!("{} copy", f.name), str::to_string);
        let (x, y) = (f.x + dx, f.y + dy);
        placed.push((x, y, f.w, f.h, name.clone()));
        let page = Some(page.clone());
        ops.push(if f.kind == "scene" {
            Op::CreateSceneFrame {
                page,
                name,
                x,
                y,
                w: f.w,
                h: f.h,
                scene: source,
            }
        } else {
            Op::CreateFrame {
                page,
                name,
                x,
                y,
                w: f.w,
                h: f.h,
                html: source,
            }
        });
    }
    let r = ctx.client()?.apply(&state.id, &ops)?;
    for made in &r.value.results {
        if let Some(id) = &made.id {
            ctx.known.add_frame(id, &state.id);
        }
    }
    if ctx.json {
        return ctx.json(&r.json);
    }
    let rows: Vec<Vec<String>> = placed
        .into_iter()
        .enumerate()
        .map(|(i, (x, y, w, h, name))| {
            vec![
                r.value
                    .results
                    .get(i)
                    .and_then(|x| x.id.clone())
                    .unwrap_or_default(),
                format!("{},{}", num(x), num(y)),
                format!("{}x{}", num(w), num(h)),
                name,
            ]
        })
        .collect();
    ctx.print(&table(&rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::dispatch;
    use crate::canvas::cli::tests::{s, state};
    use serde_json::json;

    #[test]
    fn new_refuses_an_empty_stdin_unless_empty_is_asked_for() {
        for stdin in [None, Some(""), Some(" \n\t")] {
            match new_html(false, || Ok(stdin.map(str::to_string))) {
                Err(Fail::Usage("new", why)) => assert!(why.contains("--empty"), "{why}"),
                other => panic!("{stdin:?}: {other:?}"),
            }
        }
        assert_eq!(
            new_html(false, || Ok(Some("<h1>Hi</h1>".into()))).unwrap(),
            "<h1>Hi</h1>"
        );
        let html = new_html(true, || panic!("--empty must not read stdin")).unwrap();
        assert_eq!(html, "");
    }

    #[test]
    fn an_edit_is_tried_here_as_the_server_applies_it() {
        let pairs = |p: &[(&str, &str)]| -> Vec<(String, String)> {
            p.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        let html = "<p>one</p><b>two</b>";
        assert_eq!(
            patched(html, &pairs(&[("one", "three"), ("three</p>", "3</p>")])).as_deref(),
            Some("<p>3</p><b>two</b>")
        );
        // twice, and not there
        assert_eq!(patched(html, &pairs(&[("o", "0")])), None);
        assert_eq!(patched(html, &pairs(&[("one", "1"), ("one", "2")])), None);
    }

    #[test]
    fn pairs_finds_with_replaces_in_order() {
        let a = parse(
            "edit",
            &s(&[
                "f",
                "--find",
                "a",
                "--replace",
                "",
                "--find",
                "c",
                "--replace",
                "d",
            ]),
            &["--find", "--replace"],
            &[],
        )
        .unwrap();
        assert_eq!(
            edit_pairs(&a).unwrap(),
            vec![("a".into(), "".into()), ("c".into(), "d".into())]
        );
        let bad = |v: &[&str]| {
            let a = parse("edit", &s(v), &["--find", "--replace"], &[]).unwrap();
            edit_pairs(&a).unwrap_err()
        };
        assert!(bad(&["--find", "a"]).contains("no --replace"));
        assert!(bad(&["--replace", "a"]).contains("without a --find"));
        assert!(bad(&["--find", "a", "--find", "b"]).contains("needs a --replace"));
        assert!(bad(&[]).contains("at least one"));
    }

    #[test]
    fn reads_ops_from_jsonl_or_an_array() {
        let ops = parse_ops("# make it\n{\"op\":\"move\",\"frame\":\"f\",\"x\":1,\"y\":2}\n\n// and\n{\"op\":\"delete\",\"frame\":\"g\"}\n").unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(
            parse_ops("[{\"op\":\"delete\",\"frame\":\"g\"}]")
                .unwrap()
                .len(),
            1
        );
        assert!(parse_ops("{\"op\":1}").unwrap_err().contains("no \"op\""));
        assert!(parse_ops("{nope").unwrap_err().starts_with("line 1"));
        assert!(parse_ops("\n").unwrap_err().contains("no ops"));
    }

    #[test]
    fn places_a_new_frame_right_of_the_page() {
        let st = state();
        assert_eq!(next_spot(&st, "p1"), (2030., -20.5));
        assert_eq!(next_spot(&st, "empty"), (0., 0.));
    }

    #[test]
    fn places_copies_right_of_the_frames_level_with_them() {
        let st = state();
        let f1 = st.frames.iter().find(|f| f.id == "f1").unwrap();
        let f22 = st.frames.iter().find(|f| f.id == "f22").unwrap();
        // f22 is level with f1 and ends at 1930: the copy starts 100 px after it
        assert_eq!(dup_offset(&st, &[f1], "p1"), (2030., 0.));
        // both together keep their layout and move as one
        assert_eq!(dup_offset(&st, &[f1, f22], "p1"), (2030., 0.));
        // onto a page with nothing level with them: they keep their place
        assert_eq!(dup_offset(&st, &[f1], "empty"), (0., 0.));
        // p2's scene frame is level with f1: right of it
        assert_eq!(dup_offset(&st, &[f1], "p2"), (900., 0.));
    }

    #[test]
    fn dup_checks_its_flags_before_asking_the_server() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        let usage = |ctx: &mut Ctx<Vec<u8>>, v: &[&str]| {
            matches!(dispatch(ctx, &s(v)), Err(Fail::Usage("dup", _)))
        };
        assert!(usage(&mut ctx, &["dup"]));
        assert!(usage(
            &mut ctx,
            &["dup", "f1", "--at", "1,2", "--offset", "3,4"]
        ));
        assert!(usage(&mut ctx, &["dup", "f1", "f2", "--name", "X"]));
        assert!(usage(&mut ctx, &["dup", "f1", "--offset", "3"]));
        assert!(ctx.client.is_none());
    }

    #[test]
    fn formats_an_applied_batch() {
        let ops = vec![
            json!({"op": "create_frame"}),
            json!({"op": "move", "frame": "f1"}),
        ];
        let applied: Applied = serde_json::from_value(
            json!({"seq": 9, "results": [{"seq": 8, "id": "nf"}, {"seq": 9, "id": "f1"}]}),
        )
        .unwrap();
        assert_eq!(
            fmt_applied(&ops, &applied),
            "0  create_frame  nf\n1  move          f1\nok seq 9\n"
        );
    }

    #[test]
    fn explains_a_find_that_did_not_match() {
        let e = client::Error::Op {
            index: Some(0),
            op: Some("patch_html".into()),
            code: "no_match".into(),
            message: "edit 1: find text not found".into(),
            edit: Some(1),
        };
        let pairs = vec![
            ("a".to_string(), "b".to_string()),
            ("<h1>Old title</h1>".to_string(), "x".to_string()),
        ];
        let Fail::Msg(m) = explain_edit(e, "f1", &pairs) else {
            panic!("a message");
        };
        assert!(
            m.contains("--find #2") && m.contains("<h1>Old title</h1>"),
            "{m}"
        );
        assert!(m.contains("arakun canvas cat f1 | grep -nF"), "{m}");
    }
}
