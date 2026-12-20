//! `comp`: list, read, add and change a canvas's components.

use serde_json::{Value, json};

use super::{Ctx, Fail, Res, canvas_id, canvas_state, one_pos, parse, stdin_text, table};
use crate::canvas::client::{self, CanvasState, Op};

/// This group's line in `arakun canvas --help`, under "Read".
pub(super) const HELP_READ: &str = "  comp ls|get <canvas> …              components\n";

/// This group's line in `arakun canvas --help`, under "Write".
pub(super) const HELP_WRITE: &str = "  comp new|set <canvas> …             components\n";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "comp",
    "arakun canvas comp ls <canvas>\narakun canvas comp get <canvas> <comp> [--html]\narakun canvas comp new <canvas> --name N [--signature S] [--description D]\n                       [--usage U] [--frame F] [< source.html]\narakun canvas comp set <canvas> <comp> [--name N] [same flags] [< source.html]\n  Components: HTML with {{prop}} placeholders, shown on a frame of their own.\n  ls: id instances name signature. get: signature, description, usage and source;\n  get --html: its frame's HTML instead.\n  The source comes from stdin when it is not a terminal.\n",
)];

const COMP_FLAGS: &[&str] = &[
    "--name",
    "--signature",
    "--description",
    "--usage",
    "--frame",
];

pub(super) fn comp<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Fail::Usage("comp", "ls, get, new or set?".into()));
    };
    match sub.as_str() {
        "ls" => {
            let a = parse("comp", rest, &[], &[])?;
            let canvas = one_pos("comp", &a, "canvas")?;
            let state = canvas_state(ctx, &canvas)?;
            if ctx.json {
                let c = state.json.get("components").cloned().unwrap_or(Value::Null);
                return ctx.json(&json!({"components": c}));
            }
            ctx.print(&fmt_comps(&state.value))
        }
        "get" => {
            let a = parse("comp", rest, &[], &["--html"])?;
            let [canvas, name] = a.pos.as_slice() else {
                return Err(Fail::Usage("comp", "comp get <canvas> <comp>".into()));
            };
            let canvas = canvas_id(ctx, canvas)?;
            // By id or exact name in one request; a name in another case needs the list.
            let found = match ctx.client()?.component(&canvas, name) {
                Err(client::Error::NotFound(_)) => {
                    let state = ctx.client()?.canvas(&canvas)?;
                    let id = find_comp(&state.value, name)?.id.clone();
                    ctx.client()?.component(&canvas, &id)?
                }
                other => other?,
            };
            let c = &found.value;
            if a.has("--html") {
                let Some(frame) = &c.frame else {
                    return Err(Fail::Msg(format!("{} has no frame", c.name)));
                };
                let html = ctx.client()?.frame_source(frame, Some(&canvas))?;
                return ctx.print(&html);
            }
            if ctx.json {
                return ctx.json(&found.json);
            }
            ctx.print(&fmt_comp(c))
        }
        "new" | "set" => {
            let set = sub == "set";
            let a = parse("comp", rest, COMP_FLAGS, &[])?;
            let (canvas, which) = match (set, a.pos.as_slice()) {
                (false, [c]) => (c.clone(), None),
                (true, [c, n]) => (c.clone(), Some(n.clone())),
                _ => {
                    return Err(Fail::Usage(
                        "comp",
                        if set {
                            "comp set <canvas> <comp> [flags]".into()
                        } else {
                            "comp new <canvas> --name N [flags]".into()
                        },
                    ));
                }
            };
            let state = canvas_state(ctx, &canvas)?;
            let (id, name) = match &which {
                Some(w) => {
                    let c = find_comp(&state.value, w)?;
                    (
                        Some(c.id.clone()),
                        a.val("--name").unwrap_or(&c.name).to_string(),
                    )
                }
                None => {
                    let n = a
                        .val("--name")
                        .ok_or_else(|| Fail::Usage("comp", "--name is required".into()))?;
                    if find_comp(&state.value, n).is_ok() {
                        return Err(Fail::Msg(format!(
                            "a component is named {n} already; change it with `comp set`"
                        )));
                    }
                    (None, n.to_string())
                }
            };
            // An empty stdin (a script with nothing piped) keeps the source as it is.
            let source = stdin_text()?.filter(|s| !s.trim().is_empty());
            let opt = |k: &str| a.val(k).map(str::to_string);
            let op = Op::UpsertComponent {
                id,
                name: name.clone(),
                source,
                signature: opt("--signature"),
                description: opt("--description"),
                usage: opt("--usage"),
                frame: opt("--frame"),
            };
            let r = ctx.client()?.apply(&state.value.id, &[op])?;
            if ctx.json {
                return ctx.json(&r.json);
            }
            let cid = r
                .value
                .results
                .first()
                .and_then(|x| x.id.clone())
                .unwrap_or_default();
            ctx.print(&format!("{cid} {name} seq {}\n", r.value.seq))
        }
        _ => Err(Fail::Usage("comp", format!("no comp {sub}"))),
    }
}

/// `comp get`: the header line, the text fields that are set, then the source.
fn fmt_comp(c: &client::Component) -> String {
    let mut out = format!("{} {} · {} instances", c.id, c.name, c.instances);
    if let Some(f) = &c.frame {
        out.push_str(&format!(" · frame {f}"));
    }
    out.push('\n');
    for (label, v) in [
        ("signature", &c.signature),
        ("description", &c.description),
        ("usage", &c.usage),
    ] {
        if let Some(v) = v.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push_str(&format!("{label}: {}\n", v.trim_end()));
        }
    }
    if !c.source.is_empty() {
        out.push_str("source:\n");
        out.push_str(c.source.trim_end());
        out.push('\n');
    }
    out
}

pub(super) fn find_comp<'a>(state: &'a CanvasState, arg: &str) -> Res<&'a client::ComponentInfo> {
    state
        .components
        .iter()
        .find(|c| c.id == arg)
        .or_else(|| {
            state
                .components
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(arg))
        })
        .ok_or_else(|| {
            Fail::Msg(format!(
                "no component {arg}; `arakun canvas comp ls {}` lists them",
                state.id
            ))
        })
}

fn fmt_comps(state: &CanvasState) -> String {
    let mut rows = vec![vec![
        "id".into(),
        "inst".into(),
        "name".into(),
        "signature".into(),
    ]];
    for c in &state.components {
        rows.push(vec![
            c.id.clone(),
            c.instances.to_string(),
            c.name.clone(),
            c.signature.clone().unwrap_or_default(),
        ]);
    }
    table(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_a_component_with_its_source() {
        let c: client::Component = serde_json::from_value(json!({
            "id": "c1", "name": "Card", "source": "<div>{{title}}</div>\n",
            "signature": "Card(title)", "description": "A card", "usage": "  ",
            "frame": "f9", "instances": 3
        }))
        .unwrap();
        assert_eq!(
            fmt_comp(&c),
            "c1 Card · 3 instances · frame f9\nsignature: Card(title)\ndescription: A card\nsource:\n<div>{{title}}</div>\n"
        );
    }
}
