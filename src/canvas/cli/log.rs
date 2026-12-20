//! `log`: what changed on a canvas, op by op, from the log the backend keeps.

use std::collections::HashMap;

use serde_json::Value;

use super::{Ctx, Fail, Res, canvas_state, one_pos, parse, table};
use crate::canvas::client::{Answer, CanvasState, LoggedOp, OpLog};

/// This group's line in `arakun canvas --help`, under "Read".
pub(super) const HELP: &str = "  log <canvas> [--since SEQ] [--frame F] [--last N]
                                      what changed: seq when who op frame name
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "log",
    "arakun canvas log <canvas> [--since SEQ] [--frame F] [--last N]\n  What changed, oldest first: seq when who op frame name. when is how long ago\n  (45s, 3m, 2h, 4d, 5mo). who is the client that sent it (cli-… for one\n  arakun canvas run, app-… for the Canvas tab).\n  --since: only after that seq. --frame: id or name, only its changes.\n  --last: only the newest N (50 by default, 0 for all).\n  The server keeps the last 1,000 changes and an import starts over; when\n  older ones are gone the first line says `history before seq N is gone`,\n  and names the import when one did it.\n",
)];

/// How many ops the server keeps: where the history usually starts when it is cut.
const KEPT: u64 = 1_000;

/// How many changes `log` prints without `--last`.
const LAST: usize = 50;

/// Where the history the server still has starts, when it does not reach back to `since`.
#[derive(Debug, PartialEq)]
struct Gone {
    /// The first seq still known.
    before: u64,
    /// An import at `before - 1` started the history over, rather than the server
    /// dropping its oldest ops.
    import: bool,
}

pub(super) fn log<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("log", args, &["--since", "--frame", "--last"], &[])?;
    let canvas = one_pos("log", &a, "canvas")?;
    let since = a
        .val("--since")
        .map(|s| {
            s.parse::<u64>()
                .map_err(|_| Fail::Usage("log", format!("--since {s}: expected a seq number")))
        })
        .transpose()?
        .unwrap_or(0);
    let last = a
        .val("--last")
        .map(|s| {
            s.parse::<usize>()
                .map_err(|_| Fail::Usage("log", format!("--last {s}: expected a count")))
        })
        .transpose()?
        .unwrap_or(LAST);
    let state = canvas_state(ctx, &canvas)?.value;
    let client = ctx.client()?;
    let (mut log, gone) = history(since, |s| Ok(client.ops_since(&state.id, s)?))?;
    if let Some(f) = a.val("--frame") {
        let frame = find_frame(&state, &log.value.ops, f)?;
        log.value
            .ops
            .retain(|o| frame_of(&o.op) == Some(frame.as_str()));
        if let Some(ops) = log.json.get_mut("ops").and_then(Value::as_array_mut) {
            ops.retain(|o| o.get("op").and_then(frame_of) == Some(frame.as_str()));
        }
    }
    let earlier = match last {
        0 => 0,
        n => log.value.ops.len().saturating_sub(n),
    };
    log.value.ops.drain(..earlier);
    if ctx.json {
        if let Some(ops) = log.json.get_mut("ops").and_then(Value::as_array_mut) {
            ops.drain(..earlier.min(ops.len()));
        }
        if let Some(obj) = log.json.as_object_mut() {
            if earlier > 0 {
                obj.insert("earlier".into(), earlier.into());
            }
            if let Some(g) = &gone {
                obj.insert("goneBefore".into(), g.before.into());
                if g.import {
                    obj.insert("importAt".into(), (g.before - 1).into());
                }
            }
        }
        return ctx.json(&log.json);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    ctx.print(&fmt_log(
        &state,
        &log.value,
        since,
        gone.as_ref(),
        earlier,
        now,
    ))
}

/// The ops after `since`. A reset answer does not say where the kept history starts, so
/// that is found by asking again.
fn history(
    since: u64,
    mut fetch: impl FnMut(u64) -> Res<Answer<OpLog>>,
) -> Res<(Answer<OpLog>, Option<Gone>)> {
    let first = fetch(since)?;
    if !first.value.reset {
        return Ok((first, None));
    }
    // The server answers in full for every seq from some point on, and with a reset
    // before it. `lo` is answered with a reset, `hi` (the current seq) never is.
    let seq = first.value.seq;
    let (mut lo, mut hi) = (since, seq);
    let mut best = None;
    // Without an import among the last changes, that point is where the kept ones start:
    // ask there, then one before it, which a reset answers with no ops.
    let g = hi.saturating_sub(KEPT);
    let mut guesses = vec![g.saturating_sub(1), g];
    while lo + 1 < hi {
        let mid = match guesses.pop() {
            Some(g) if g > lo && g < hi => g,
            _ => lo + (hi - lo) / 2,
        };
        let r = fetch(mid)?;
        if r.value.reset {
            lo = mid;
        } else {
            hi = mid;
            best = Some(r);
        }
    }
    let log = match best {
        Some(r) => r,
        None => fetch(hi)?,
    };
    // Dropping old ops leaves the last KEPT, so history that starts later than that was
    // started over by an import (the server's reset_seq), at the last seq it lacks.
    let import = hi > seq.saturating_sub(KEPT);
    Ok((
        log,
        Some(Gone {
            before: hi + 1,
            import,
        }),
    ))
}

/// The frame `--frame` names: an id on the canvas or in the log, or a frame's name.
fn find_frame(state: &CanvasState, ops: &[LoggedOp], arg: &str) -> Res<String> {
    if state.frames.iter().any(|f| f.id == arg) || ops.iter().any(|o| frame_of(&o.op) == Some(arg))
    {
        return Ok(arg.to_string());
    }
    let named: Vec<_> = state
        .frames
        .iter()
        .filter(|f| f.name.eq_ignore_ascii_case(arg))
        .collect();
    match named.as_slice() {
        [f] => Ok(f.id.clone()),
        [] => Err(Fail::Msg(format!(
            "no frame {arg} on {}; `arakun canvas show {}` lists them",
            state.name, state.id
        ))),
        _ => Err(Fail::Msg(format!(
            "{} frames are named {arg}; use the id from `arakun canvas show {}`",
            named.len(),
            state.id
        ))),
    }
}

/// The frame an op changes: its `frame`, or the one it made.
fn frame_of(op: &Value) -> Option<&str> {
    let kind = op.get("op").and_then(Value::as_str)?;
    let key = match kind {
        "create_frame" | "create_scene_frame" => "id",
        _ => "frame",
    };
    op.get(key).and_then(Value::as_str)
}

fn text<'a>(op: &'a Value, key: &str) -> Option<&'a str> {
    op.get(key).and_then(Value::as_str)
}

/// How long ago, without spaces: only the last column of a table may have them.
fn age(then: u64, now: u64) -> String {
    match now.saturating_sub(then) {
        s @ 0..60 => format!("{s}s"),
        s @ 60..3_600 => format!("{}m", s / 60),
        s @ 3_600..86_400 => format!("{}h", s / 3_600),
        s @ 86_400..2_592_000 => format!("{}d", s / 86_400),
        s => format!("{}mo", s / 2_592_000),
    }
}

fn fmt_log(
    state: &CanvasState,
    log: &OpLog,
    since: u64,
    gone: Option<&Gone>,
    earlier: usize,
    now: u64,
) -> String {
    // Names as they are now, and from the log for frames and pages deleted since.
    let mut frames: HashMap<&str, &str> = HashMap::new();
    let mut pages: HashMap<&str, &str> = HashMap::new();
    for o in &log.ops {
        let op = &o.op;
        match text(op, "op") {
            Some("create_frame" | "create_scene_frame" | "set_name") => {
                if let (Some(f), Some(n)) = (frame_of(op), text(op, "name")) {
                    frames.insert(f, n);
                }
            }
            Some("create_page" | "rename_page") => {
                let id = text(op, "id").or(text(op, "page"));
                if let (Some(p), Some(n)) = (id, text(op, "name")) {
                    pages.insert(p, n);
                }
            }
            _ => {}
        }
    }
    frames.extend(
        state
            .frames
            .iter()
            .map(|f| (f.id.as_str(), f.name.as_str())),
    );
    pages.extend(state.pages.iter().map(|p| (p.id.as_str(), p.name.as_str())));

    let mut out = String::new();
    match gone {
        Some(g) if g.import => out.push_str(&format!(
            "history before seq {} is gone: an import at seq {} started it over\n",
            g.before,
            g.before - 1
        )),
        Some(g) => out.push_str(&format!("history before seq {} is gone\n", g.before)),
        None => {}
    }
    if log.ops.is_empty() {
        out.push_str(&format!(
            "no changes after seq {}\n",
            since.max(gone.map_or(0, |g| g.before - 1))
        ));
        return out;
    }
    if earlier > 0 {
        out.push_str(&format!(
            "{earlier} earlier not shown; --last 0 shows all\n"
        ));
    }
    let rows: Vec<Vec<String>> = log
        .ops
        .iter()
        .map(|o| {
            let op = &o.op;
            let kind = text(op, "op").unwrap_or("?");
            let frame = frame_of(op);
            let name = match kind {
                "set_name" | "create_frame" | "create_scene_frame" | "create_page"
                | "rename_page" | "upsert_component" | "set_guideline" => {
                    text(op, "name").map(str::to_string)
                }
                "delete_page" => text(op, "page").map(|p| pages.get(p).unwrap_or(&p).to_string()),
                "save_decision" => text(op, "title").map(str::to_string),
                "set_tokens" => op
                    .get("tokens")
                    .and_then(Value::as_array)
                    .map(|t| match t.len() {
                        1 => "1 token".to_string(),
                        n => format!("{n} tokens"),
                    }),
                _ => frame.and_then(|f| frames.get(f)).map(|n| n.to_string()),
            };
            vec![
                o.seq.to_string(),
                age(o.at / 1000, now),
                o.client
                    .clone()
                    .or_else(|| o.account.clone())
                    .unwrap_or_else(|| "-".into()),
                kind.to_string(),
                frame.unwrap_or("-").to_string(),
                name.unwrap_or_default(),
            ]
        })
        .collect();
    out.push_str(&table(&rows));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::state;
    use serde_json::json;

    fn answer(v: Value) -> Answer<OpLog> {
        Answer {
            value: serde_json::from_value(v.clone()).unwrap(),
            json: v,
        }
    }

    /// A server whose log holds the ops after `from` up to `seq`.
    fn server(from: u64, seq: u64) -> impl FnMut(u64) -> Res<Answer<OpLog>> {
        move |since| {
            Ok(answer(if since < from && since < seq {
                json!({"seq": seq, "reset": true, "ops": []})
            } else {
                let ops: Vec<Value> = (since + 1..=seq)
                    .map(|s| json!({"seq": s, "at": 0, "client": "cli-1", "account": "7", "op": {"op": "move", "frame": "f1", "x": 0, "y": 0}}))
                    .collect();
                json!({"seq": seq, "reset": false, "ops": ops})
            }))
        }
    }

    #[test]
    fn a_whole_history_takes_one_call() {
        let mut calls = 0;
        let mut fetch = server(0, 5);
        let (log, gone) = history(0, |s| {
            calls += 1;
            fetch(s)
        })
        .unwrap();
        assert_eq!((calls, gone, log.value.ops.len()), (1, None, 5));
    }

    #[test]
    fn a_cut_history_starts_where_the_server_still_has_it() {
        // Trimmed to the last 1,000: the first guess lands on it.
        let mut calls = 0;
        let mut fetch = server(1_500, 2_500);
        let (log, gone) = history(0, |s| {
            calls += 1;
            fetch(s)
        })
        .unwrap();
        assert_eq!(
            (calls, gone),
            (
                3,
                Some(Gone {
                    before: 1_501,
                    import: false
                })
            )
        );
        assert_eq!(log.value.ops.first().map(|o| o.seq), Some(1_501));
        assert_eq!(log.value.ops.len(), 1_000);
        // An import at seq 37: found by halving.
        for (from, seq) in [(37, 120), (1, 1), (119, 120), (2_000, 2_400)] {
            let (log, gone) = history(0, server(from, seq)).unwrap();
            assert_eq!(
                gone,
                Some(Gone {
                    before: from + 1,
                    import: true
                }),
                "{from} {seq}"
            );
            assert_eq!(log.value.ops.len() as u64, seq - from, "{from} {seq}");
        }
        // Asked from a seq the server still has: nothing is said to be gone.
        assert_eq!(history(40, server(37, 120)).unwrap().1, None);
    }

    #[test]
    fn prints_each_change_with_who_made_it_and_the_frame_name() {
        let log: OpLog = serde_json::from_value(json!({"seq": 9, "reset": false, "ops": [
            {"seq": 7, "at": 1_000_000, "client": "cli-ab12", "account": "7", "op": {"op": "create_frame", "id": "f9", "page": "p1", "name": "Hero", "w": 10, "h": 10, "html": "<p>"}},
            {"seq": 8, "at": 1_000_000, "client": null, "account": "7", "op": {"op": "set_html", "frame": "f22", "html": "<p>"}},
            {"seq": 9, "at": 1_000_000, "client": "app-cd34", "account": "7", "op": {"op": "delete", "frame": "f9"}},
            {"seq": 10, "at": 1_000_000, "client": "app-cd34", "account": "7", "op": {"op": "set_tokens", "tokens": [{"name": "--a", "type": "color", "value": "#000"}]}}
        ]}))
        .unwrap();
        let out = fmt_log(&state(), &log, 6, None, 0, 1_000 + 120);
        assert_eq!(
            out,
            "7   2m  cli-ab12  create_frame  f9   Hero\n\
             8   2m  7         set_html      f22  Settings\n\
             9   2m  app-cd34  delete        f9   Hero\n\
             10  2m  app-cd34  set_tokens    -    1 token\n"
        );
        let cut = Gone {
            before: 7,
            import: false,
        };
        let out = fmt_log(&state(), &log, 0, Some(&cut), 3, 1_000 + 120);
        assert!(
            out.starts_with("history before seq 7 is gone\n3 earlier not shown;"),
            "{out}"
        );
        let empty = OpLog {
            seq: 40,
            reset: false,
            ops: vec![],
        };
        assert_eq!(
            fmt_log(
                &state(),
                &empty,
                0,
                Some(&Gone {
                    before: 41,
                    import: true
                }),
                0,
                0
            ),
            "history before seq 41 is gone: an import at seq 40 started it over\n\
             no changes after seq 40\n"
        );
    }

    #[test]
    fn ages_have_no_spaces() {
        assert_eq!(age(100, 100), "0s");
        assert_eq!(age(0, 59), "59s");
        assert_eq!(age(0, 7_200), "2h");
        assert_eq!(age(0, 3 * 86_400), "3d");
        assert_eq!(age(0, 70 * 86_400), "2mo");
        assert_eq!(age(200, 100), "0s");
    }

    #[test]
    fn finds_a_frame_by_id_name_or_the_log() {
        let st = state();
        let ops: Vec<LoggedOp> = serde_json::from_value(json!([
            {"seq": 1, "op": {"op": "delete", "frame": "gone1"}}
        ]))
        .unwrap();
        assert_eq!(find_frame(&st, &ops, "f22").unwrap(), "f22");
        assert_eq!(find_frame(&st, &ops, "home").unwrap(), "f1");
        assert_eq!(find_frame(&st, &ops, "gone1").unwrap(), "gone1");
        assert!(find_frame(&st, &ops, "nope").is_err());
    }
}
