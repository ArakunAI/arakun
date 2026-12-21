//! `ls`, `show`, `pages`, `cat` and `tokens`: what a canvas holds.

use serde_json::{Value, json};

use super::{
    Ctx, Fail, For, Res, canvas_id, canvas_state, fetch_frame, find_page, num, one_pos, parse,
    size, table,
};
use crate::canvas::client::{self, CanvasState, CanvasSummary, Token};

/// This group's lines in `arakun canvas --help`, under "Read".
pub(super) const HELP: &str =
    "  ls                                  canvases: id frames pages size role name
  show <canvas> [--page P]            frames by page: id x,y wxh kb name
  pages <canvas>                      pages: # id frames name
  cat <frame>                         a frame's HTML to stdout
  tokens <canvas> [--css] [--theme T] design tokens, or CSS for a <style>
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "ls",
        "arakun canvas ls\n  Canvases you can open: id frames pages size role name. A canvas you own can be\n  shared with `share`; `role` is yours (owner, editor or viewer).\n",
    ),
    (
        "show",
        "arakun canvas show <canvas> [--page P]\n  Frames grouped by page: id x,y wxh kb name ([locked], [scene] after).\n  --page: id, name or number from `pages`.\n",
    ),
    (
        "pages",
        "arakun canvas pages <canvas>\n  Pages in order: # id frames name.\n",
    ),
    (
        "cat",
        "arakun canvas cat <frame> [--canvas C]\n  The frame's HTML (a scene frame's Rhai), exactly as stored.\n",
    ),
    (
        "tokens",
        "arakun canvas tokens <canvas> [--css] [--theme T]\n  Tokens: name type value, after a line listing the themes.\n  --theme T: that theme's values. --css: a :root block and one\n  [data-doop-theme=\"T\"] block per theme, ready for a <style>.\n",
    ),
];

pub(super) fn ls<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    parse("ls", args, &[], &[]).and_then(|a| {
        a.pos
            .is_empty()
            .then_some(())
            .ok_or(Fail::Usage("ls", "takes no arguments".into()))
    })?;
    let list = ctx.client()?.canvases()?;
    ctx.known
        .add_canvases(list.value.iter().map(|c| c.id.as_str()));
    if ctx.json {
        ctx.json(&list.json)
    } else {
        ctx.print(&fmt_ls(&list.value))
    }
}

pub(super) fn show<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("show", args, &["--page"], &[])?;
    let canvas = one_pos("show", &a, "canvas")?;
    let mut state = canvas_state(ctx, &canvas)?;
    let page = match a.val("--page") {
        Some(p) => Some(find_page(&state.value, p)?.id.clone()),
        None => None,
    };
    if ctx.json {
        if let Some(p) = &page
            && let Some(frames) = state.json.get_mut("frames").and_then(Value::as_array_mut)
        {
            frames.retain(|f| f.get("page").and_then(Value::as_str) == Some(p));
        }
        return ctx.json(&state.json);
    }
    ctx.print(&fmt_show(&state.value, page.as_deref()))
}

pub(super) fn pages<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("pages", args, &[], &[])?;
    let canvas = one_pos("pages", &a, "canvas")?;
    let state = canvas_state(ctx, &canvas)?;
    if ctx.json {
        let pages = state.json.get("pages").cloned().unwrap_or(Value::Null);
        return ctx.json(&json!({"pages": pages}));
    }
    ctx.print(&fmt_pages(&state.value))
}

pub(super) fn cat<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("cat", args, &["--canvas"], &[])?;
    let frame = one_pos("cat", &a, "frame")?;
    let canvas = match a.val("--canvas") {
        Some(c) => Some(canvas_id(ctx, c)?),
        None => None,
    };
    if ctx.json {
        let f = fetch_frame(ctx, &frame, canvas.as_deref(), For::Read)?;
        return ctx.json(&f.json);
    }
    let learned = match &canvas {
        Some(_) => None,
        None => ctx.known()?.canvas_of(&frame).map(str::to_string),
    };
    let html = match ctx
        .client()?
        .frame_source(&frame, canvas.as_deref().or(learned.as_deref()))
    {
        // Gone from where an earlier run saw it: ask the index, which says what is true.
        Err(client::Error::NotFound(_)) if learned.is_some() => {
            ctx.known.drop_frame(&frame);
            fetch_frame(ctx, &frame, None, For::Read)?.value.source
        }
        r => r?,
    };
    ctx.print(&html)
}

pub(super) fn tokens<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("tokens", args, &["--theme"], &["--css"])?;
    let canvas = one_pos("tokens", &a, "canvas")?;
    let state = canvas_state(ctx, &canvas)?;
    let s = &state.value;
    if let Some(th) = a.val("--theme")
        && !s.themes.iter().any(|t| t == th)
    {
        return Err(Fail::Msg(format!(
            "no theme {th}; the themes are: {}",
            s.themes.join(" ")
        )));
    }
    if ctx.json {
        let pick = |k: &str| state.json.get(k).cloned().unwrap_or(Value::Null);
        return ctx.json(&json!({"tokens": pick("tokens"), "themes": pick("themes")}));
    }
    if a.has("--css") {
        return ctx.print(&tokens_css(&s.tokens, &s.themes));
    }
    ctx.print(&fmt_tokens(&s.tokens, &s.themes, a.val("--theme")))
}

fn fmt_ls(list: &[CanvasSummary]) -> String {
    let mut rows = vec![vec![
        "id".into(),
        "frames".into(),
        "pages".into(),
        "size".into(),
        "role".into(),
        "name".into(),
    ]];
    for c in list {
        rows.push(vec![
            c.id.clone(),
            c.frames.to_string(),
            c.pages.to_string(),
            size(c.bytes),
            c.role.clone(),
            c.name.clone(),
        ]);
    }
    table(&rows)
}

fn fmt_show(state: &CanvasState, page: Option<&str>) -> String {
    let mut out = format!(
        "{} ({}) seq {} · {} pages · {} frames\n",
        state.name,
        state.id,
        state.seq,
        state.pages.len(),
        state.frames.len()
    );
    let pages: Vec<_> = state
        .pages
        .iter()
        .filter(|p| page.is_none_or(|id| id == p.id))
        .collect();
    // Every frame row goes through one table so the columns line up across pages;
    // the page lines go in between afterwards.
    let mut rows: Vec<Vec<String>> = vec![vec![
        "id".into(),
        "x,y".into(),
        "wxh".into(),
        "kb".into(),
        "name".into(),
    ]];
    let mut counts = Vec::new();
    for p in &pages {
        let frames: Vec<_> = state.frames.iter().filter(|f| f.page == p.id).collect();
        counts.push(frames.len());
        for f in frames {
            let mut name = f.name.clone();
            if f.kind != "html" {
                name.push_str(&format!(" [{}]", f.kind));
            }
            if f.locked {
                name.push_str(" [locked]");
            }
            rows.push(vec![
                f.id.clone(),
                format!("{},{}", num(f.x), num(f.y)),
                format!("{}x{}", num(f.w), num(f.h)),
                size(f.bytes),
                name,
            ]);
        }
    }
    let aligned = table(&rows);
    let mut lines = aligned.lines();
    if let Some(l) = lines.next() {
        out.push_str(l);
        out.push('\n');
    }
    for (p, n) in pages.iter().zip(counts) {
        let plural = if n == 1 { "" } else { "s" };
        out.push_str(&format!(
            "# page {} \"{}\" · {n} frame{plural}\n",
            p.id, p.name
        ));
        for l in lines.by_ref().take(n) {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

fn fmt_pages(state: &CanvasState) -> String {
    let mut rows = vec![vec![
        "#".into(),
        "id".into(),
        "frames".into(),
        "name".into(),
    ]];
    for (i, p) in state.pages.iter().enumerate() {
        let n = state.frames.iter().filter(|f| f.page == p.id).count();
        rows.push(vec![
            (i + 1).to_string(),
            p.id.clone(),
            n.to_string(),
            p.name.clone(),
        ]);
    }
    table(&rows)
}

fn fmt_tokens(tokens: &[Token], themes: &[String], theme: Option<&str>) -> String {
    let mut out = String::new();
    if !themes.is_empty() {
        out.push_str(&format!("themes: {}\n", themes.join(" ")));
    }
    let rows: Vec<Vec<String>> = tokens
        .iter()
        .map(|t| {
            let v = theme
                .and_then(|th| t.themes.get(th))
                .unwrap_or(&t.value)
                .clone();
            vec![t.name.clone(), t.kind.clone(), v]
        })
        .collect();
    out.push_str(&table(&rows));
    out
}

/// The tokens as CSS, the way imported frames carry them: a `:root` block, then one
/// block per theme with the values that theme sets.
fn tokens_css(tokens: &[Token], themes: &[String]) -> String {
    let decl = |pairs: Vec<(&str, &str)>| {
        pairs
            .iter()
            .map(|(n, v)| format!("{n}:{v}"))
            .collect::<Vec<_>>()
            .join(";")
    };
    let mut out = format!(
        ":root{{{}}}\n",
        decl(
            tokens
                .iter()
                .map(|t| (t.name.as_str(), t.value.as_str()))
                .collect()
        )
    );
    for th in themes {
        let pairs: Vec<(&str, &str)> = tokens
            .iter()
            .filter_map(|t| t.themes.get(th).map(|v| (t.name.as_str(), v.as_str())))
            .collect();
        if pairs.is_empty() {
            continue;
        }
        out.push_str(&format!(
            ":root[data-doop-theme=\"{th}\"],[data-doop-theme=\"{th}\"]{{{}}}\n",
            decl(pairs)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::state;

    #[test]
    fn formats_canvases_as_a_table() {
        let list: Vec<CanvasSummary> = serde_json::from_value(json!([
            {"id": "Ab3dEf9hJk", "name": "Demo App", "frames": 120, "pages": 12, "bytes": 12582912, "seq": 16, "role": "owner"},
            {"id": "x", "name": "Tiny", "frames": 0, "pages": 1, "bytes": 0, "seq": 0, "role": "editor"}
        ]))
        .unwrap();
        assert_eq!(
            fmt_ls(&list),
            "id          frames  pages  size   role    name\n\
             Ab3dEf9hJk  120     12     12.0M  owner   Demo App\n\
             x           0       1      1k     editor  Tiny\n"
        );
    }

    #[test]
    fn shows_frames_grouped_by_page() {
        let out = fmt_show(&state(), None);
        assert_eq!(
            out,
            "Demo App (cv1) seq 16 · 2 pages · 3 frames\n\
             id   x,y         wxh       kb    name\n\
             # page p1 \"Page 1\" · 2 frames\n\
             f1   0,0         1440x900  102k  Home\n\
             f22  1540,-20.5  390x844   1k    Settings [locked]\n\
             # page p2 \"Onboarding\" · 1 frame\n\
             f3   0,0         800x600   3k    Intro [scene]\n"
        );
        let one = fmt_show(&state(), Some("p2"));
        assert!(one.contains("Intro") && !one.contains("Home"));
    }

    #[test]
    fn formats_pages_tokens_and_css() {
        let st = state();
        assert_eq!(
            fmt_pages(&st),
            "#  id  frames  name\n1  p1  2       Page 1\n2  p2  1       Onboarding\n"
        );
        assert_eq!(
            fmt_tokens(&st.tokens, &st.themes, None),
            "themes: light night\n--bg  color   #000\n--r   radius  4px\n"
        );
        assert!(fmt_tokens(&st.tokens, &st.themes, Some("light")).contains("--bg  color   #fff"));
        assert_eq!(
            tokens_css(&st.tokens, &st.themes),
            ":root{--bg:#000;--r:4px}\n:root[data-doop-theme=\"light\"],[data-doop-theme=\"light\"]{--bg:#fff}\n"
        );
    }
}
