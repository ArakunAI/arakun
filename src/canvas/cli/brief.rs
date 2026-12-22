//! `brief` and `decide`: a canvas's guidelines and the decisions made on it, which an
//! agent reads before it designs there.

use serde_json::json;

use super::{Ctx, Fail, Res, applied, canvas_id, one_pos, parse, stdin_text};
use crate::canvas::client::{Brief, Op};

/// This group's line in `arakun canvas --help`, under "Read".
pub(super) const HELP_READ: &str =
    "  brief <canvas>                      guidelines and decisions; read first\n";

/// This group's lines in `arakun canvas --help`, under "Write".
pub(super) const HELP_WRITE: &str = "  brief set|rm <canvas> <name> …      a guideline
  decide <canvas> --title T …         record a decision
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "brief",
        "arakun canvas brief <canvas>\narakun canvas brief set <canvas> <name> [--title T] [--summary S] [< body.md]\narakun canvas brief rm <canvas> <name>\n  The canvas's guidelines (brand, voice, layout rules: what to follow) and its\n  decisions (what was chosen and why), as Markdown. Read it before designing.\n  set writes the guideline <name>: what it is given changes, the rest stays.\n  The body comes from stdin; an empty stdin leaves it as it was. rm deletes\n  the guideline.\n",
    ),
    (
        "decide",
        "arakun canvas decide <canvas> --title T [--frame F] < body.md\n  Records a decision and why, about frame F if given; `brief` lists them.\n  Prints: id seq.\n",
    ),
];

pub(super) fn brief<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    match args.split_first() {
        Some((sub, rest)) if sub == "set" => set(ctx, rest),
        Some((sub, rest)) if sub == "rm" => {
            let a = parse("brief", rest, &[], &[])?;
            let [canvas, name] = a.pos.as_slice() else {
                return Err(Fail::Usage("brief", "brief rm <canvas> <name>".into()));
            };
            let id = canvas_id(ctx, canvas)?;
            let op = Op::DeleteGuideline { name: name.clone() };
            let r = ctx.client()?.apply(&id, &[op])?;
            applied(ctx, &r)
        }
        _ => read(ctx, args),
    }
}

fn read<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("brief", args, &[], &[])?;
    let canvas = one_pos("brief", &a, "canvas")?;
    let id = canvas_id(ctx, &canvas)?;
    let (brief, json, full) = match ctx.client()?.brief(&id)? {
        Some(b) => (b.value, b.json, true),
        // A server without the route: the index has the same lists without their text.
        None => {
            let state = ctx.client()?.canvas(&id)?.json;
            let pick = |k: &str| state.get(k).cloned().unwrap_or(json!([]));
            let json = json!({"guidelines": pick("guidelines"), "decisions": pick("decisions")});
            let brief = serde_json::from_value(json.clone())
                .map_err(|e| Fail::Msg(format!("the server's brief did not parse: {e}")))?;
            (brief, json, false)
        }
    };
    let has_any = !brief.guidelines.is_empty() || !brief.decisions.is_empty();
    if !full && has_any {
        eprintln!(
            "arakun canvas brief: this canvas server sends titles and summaries only; \
             the texts need a newer one"
        );
    }
    if ctx.json {
        return ctx.json(&json);
    }
    ctx.print(&fmt_brief(&brief))
}

fn set<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("brief", args, &["--title", "--summary"], &[])?;
    let [canvas, name] = a.pos.as_slice() else {
        return Err(Fail::Usage(
            "brief",
            "brief set <canvas> <name> [--title T] [--summary S] [< body.md]".into(),
        ));
    };
    // An empty stdin (a script with nothing piped) keeps the body as it is.
    let body = stdin_text()?.filter(|s| !s.trim().is_empty());
    let op = guideline_op(name, &a, body)?;
    let id = canvas_id(ctx, canvas)?;
    let r = ctx.client()?.apply(&id, &[op])?;
    applied(ctx, &r)
}

fn guideline_op(name: &str, a: &super::Args, body: Option<String>) -> Res<Op> {
    let title = a.val("--title").map(str::to_string);
    let summary = a.val("--summary").map(str::to_string);
    if title.is_none() && summary.is_none() && body.is_none() {
        return Err(Fail::Usage(
            "brief",
            "nothing to set: give --title, --summary or a body on stdin".into(),
        ));
    }
    Ok(Op::SetGuideline {
        name: name.to_string(),
        title,
        summary,
        body,
    })
}

pub(super) fn decide<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("decide", args, &["--title", "--frame"], &[])?;
    let canvas = one_pos("decide", &a, "canvas")?;
    let title = a
        .val("--title")
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| Fail::Usage("decide", "--title is required".into()))?
        .to_string();
    let body = stdin_text()?.unwrap_or_default();
    let op = Op::SaveDecision {
        title,
        body: body.trim_end().to_string(),
        frame: a.val("--frame").map(str::to_string),
    };
    let id = canvas_id(ctx, &canvas)?;
    let r = ctx.client()?.apply(&id, &[op])?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    let did = r
        .value
        .results
        .first()
        .and_then(|x| x.id.clone())
        .unwrap_or_default();
    ctx.print(&format!("{did} seq {}\n", r.value.seq))
}

/// The brief as Markdown: a section per guideline, then one per decision, oldest first.
fn fmt_brief(b: &Brief) -> String {
    if b.guidelines.is_empty() && b.decisions.is_empty() {
        return "no guidelines or decisions yet; add them with `brief set` and `decide`\n".into();
    }
    let mut blocks: Vec<String> = Vec::new();
    // A heading, then the parts that have text, a blank line apart.
    let mut block = |heading: String, parts: &[&str]| {
        let mut b = heading;
        for p in parts
            .iter()
            .map(|p| p.trim_end())
            .filter(|p| !p.trim().is_empty())
        {
            b.push_str("\n\n");
            b.push_str(p);
        }
        blocks.push(b);
    };
    if !b.guidelines.is_empty() {
        block("# Guidelines".into(), &[]);
    }
    for g in &b.guidelines {
        let heading = if g.title.is_empty() || g.title == g.name {
            format!("## {}", g.name)
        } else {
            format!("## {}  [{}]", g.title, g.name)
        };
        let missing = match (&g.body, g.bytes) {
            (None, Some(n)) if n > 0 => format!("({n} bytes of text the server did not send)"),
            _ => String::new(),
        };
        let body = g.body.as_deref().unwrap_or(&missing);
        block(heading, &[g.summary.as_deref().unwrap_or_default(), body]);
    }
    if !b.decisions.is_empty() {
        block("# Decisions".into(), &[]);
    }
    for d in &b.decisions {
        let mut tags = vec![d.id.clone()];
        tags.extend(d.created_at.map(day));
        tags.extend(d.frame.as_ref().map(|f| format!("frame {f}")));
        let heading = format!("## {}  [{}]", d.title, tags.join(", "));
        block(heading, &[d.body.as_deref().unwrap_or_default()]);
    }
    blocks.join("\n\n") + "\n"
}

/// Unix milliseconds as the local day, `2026-12-19` (UTC where the zone is unknown).
fn day(ms: u64) -> String {
    let secs = ms / 1000;
    if let Some(t) = crate::platform::local_time(secs) {
        return format!("{:04}-{:02}-{:02}", t.year, t.month + 1, t.day);
    }
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (y, m, d) = crate::platform::civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::s;
    use serde_json::Value;

    fn brief(v: Value) -> Brief {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn prints_guidelines_then_decisions_as_markdown() {
        // createdAt is noon UTC: the same day in any zone within 12 hours of it.
        let b = brief(json!({
            "guidelines": [
                {"name": "brand", "title": "Brand", "summary": "Amber marks actions.", "body": "Use #ffb547 for buttons only.\n"},
                {"name": "voice", "title": "voice", "summary": null, "body": null, "bytes": 120}
            ],
            "decisions": [
                {"id": "d1", "title": "One CTA per screen", "body": "Two competed.", "frame": "f1", "createdAt": 1_797_681_600_000u64, "createdBy": "7"}
            ]
        }));
        assert_eq!(
            fmt_brief(&b),
            "# Guidelines\n\n\
             ## Brand  [brand]\n\nAmber marks actions.\n\nUse #ffb547 for buttons only.\n\n\
             ## voice\n\n(120 bytes of text the server did not send)\n\n\
             # Decisions\n\n\
             ## One CTA per screen  [d1, 2026-12-19, frame f1]\n\nTwo competed.\n"
        );
    }

    #[test]
    fn an_empty_brief_says_how_to_fill_it() {
        let out = fmt_brief(&Brief::default());
        assert!(out.contains("brief set") && out.contains("decide"), "{out}");
    }

    #[test]
    fn the_index_without_texts_reads_as_a_brief() {
        // `GET /canvases/:id` has these shapes: a guideline's size, a decision without body.
        let b = brief(json!({
            "guidelines": [{"name": "grid", "title": "Grid", "summary": "12 columns", "bytes": 0}],
            "decisions": [{"id": "d2", "title": "Dark first", "frame": null, "createdAt": 43_200_000}]
        }));
        assert_eq!(
            fmt_brief(&b),
            "# Guidelines\n\n## Grid  [grid]\n\n12 columns\n\n\
             # Decisions\n\n## Dark first  [d2, 1970-01-01]\n"
        );
    }

    #[test]
    fn set_sends_only_what_it_is_given() {
        let a = parse(
            "brief",
            &s(&["cv", "brand", "--title", "Brand"]),
            &["--title", "--summary"],
            &[],
        )
        .unwrap();
        let op = guideline_op("brand", &a, None).unwrap();
        assert_eq!(
            op.to_json(),
            json!({"op": "set_guideline", "name": "brand", "title": "Brand"})
        );
        let a = parse(
            "brief",
            &s(&["cv", "brand"]),
            &["--title", "--summary"],
            &[],
        )
        .unwrap();
        let op = guideline_op("brand", &a, Some("text".into())).unwrap();
        assert_eq!(
            op.to_json(),
            json!({"op": "set_guideline", "name": "brand", "body": "text"})
        );
        assert!(matches!(
            guideline_op("brand", &a, None),
            Err(Fail::Usage("brief", _))
        ));
    }

    #[test]
    fn rm_and_decide_send_their_ops() {
        assert_eq!(
            Op::DeleteGuideline { name: "x".into() }.to_json(),
            json!({"op": "set_guideline", "name": "x", "delete": true})
        );
        let op = Op::SaveDecision {
            title: "T".into(),
            body: "why".into(),
            frame: Some("f1".into()),
        };
        assert_eq!(
            op.to_json(),
            json!({"op": "save_decision", "title": "T", "body": "why", "frame": "f1"})
        );
    }
}
