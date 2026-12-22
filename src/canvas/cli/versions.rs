//! `snapshot` and `drop`: keep a version of a canvas, or delete it (keeping a last one).

use std::io::{IsTerminal as _, Write as _};

use serde_json::Value;

use super::lookup::find_canvas;
use super::{Ctx, Fail, Res, one_pos, parse, size};
use crate::canvas::client::CanvasSummary;

/// This group's lines in `arakun canvas --help`, under "Write".
pub(super) const HELP: &str =
    "  snapshot <canvas> [--label L]       save a version; prints: version seq size
  drop <canvas> [--yes]               delete a canvas (owner only)
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "snapshot",
        "arakun canvas snapshot <canvas> [--label L]\n  Saves the whole canvas as a version on the server (editors and owners);\n  prints: version seq size. --label names it (200 characters at most).\n",
    ),
    (
        "drop",
        "arakun canvas drop <canvas> [--yes]\n  Deletes a canvas for good (owner only); prints: deleted id snapshot version seq N.\n  The server keeps a last version, labelled \"deleted\", so it can still be restored by\n  hand. Asks first; --yes skips that (required without a terminal).\n",
    ),
];

/// Longest label the server takes.
const MAX_LABEL: usize = 200;

pub(super) fn snapshot<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("snapshot", args, &["--label"], &[])?;
    let canvas = one_pos("snapshot", &a, "canvas")?;
    let label = a.val("--label");
    if label.is_some_and(|l| l.chars().count() > MAX_LABEL) {
        return Err(Fail::Usage(
            "snapshot",
            format!("--label is {MAX_LABEL} characters at most"),
        ));
    }
    let list = ctx.client()?.canvases()?.value;
    let id = find_canvas(&list, &canvas)?.id;
    let r = ctx.client()?.snapshot(&id, label)?;
    if ctx.json {
        return ctx.json(&r);
    }
    ctx.print(&fmt_snapshot(&r))
}

pub(super) fn drop_canvas<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("drop", args, &[], &["--yes"])?;
    let canvas = one_pos("drop", &a, "canvas")?;
    let yes = a.has("--yes");
    if !yes && !std::io::stdin().is_terminal() {
        return Err(Fail::Usage(
            "drop",
            "deleting needs --yes when stdin is not a terminal".into(),
        ));
    }
    let list = ctx.client()?.canvases()?.value;
    let c = find_canvas(&list, &canvas)?;
    need_owner(&c)?;
    if !yes {
        eprint!("{}", prompt(&c));
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(Fail::Msg("not deleted".into()));
        }
    }
    let r = ctx.client()?.delete_canvas(&c.id)?;
    if ctx.json {
        return ctx.json(&r);
    }
    ctx.print(&fmt_dropped(&r))
}

/// The server refuses anyone else too; saying so here spares the question and names the role.
fn need_owner(c: &CanvasSummary) -> Res {
    if c.role == "owner" {
        return Ok(());
    }
    Err(Fail::Msg(format!(
        "only the owner can delete a canvas; you are {} on {} ({})",
        if c.role.is_empty() { "not" } else { &c.role },
        c.name,
        c.id
    )))
}

fn prompt(c: &CanvasSummary) -> String {
    format!(
        "delete canvas {} \"{}\" ({}, {}) for good? [y/N] ",
        c.id,
        c.name,
        count(c.pages, "page"),
        count(c.frames, "frame")
    )
}

fn count(n: u64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// `{id, seq, bytes}` as `version seq N size`.
fn fmt_snapshot(v: &Value) -> String {
    format!(
        "{} seq {} {}\n",
        v.get("id").and_then(Value::as_str).unwrap_or(""),
        v.get("seq").and_then(Value::as_u64).unwrap_or(0),
        size(v.get("bytes").and_then(Value::as_u64).unwrap_or(0))
    )
}

/// `{deleted, snapshot:{id, seq}}` as `deleted id snapshot version seq N`.
fn fmt_dropped(v: &Value) -> String {
    let snap = v.get("snapshot");
    format!(
        "deleted {} snapshot {} seq {}\n",
        v.get("deleted").and_then(Value::as_str).unwrap_or(""),
        snap.and_then(|s| s.get("id"))
            .and_then(Value::as_str)
            .unwrap_or(""),
        snap.and_then(|s| s.get("seq"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::s;
    use crate::canvas::cli::{Ctx, command_help, dispatch, handles};
    use serde_json::json;

    fn summary(role: &str) -> CanvasSummary {
        serde_json::from_value(json!({
            "id": "cv1", "name": "Demo App", "frames": 3, "pages": 2, "role": role
        }))
        .unwrap()
    }

    #[test]
    fn drop_is_for_the_owner_and_asks_with_what_goes() {
        assert!(handles(&s(&["drop", "cv1", "--yes"])));
        assert!(handles(&s(&["snapshot", "cv1"])));
        assert!(command_help("drop").is_some() && command_help("snapshot").is_some());
        need_owner(&summary("owner")).unwrap();
        let Err(Fail::Msg(m)) = need_owner(&summary("editor")) else {
            panic!("an editor may not drop");
        };
        assert!(m.contains("you are editor on Demo App (cv1)"), "{m}");
        let Err(Fail::Msg(m)) = need_owner(&summary("")) else {
            panic!("no role may not drop");
        };
        assert!(m.contains("you are not on"), "{m}");
        assert_eq!(
            prompt(&summary("owner")),
            "delete canvas cv1 \"Demo App\" (2 pages, 3 frames) for good? [y/N] "
        );
        let mut one = summary("owner");
        one.pages = 1;
        one.frames = 0;
        assert!(prompt(&one).contains("(1 page, 0 frames)"));
    }

    #[test]
    fn bad_usage_fails_before_any_request() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        let long = "x".repeat(MAX_LABEL + 1);
        for args in [
            s(&["drop"]),
            s(&["drop", "a", "b", "--yes"]),
            s(&["snapshot"]),
            s(&["snapshot", "cv1", "--label", &long]),
        ] {
            let r = dispatch(&mut ctx, &args);
            assert!(matches!(r, Err(Fail::Usage(_, _))), "{args:?}: {r:?}");
        }
        assert!(ctx.client.is_none());
    }

    #[test]
    fn prints_the_version_kept() {
        assert_eq!(
            fmt_snapshot(&json!({"id": "v1", "seq": 42, "bytes": 3000})),
            "v1 seq 42 3k\n"
        );
        assert_eq!(
            fmt_dropped(&json!({
                "deleted": "cv1",
                "snapshot": {"id": "v2", "seq": 43, "key": "versions/cv1/43-v2.json.gz"}
            })),
            "deleted cv1 snapshot v2 seq 43\n"
        );
    }
}
