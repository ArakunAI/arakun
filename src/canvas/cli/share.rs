//! `create`, `share`, `unshare` and `access`: a new canvas and who can open it.

use serde_json::Value;

use super::{Ctx, Fail, Res, canvas_id, one_pos, parse, table};

/// This group's lines in `arakun canvas --help`, under "Write".
pub(super) const HELP: &str = "  create <name>                       new canvas; prints its id
  share <canvas> <github-id> --role editor|viewer
                                      give an account access (owner only)
  unshare <canvas> <github-id>        take it away
  access <canvas>                     who has access: account role
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "create",
        "arakun canvas create <name> [--id ID]\n  A new canvas with one page; prints: id name page.\n",
    ),
    (
        "share",
        "arakun canvas share <canvas> <github-id> --role editor|viewer\n  Gives that GitHub account access to the canvas (owner only); prints: account role.\n  <github-id> is the number (github.com/<login>'s id: `gh api users/<login> --jq .id`).\n  Run it again with the other role to change it. The account must already be let in\n  to canvas.arakun.ai; the server says so when it is not. Viewers read, editors edit.\n",
    ),
    (
        "unshare",
        "arakun canvas unshare <canvas> <github-id>\n  Takes that account's access away (owner only); prints: account role.\n  The only owner cannot be removed.\n",
    ),
    (
        "access",
        "arakun canvas access <canvas>\n  Who has access (owner only): account role, owners first.\n",
    ),
];

pub(super) fn create<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("create", args, &["--id"], &[])?;
    let name = one_pos("create", &a, "name")?;
    let r = ctx.client()?.create_canvas(&name, a.val("--id"))?;
    ctx.known.add_canvases([r.value.id.as_str()]);
    if ctx.json {
        return ctx.json(&r.json);
    }
    let page = r.value.pages.first().map_or("", |p| p.id.as_str());
    ctx.print(&format!("{} {} page {page}\n", r.value.id, r.value.name))
}

/// A GitHub id: digits only. A login is not accepted, since nothing the canvas server can
/// reach resolves one.
fn github_id(cmd: &'static str, arg: &str) -> Res<String> {
    if !arg.is_empty() && arg.len() <= 20 && arg.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(arg.to_string());
    }
    Err(Fail::Usage(
        cmd,
        format!("{arg} is not a GitHub id (digits); find one with `gh api users/{arg} --jq .id`"),
    ))
}

pub(super) fn share<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("share", args, &["--role"], &[])?;
    let [canvas, account] = a.pos.as_slice() else {
        return Err(Fail::Usage(
            "share",
            "share <canvas> <github-id> --role R".into(),
        ));
    };
    let role = match a.val("--role") {
        Some(r @ ("editor" | "viewer")) => r,
        Some(_) => return Err(Fail::Usage("share", "--role is editor or viewer".into())),
        None => {
            return Err(Fail::Usage(
                "share",
                "--role editor|viewer is required".into(),
            ));
        }
    };
    let account = github_id("share", account)?;
    let id = canvas_id(ctx, canvas)?;
    let r = ctx.client()?.share(&id, &account, role)?;
    if ctx.json {
        return ctx.json(&r);
    }
    ctx.print(&format!("{account} {role}\n"))
}

pub(super) fn unshare<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("unshare", args, &[], &[])?;
    let [canvas, account] = a.pos.as_slice() else {
        return Err(Fail::Usage(
            "unshare",
            "unshare <canvas> <github-id>".into(),
        ));
    };
    let account = github_id("unshare", account)?;
    let id = canvas_id(ctx, canvas)?;
    let r = ctx.client()?.unshare(&id, &account)?;
    if ctx.json {
        return ctx.json(&r);
    }
    let role = r.get("role").and_then(Value::as_str).unwrap_or("");
    ctx.print(&format!("{account} {role}\n"))
}

pub(super) fn access<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("access", args, &[], &[])?;
    let canvas = one_pos("access", &a, "canvas")?;
    let id = canvas_id(ctx, &canvas)?;
    let r = ctx.client()?.access(&id)?;
    if ctx.json {
        return ctx.json(&r);
    }
    ctx.print(&fmt_access(&r))
}

fn fmt_access(v: &Value) -> String {
    let mut rows = vec![vec!["account".to_string(), "role".to_string()]];
    let mut list: Vec<(&str, &str)> = v
        .get("access")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|e| {
            (
                e.get("account").and_then(Value::as_str).unwrap_or(""),
                e.get("role").and_then(Value::as_str).unwrap_or(""),
            )
        })
        .collect();
    list.sort_by_key(|(_, role)| match *role {
        "owner" => 0,
        "editor" => 1,
        _ => 2,
    });
    rows.extend(list.into_iter().map(|(a, r)| vec![a.into(), r.into()]));
    table(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::s;
    use crate::canvas::cli::{command_help, handles};
    use serde_json::json;

    #[test]
    fn share_takes_a_github_id_and_lists_owners_first() {
        assert_eq!(github_id("share", "65110807").unwrap(), "65110807");
        assert!(matches!(
            github_id("share", "dani"),
            Err(Fail::Usage("share", _))
        ));
        assert!(matches!(
            github_id("share", ""),
            Err(Fail::Usage("share", _))
        ));
        assert!(handles(&s(&["share", "cv", "1", "--role", "viewer"])));
        assert!(command_help("share").is_some() && command_help("unshare").is_some());
        let out = fmt_access(&json!({"access": [
            {"account": "777", "role": "viewer"},
            {"account": "1", "role": "owner"},
        ]}));
        assert!(out.find("owner").unwrap() < out.find("viewer").unwrap());
    }
}
