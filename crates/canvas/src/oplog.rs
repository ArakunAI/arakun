//! What the server's log of a canvas says: fetching it back to where it starts, the
//! changes to some frames in it, and what a frame showed at a point of it.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::Value;

use super::client::{Answer, LoggedOp, OpLog};
use super::model::{self, Edit};

/// How many ops the server keeps: where the history usually starts when it is cut.
const KEPT: u64 = 1_000;

/// Where the history the server still has starts, when it does not reach back to `since`.
#[derive(Debug, PartialEq)]
pub struct Gone {
    /// The first seq still known.
    pub before: u64,
    /// An import at `before - 1` started the history over, rather than the server
    /// dropping its oldest ops.
    pub import: bool,
}

/// The ops after `since`. A reset answer does not say where the kept history starts, so
/// that is found by asking again.
pub fn history<E>(
    since: u64,
    mut fetch: impl FnMut(u64) -> Result<Answer<OpLog>, E>,
) -> Result<(Answer<OpLog>, Option<Gone>), E> {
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

/// The frame an op changes: its `frame`, or the one it made.
pub fn frame_of(op: &Value) -> Option<&str> {
    let kind = op.get("op").and_then(Value::as_str)?;
    let key = match kind {
        "create_frame" | "create_scene_frame" => "id",
        _ => "frame",
    };
    op.get(key).and_then(Value::as_str)
}

/// A string field of an op.
pub fn text<'a>(op: &'a Value, key: &str) -> Option<&'a str> {
    op.get(key).and_then(Value::as_str)
}

/// What made a change, by the client id its ops came with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// `arakun canvas`: an agent, or a script.
    Agent,
    /// Someone in a Canvas tab.
    Person,
}

fn who(o: &LoggedOp) -> Who {
    match o.client.as_deref() {
        Some(c) if c.starts_with("cli-") => Who::Agent,
        _ => Who::Person,
    }
}

/// Edits that changed what some frames show, by one kind of client without a long pause.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub who: Who,
    /// The seqs of its first and last edits, and when the last one was (ms since the
    /// epoch).
    pub first: u64,
    pub last: u64,
    pub at: u64,
    pub edits: usize,
    /// How many of the frames it touched, and how many of those it made.
    pub frames: usize,
    pub made: usize,
}

/// Edits further apart than this are two changes.
const PAUSE_MS: u64 = 5 * 60 * 1000;

/// Whether an op changes what its frame shows, not only where it is.
fn shows(op: &Value) -> bool {
    matches!(
        text(op, "op"),
        Some(
            "create_frame"
                | "create_scene_frame"
                | "set_html"
                | "patch_html"
                | "set_scene"
                | "resize"
                | "insert_instance"
        )
    )
}

fn makes(op: &Value) -> bool {
    matches!(text(op, "op"), Some("create_frame" | "create_scene_frame"))
}

/// Whether `frame` was not there yet at seq `at`, as far as `ops` (oldest first) tells.
pub fn made_after(ops: &[LoggedOp], frame: &str, at: u64) -> bool {
    ops.iter()
        .find(|o| frame_of(&o.op) == Some(frame))
        .is_some_and(|o| o.seq > at && makes(&o.op))
}

/// The changes to `frames` in `ops` (oldest first), newest first.
pub fn changes(ops: &[LoggedOp], frames: &[String]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    let mut touched: HashSet<&str> = HashSet::new();
    for o in ops {
        let Some(frame) = frame_of(&o.op).filter(|_| shows(&o.op)) else {
            continue;
        };
        if !frames.iter().any(|f| f == frame) {
            continue;
        }
        let who = who(o);
        let made = usize::from(makes(&o.op));
        match out.last_mut() {
            Some(c) if c.who == who && o.at.saturating_sub(c.at) <= PAUSE_MS => {
                touched.insert(frame);
                c.last = o.seq;
                c.at = o.at;
                c.edits += 1;
                c.made += made;
                c.frames = touched.len();
            }
            _ => {
                touched = HashSet::from([frame]);
                out.push(Change {
                    who,
                    first: o.seq,
                    last: o.seq,
                    at: o.at,
                    edits: 1,
                    frames: 1,
                    made,
                });
            }
        }
    }
    out.reverse();
    out
}

/// What a frame shows: its HTML or Rhai, and its size.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub source: Arc<str>,
    pub w: f64,
    pub h: f64,
}

/// What `frame` showed right after seq `at`, from the log (oldest first) and what it
/// shows `now`, after the last op in it. None when the log can't tell; the server may
/// have a version that can (`Client::frame_at`).
pub fn shown_at(log: &[LoggedOp], frame: &str, at: u64, now: &Shown) -> Option<Shown> {
    let ops: Vec<&LoggedOp> = log
        .iter()
        .filter(|o| shows(&o.op) && frame_of(&o.op) == Some(frame))
        .collect();
    let k = ops.partition_point(|o| o.seq <= at);
    let (before, after) = ops.split_at(k);
    let source = forward(before).or_else(|| backward(after, now))?;
    // the size it was given last, or the one it has if nothing changed it since
    let size = |o: &&LoggedOp| {
        let n = |key: &str| o.op.get(key).and_then(Value::as_f64);
        Some((n("w")?, n("h")?))
    };
    let (w, h) = match before.iter().rev().find_map(size) {
        Some(s) => s,
        None if after.iter().any(|o| size(o).is_some()) => return None,
        None => (now.w, now.h),
    };
    Some(Shown { source, w, h })
}

/// The source after `ops`, from the last one that holds it whole and the patches since.
fn forward(ops: &[&LoggedOp]) -> Option<Arc<str>> {
    let whole = |o: &&LoggedOp| {
        text(&o.op, "html")
            .or_else(|| text(&o.op, "scene"))
            .map(str::to_string)
    };
    let i = ops.iter().rposition(|o| whole(o).is_some())?;
    let mut source = whole(&ops[i])?;
    for o in &ops[i + 1..] {
        match text(&o.op, "op") {
            Some("resize") => {}
            Some("patch_html") => source = model::apply_edits(&source, &edits(&o.op)?).ok()?,
            // the server put a component's markup in, which the log doesn't have
            _ => return None,
        }
    }
    Some(source.into())
}

/// The source before `ops`, by taking their patches back out of what the frame shows
/// `now`. A patch comes out only when what it put in is there once.
fn backward(ops: &[&LoggedOp], now: &Shown) -> Option<Arc<str>> {
    let mut source = now.source.to_string();
    for o in ops.iter().rev() {
        match text(&o.op, "op") {
            Some("resize") => {}
            Some("patch_html") => {
                let edits = edits(&o.op)?;
                let back: Vec<Edit> = edits
                    .iter()
                    .rev()
                    .map(|e| Edit {
                        find: e.replace.clone(),
                        replace: e.find.clone(),
                    })
                    .collect();
                let was = model::apply_edits(&source, &back).ok()?;
                if model::apply_edits(&was, &edits).ok()? != source {
                    return None;
                }
                source = was;
            }
            _ => return None,
        }
    }
    Some(source.into())
}

fn edits(op: &Value) -> Option<Vec<Edit>> {
    serde_json::from_value(op.get("edits")?.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(v: Value) -> Answer<OpLog> {
        Answer {
            value: serde_json::from_value(v.clone()).unwrap(),
            json: v,
        }
    }

    /// A server whose log holds the ops after `from` up to `seq`.
    fn server(from: u64, seq: u64) -> impl FnMut(u64) -> Result<Answer<OpLog>, String> {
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

    fn op(seq: u64, minute: u64, client: &str, op: Value) -> LoggedOp {
        LoggedOp {
            seq,
            at: minute * 60_000,
            client: Some(client.into()),
            account: Some("7".into()),
            op,
        }
    }

    fn patch(find: &str, replace: &str) -> Value {
        json!({"op": "patch_html", "frame": "f", "edits": [{"find": find, "replace": replace}]})
    }

    #[test]
    fn edits_close_together_by_one_kind_of_client_are_one_change() {
        let set = |f: &str| json!({"op": "set_html", "frame": f, "html": "<p>"});
        let ops = [
            op(
                1,
                0,
                "cli-a",
                json!({"op": "create_frame", "id": "f", "w": 10, "h": 10, "html": ""}),
            ),
            // each command is its own client
            op(2, 1, "cli-b", set("f")),
            op(3, 2, "cli-c", set("g")),
            op(
                4,
                2,
                "cli-c",
                json!({"op": "move", "frame": "f", "x": 1, "y": 1}),
            ),
            op(5, 3, "app-me", set("f")),
            op(6, 30, "cli-d", set("f")),
            op(7, 40, "cli-e", set("other")),
        ];
        let c = |who, (first, last), minute: u64, edits, frames, made| Change {
            who,
            first,
            last,
            at: minute * 60_000,
            edits,
            frames,
            made,
        };
        let watched = ["f".to_string(), "g".to_string()];
        assert_eq!(
            changes(&ops, &watched),
            [
                c(Who::Agent, (6, 6), 30, 1, 1, 0),
                c(Who::Person, (5, 5), 3, 1, 1, 0),
                c(Who::Agent, (1, 3), 2, 3, 2, 1),
            ]
        );
        assert_eq!(changes(&ops, &watched[1..]).len(), 1);
    }

    #[test]
    fn a_frame_put_back_after_a_delete_was_there_before() {
        let make = json!({"op": "create_frame", "id": "f", "w": 1, "h": 1, "html": ""});
        let gone = json!({"op": "delete_frame", "frame": "f"});
        let ops = [
            op(4, 0, "cli-a", make.clone()),
            op(5, 1, "app-b", gone),
            op(6, 2, "app-b", make),
        ];
        assert!(made_after(&ops, "f", 3));
        assert!(!made_after(&ops, "f", 4));
        assert!(!made_after(&ops, "f", 5));
        assert!(!made_after(&ops, "other", 3));
    }

    fn now(source: &str, w: f64, h: f64) -> Shown {
        Shown {
            source: source.into(),
            w,
            h,
        }
    }

    #[test]
    fn a_frame_is_rebuilt_from_its_last_whole_source() {
        let log = [
            op(
                1,
                0,
                "cli-a",
                json!({"op": "create_frame", "id": "f", "w": 100, "h": 50, "html": "<p>one</p>"}),
            ),
            op(2, 1, "cli-a", patch("one", "two")),
            op(
                3,
                2,
                "cli-a",
                json!({"op": "resize", "frame": "f", "w": 200, "h": 80}),
            ),
            op(
                4,
                3,
                "cli-a",
                json!({"op": "set_html", "frame": "f", "html": "<b>new</b>"}),
            ),
            op(
                5,
                3,
                "cli-a",
                json!({"op": "set_html", "frame": "other", "html": "x"}),
            ),
        ];
        let end = now("<b>new</b>", 200., 80.);
        let at = |seq| shown_at(&log, "f", seq, &end);
        assert_eq!(at(1), Some(now("<p>one</p>", 100., 50.)));
        assert_eq!(at(2), Some(now("<p>two</p>", 100., 50.)));
        assert_eq!(at(3), Some(now("<p>two</p>", 200., 80.)));
        assert_eq!(at(4), Some(end.clone()));
        assert_eq!(at(9), Some(end.clone()));
    }

    #[test]
    fn patches_come_back_out_when_the_log_starts_after_the_source() {
        let log = [
            op(8, 0, "cli-a", patch("red", "blue")),
            op(9, 1, "app-b", patch("<p>", "<p class=\"x\">")),
        ];
        let end = now("<p class=\"x\">blue</p>", 10., 10.);
        assert_eq!(
            shown_at(&log, "f", 8, &end),
            Some(now("<p>blue</p>", 10., 10.))
        );
        assert_eq!(
            shown_at(&log, "f", 7, &end),
            Some(now("<p>red</p>", 10., 10.))
        );
        // what a patch deleted, or put where the same text already was, can't be found
        let cut = [op(8, 0, "cli-a", patch("red", ""))];
        assert_eq!(shown_at(&cut, "f", 7, &now("<p></p>", 1., 1.)), None);
        let twice = [op(8, 0, "cli-a", patch("red", "blue"))];
        assert_eq!(shown_at(&twice, "f", 7, &now("blue blue", 1., 1.)), None);
        // nor what was there before a whole new source, or a size
        let whole = [op(
            8,
            0,
            "cli-a",
            json!({"op": "set_html", "frame": "f", "html": "b"}),
        )];
        assert_eq!(shown_at(&whole, "f", 7, &now("b", 1., 1.)), None);
        let sized = [op(
            8,
            0,
            "cli-a",
            json!({"op": "resize", "frame": "f", "w": 5, "h": 5}),
        )];
        assert_eq!(shown_at(&sized, "f", 7, &now("b", 5., 5.)), None);
    }

    #[test]
    fn a_component_put_in_by_the_server_hides_what_came_after() {
        let log = [
            op(
                1,
                0,
                "cli-a",
                json!({"op": "set_html", "frame": "f", "html": "a"}),
            ),
            op(
                2,
                0,
                "cli-a",
                json!({"op": "insert_instance", "frame": "f", "component": "c"}),
            ),
            op(3, 0, "cli-a", patch("x", "y")),
        ];
        let end = now("a<i>y</i>", 1., 1.);
        assert_eq!(
            shown_at(&log, "f", 1, &end).map(|s| s.source),
            Some("a".into())
        );
        assert_eq!(
            shown_at(&log, "f", 2, &end).map(|s| s.source),
            Some("a<i>x</i>".into())
        );
    }
}
