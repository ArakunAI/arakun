//! `page`: add, rename and reorder a canvas's pages.

use super::{Ctx, Fail, Res, applied, canvas_id, canvas_state, find_page, parse};
use crate::canvas::client::{Op, PageRef};

/// This group's line in `arakun canvas --help`, under "Write".
pub(super) const HELP: &str = "  page new|rename|mv <canvas> …       pages\n";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "page",
    "arakun canvas page new <canvas> --name N [--to POS]\narakun canvas page rename <canvas> <page> --name N\narakun canvas page mv <canvas> <page> --to POS\n  POS counts from 1, as `pages` numbers them. new prints: id name.\n",
)];

pub(super) fn page<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Fail::Usage("page", "new, rename or mv?".into()));
    };
    let a = parse("page", rest, &["--name", "--to"], &[])?;
    let to = a
        .val("--to")
        .map(|s| {
            s.parse::<usize>()
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(|| Fail::Usage("page", format!("--to {s}: a position from 1")))
        })
        .transpose()?;
    match (sub.as_str(), a.pos.as_slice()) {
        ("new", [canvas]) => {
            let name = a
                .val("--name")
                .ok_or_else(|| Fail::Usage("page", "--name is required".into()))?
                .to_string();
            let id = canvas_id(ctx, canvas)?;
            let op = Op::CreatePage {
                name: name.clone(),
                index: to.map(|n| n - 1),
            };
            let r = ctx.client()?.apply(&id, &[op])?;
            if ctx.json {
                return ctx.json(&r.json);
            }
            let pid = r
                .value
                .results
                .first()
                .and_then(|x| x.id.clone())
                .unwrap_or_default();
            ctx.print(&format!("{pid} {name} seq {}\n", r.value.seq))
        }
        ("rename", [canvas, page]) => {
            let name = a
                .val("--name")
                .ok_or_else(|| Fail::Usage("page", "--name is required".into()))?
                .to_string();
            let state = canvas_state(ctx, canvas)?.value;
            let page = find_page(&state, page)?.id.clone();
            let r = ctx
                .client()?
                .apply(&state.id, &[Op::RenamePage { page, name }])?;
            applied(ctx, &r)
        }
        ("mv", [canvas, page]) => {
            let to = to.ok_or_else(|| Fail::Usage("page", "--to is required".into()))?;
            let state = canvas_state(ctx, canvas)?.value;
            let page = find_page(&state, page)?.id.clone();
            let order = reorder(&state.pages, &page, to - 1);
            let r = ctx
                .client()?
                .apply(&state.id, &[Op::ReorderPages { order }])?;
            applied(ctx, &r)
        }
        _ => Err(Fail::Usage("page", String::new())),
    }
}

/// The page ids with `page` moved to `index` (clamped to the end).
fn reorder(pages: &[PageRef], page: &str, index: usize) -> Vec<String> {
    let mut order: Vec<String> = pages
        .iter()
        .map(|p| p.id.clone())
        .filter(|id| id != page)
        .collect();
    order.insert(index.min(order.len()), page.to_string());
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::{s, state};

    #[test]
    fn reorders_pages_to_a_position() {
        let st = state();
        assert_eq!(reorder(&st.pages, "p2", 0), s(&["p2", "p1"]));
        assert_eq!(reorder(&st.pages, "p1", 9), s(&["p2", "p1"]));
    }
}
