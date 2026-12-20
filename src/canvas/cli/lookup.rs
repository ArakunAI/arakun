//! Canvases, pages and frames by what a command is given: an id, a name or a number.

use std::time::Duration;

use super::{Args, Ctx, Fail, Res};
use crate::canvas::client::{self, Applied, CanvasState, CanvasSummary, PageRef};

/// A canvas by id or name (case-insensitive).
pub(super) fn find_canvas(list: &[CanvasSummary], arg: &str) -> Res<CanvasSummary> {
    if let Some(c) = list.iter().find(|c| c.id == arg) {
        return Ok(c.clone());
    }
    let named: Vec<_> = list
        .iter()
        .filter(|c| c.name.eq_ignore_ascii_case(arg))
        .collect();
    match named.as_slice() {
        [c] => Ok((*c).clone()),
        [] => Err(Fail::Msg(format!(
            "no canvas {arg}; `arakun canvas ls` lists them"
        ))),
        _ => Err(Fail::Msg(format!(
            "{} canvases are named {arg}; use the id from `arakun canvas ls`",
            named.len()
        ))),
    }
}

pub(super) fn canvas_id<W: std::io::Write>(ctx: &mut Ctx<W>, arg: &str) -> Res<String> {
    let list = ctx.client()?.canvases()?.value;
    Ok(find_canvas(&list, arg)?.id)
}

pub(super) fn canvas_state<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    arg: &str,
) -> Res<client::Answer<CanvasState>> {
    let id = canvas_id(ctx, arg)?;
    Ok(ctx.client()?.canvas(&id)?)
}

/// A page by id, name (case-insensitive) or number from 1.
pub(super) fn find_page<'a>(state: &'a CanvasState, arg: &str) -> Res<&'a PageRef> {
    if let Some(p) = state.pages.iter().find(|p| p.id == arg) {
        return Ok(p);
    }
    if let Some(p) = state
        .pages
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(arg))
    {
        return Ok(p);
    }
    if let Ok(n) = arg.parse::<usize>()
        && let Some(p) = n.checked_sub(1).and_then(|i| state.pages.get(i))
    {
        return Ok(p);
    }
    Err(Fail::Msg(format!(
        "no page {arg} on {}; `arakun canvas pages {}` lists them",
        state.name, state.id
    )))
}

/// The canvas a frame is on: `--canvas`, or the server's index. A frame made a moment
/// ago may not be in the index yet, so a miss is asked again twice.
pub(super) fn frame_canvas<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    a: &Args,
) -> Res<String> {
    if let Some(c) = a.val("--canvas") {
        return canvas_id(ctx, c);
    }
    Ok(fetch_frame(ctx, frame, None)?.value.canvas)
}

pub(super) fn fetch_frame<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    canvas: Option<&str>,
) -> Res<client::Answer<client::Frame>> {
    let client = ctx.client()?;
    let mut tries = 0;
    loop {
        match client.frame(frame, canvas) {
            Err(client::Error::NotFound(_)) if canvas.is_none() && tries < 2 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(800));
            }
            r => return Ok(r?),
        }
    }
}

pub(super) fn applied<W: std::io::Write>(ctx: &mut Ctx<W>, a: &client::Answer<Applied>) -> Res {
    if ctx.json {
        ctx.json(&a.json)
    } else {
        ctx.print(&format!("ok seq {}\n", a.value.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::comp::find_comp;
    use crate::canvas::cli::tests::state;
    use serde_json::json;

    #[test]
    fn finds_pages_canvases_and_components() {
        let st = state();
        assert_eq!(find_page(&st, "p2").unwrap().id, "p2");
        assert_eq!(find_page(&st, "onboarding").unwrap().id, "p2");
        assert_eq!(find_page(&st, "1").unwrap().id, "p1");
        assert!(find_page(&st, "3").is_err());
        assert_eq!(find_comp(&st, "agentcard").unwrap().id, "c1");
        let list: Vec<CanvasSummary> = serde_json::from_value(json!([
            {"id": "a", "name": "Same"}, {"id": "b", "name": "same"}, {"id": "c", "name": "Other"}
        ]))
        .unwrap();
        assert_eq!(find_canvas(&list, "b").unwrap().id, "b");
        assert_eq!(find_canvas(&list, "OTHER").unwrap().id, "c");
        assert!(
            matches!(find_canvas(&list, "same"), Err(Fail::Msg(m)) if m.contains("2 canvases"))
        );
        assert!(find_canvas(&list, "nope").is_err());
    }
}
