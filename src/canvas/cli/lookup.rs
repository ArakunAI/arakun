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

/// A canvas id by id or name. An id an earlier run listed needs no request.
pub(super) fn canvas_id<W: std::io::Write>(ctx: &mut Ctx<W>, arg: &str) -> Res<String> {
    if ctx.known()?.has_canvas(arg) {
        return Ok(arg.to_string());
    }
    let list = ctx.client()?.canvases()?.value;
    ctx.known.add_canvases(list.iter().map(|c| c.id.as_str()));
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

/// What a frame is looked up for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum For {
    /// May go where an earlier run saw the frame.
    Read,
    /// Asks the server's index every time: only it knows whether the id is now on a
    /// second canvas, and then refuses to choose (see `known`).
    Write,
}

/// The canvas a frame is to be changed on: `--canvas`, or the server's index.
pub(super) fn frame_canvas<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    a: &Args,
) -> Res<String> {
    if let Some(c) = a.val("--canvas") {
        return canvas_id(ctx, c);
    }
    Ok(fetch_frame(ctx, frame, None, For::Write)?.value.canvas)
}

/// A frame with its source. Without a canvas, a read goes where an earlier run saw the
/// frame, and falls back to the server's index when it is not there; a write always asks
/// the index. A frame made a moment ago may not be in the index yet, so a miss there is
/// asked again twice.
pub(super) fn fetch_frame<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    canvas: Option<&str>,
    use_: For,
) -> Res<client::Answer<client::Frame>> {
    let learned = match (canvas, use_) {
        (None, For::Read) => ctx.known()?.canvas_of(frame).map(str::to_string),
        _ => None,
    };
    if let Some(c) = learned {
        match ctx.client()?.frame(frame, Some(&c)) {
            Err(client::Error::NotFound(_)) => ctx.known.drop_frame(frame),
            r => return Ok(r?),
        }
    }
    let client = ctx.client()?;
    let mut tries = 0;
    let found = loop {
        match client.frame(frame, canvas) {
            Err(client::Error::NotFound(_)) if canvas.is_none() && tries < 2 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(800));
            }
            r => break r,
        }
    };
    if canvas.is_none() {
        // What the index says replaces what an earlier run learned, a miss or a refusal too.
        match &found {
            Ok(f) => ctx.known.add_frame(frame, &f.value.canvas),
            Err(_) => ctx.known.drop_frame(frame),
        }
    }
    Ok(found?)
}

/// Records the frames a batch made on `canvas` and forgets the ones it deleted.
pub(super) fn learn<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    canvas: &str,
    ops: &[serde_json::Value],
    done: &Applied,
) {
    for (op, made) in ops.iter().zip(&done.results) {
        match op.get("op").and_then(serde_json::Value::as_str) {
            // An id the batch chose may already be on another canvas; only one the server
            // made is known to be on this one alone.
            Some("create_frame" | "create_scene_frame") if op.get("id").is_none() => {
                if let Some(id) = &made.id {
                    ctx.known.add_frame(id, canvas);
                }
            }
            Some("delete") => {
                if let Some(f) = op.get("frame").and_then(serde_json::Value::as_str) {
                    ctx.known.drop_frame(f);
                }
            }
            _ => {}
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
    use crate::canvas::cli::images::tests::serve;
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

    fn ctx(url: &str) -> Ctx<Vec<u8>> {
        Ctx {
            json: false,
            client: Some(client::Client::new(url, "test-session".into())),
            known: Default::default(),
            out: Vec::new(),
        }
    }

    fn args(v: &[&str]) -> Args {
        crate::canvas::cli::args::parse("put", &crate::canvas::cli::tests::s(v), &["--canvas"], &[])
            .unwrap()
    }

    #[test]
    fn a_listed_canvas_id_is_used_without_listing_again() {
        let (url, seen) = serve(vec![(200, r#"{"canvases":[{"id":"cv1","name":"Demo"}]}"#)]);
        let mut c = ctx(&url);
        assert_eq!(canvas_id(&mut c, "Demo").unwrap(), "cv1");
        assert!(seen.recv().unwrap().starts_with("GET /canvases "));
        // The server answers no more: the id alone must do.
        assert_eq!(canvas_id(&mut c, "cv1").unwrap(), "cv1");
    }

    const F1_ON_CV1: &str = r#"{"canvas":"cv1","id":"f1","page":"p1","name":"F","kind":"html","x":0,"y":0,"w":10,"h":10,"z":0,"locked":false,"bytes":1,"rev":1,"source":"<p>"}"#;
    const F1_ON_CV2: &str = r#"{"canvas":"cv2","id":"f1","page":"p1","name":"F","kind":"html","x":0,"y":0,"w":10,"h":10,"z":0,"locked":false,"bytes":1,"rev":1,"source":"<p>"}"#;

    #[test]
    fn a_frame_found_once_is_read_where_it_was_found() {
        let (url, seen) = serve(vec![(200, F1_ON_CV1), (200, F1_ON_CV1)]);
        let mut c = ctx(&url);
        fetch_frame(&mut c, "f1", None, For::Read).unwrap();
        assert!(seen.recv().unwrap().starts_with("GET /frames/f1 "));
        // The second read names the canvas, so the server skips its index.
        fetch_frame(&mut c, "f1", None, For::Read).unwrap();
        assert!(
            seen.recv()
                .unwrap()
                .starts_with("GET /frames/f1?canvas=cv1 ")
        );
    }

    #[test]
    fn a_write_asks_the_index_whatever_an_earlier_run_learned() {
        let (url, seen) = serve(vec![(200, F1_ON_CV2)]);
        let mut c = ctx(&url);
        c.known.add_frame("f1", "cv1");
        assert_eq!(frame_canvas(&mut c, "f1", &args(&["f1"])).unwrap(), "cv2");
        assert!(seen.recv().unwrap().starts_with("GET /frames/f1 "));
        assert_eq!(c.known.canvas_of("f1"), Some("cv2"));
    }

    #[test]
    fn a_write_to_an_id_on_two_canvases_is_refused_and_the_entry_dropped() {
        let ambiguous = r#"{"error":{"code":"ambiguous","message":"frame f1 is in more than one canvas; add ?canvas="}}"#;
        let (url, _seen) = serve(vec![(409, ambiguous)]);
        let mut c = ctx(&url);
        c.known.add_frame("f1", "cv1");
        assert!(frame_canvas(&mut c, "f1", &args(&["f1"])).is_err());
        assert_eq!(c.known.canvas_of("f1"), None);
    }

    #[test]
    fn a_frame_gone_from_its_canvas_is_asked_of_the_index() {
        let frame = F1_ON_CV2;
        let missing = r#"{"error":{"code":"not_found","message":"frame f1 not found"}}"#;
        let (url, seen) = serve(vec![(404, missing), (200, frame)]);
        let mut c = ctx(&url);
        c.known.add_frame("f1", "cv1");
        assert_eq!(
            fetch_frame(&mut c, "f1", None, For::Read)
                .unwrap()
                .value
                .canvas,
            "cv2"
        );
        assert!(
            seen.recv()
                .unwrap()
                .starts_with("GET /frames/f1?canvas=cv1 ")
        );
        assert!(seen.recv().unwrap().starts_with("GET /frames/f1 "));
        assert_eq!(c.known.canvas_of("f1"), Some("cv2"));
    }

    #[test]
    fn a_batch_teaches_the_frames_it_made_and_forgets_the_ones_it_deleted() {
        let mut c = ctx("http://127.0.0.1:9");
        c.known.add_frame("old", "cv1");
        let ops = vec![
            json!({"op": "create_frame", "name": "A"}),
            json!({"op": "delete", "frame": "old"}),
            json!({"op": "set_name", "frame": "x", "name": "B"}),
            json!({"op": "create_frame", "id": "hero", "name": "C"}),
        ];
        let done: Applied = serde_json::from_value(json!({"seq": 3, "results": [
            {"id": "new"}, {"id": null}, {"id": "x"}, {"id": "hero"}
        ]}))
        .unwrap();
        learn(&mut c, "cv1", &ops, &done);
        assert_eq!(c.known.canvas_of("new"), Some("cv1"));
        assert_eq!(c.known.canvas_of("old"), None);
        assert_eq!(c.known.canvas_of("x"), None);
        // An id the batch chose may be on another canvas too.
        assert_eq!(c.known.canvas_of("hero"), None);
    }
}
