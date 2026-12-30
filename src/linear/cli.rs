//! `arakun linear …`: read and move Linear issues from the command line, so
//! an agent needs neither an MCP server nor a browser. It uses the key the
//! Linear tab saved in the keyring and never prints it. One query per
//! command where Linear allows; the writes read what they need in one query
//! first, then change it with one mutation.

use std::io::Read;

use serde_json::{Value, json};

use super::Session;

/// The same rows `arakun help` prints, for a mistake in the arguments.
fn usage() -> String {
    crate::cli::usage("linear").unwrap_or_default()
}

const MOST: usize = 250;
const DEFAULT_COUNT: usize = 30;

#[derive(Debug, PartialEq)]
enum Body {
    Text(String),
    Stdin,
}

#[derive(Debug, PartialEq)]
enum Cmd {
    Show {
        ids: Vec<String>,
        json: bool,
    },
    List {
        state: Option<String>,
        assignee: Option<String>,
        team: Option<String>,
        count: usize,
        json: bool,
    },
    State {
        id: String,
        name: String,
    },
    Assign {
        id: String,
        who: Who,
    },
    Comment {
        id: String,
        body: Body,
    },
}

#[derive(Debug, PartialEq)]
enum Who {
    Me,
    Nobody,
    Name(String),
}

/// An identifier like `ARAKUN-32`, upper-cased.
fn issue_id(arg: &str) -> Result<String, String> {
    let ok = arg.split_once('-').is_some_and(|(team, n)| {
        !team.is_empty()
            && team.chars().all(|c| c.is_ascii_alphanumeric())
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
    });
    if ok {
        Ok(arg.to_ascii_uppercase())
    } else {
        Err(format!("`{arg}` is not an issue identifier like ARAKUN-32"))
    }
}

fn value_of<'a>(flag: &str, it: &mut impl Iterator<Item = &'a String>) -> Result<String, String> {
    it.next()
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    let Some((cmd, rest)) = args.split_first() else {
        return Err("a command is missing".into());
    };
    match cmd.as_str() {
        "show" => {
            let json = rest.iter().any(|a| a == "--json");
            let ids = rest
                .iter()
                .filter(|a| *a != "--json")
                .map(|a| issue_id(a))
                .collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() {
                return Err("show needs an issue identifier".into());
            }
            Ok(Cmd::Show { ids, json })
        }
        "list" => {
            let (mut state, mut assignee, mut team) = (None, None, None);
            let (mut count, mut json) = (DEFAULT_COUNT, false);
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--state" => state = Some(value_of(a, &mut it)?),
                    "--assignee" => assignee = Some(value_of(a, &mut it)?),
                    "--team" => team = Some(value_of(a, &mut it)?),
                    "--json" => json = true,
                    "-n" => {
                        let v = value_of(a, &mut it)?;
                        count = v
                            .parse::<usize>()
                            .ok()
                            .filter(|n| (1..=MOST).contains(n))
                            .ok_or_else(|| format!("-n takes a number from 1 to {MOST}"))?;
                    }
                    other => return Err(format!("list does not take `{other}`")),
                }
            }
            Ok(Cmd::List {
                state,
                assignee,
                team,
                count,
                json,
            })
        }
        "state" => match rest {
            [id, name @ ..] if !name.is_empty() => Ok(Cmd::State {
                id: issue_id(id)?,
                name: name.join(" "),
            }),
            _ => Err("state needs an issue identifier and a state name".into()),
        },
        "assign" => match rest {
            [id, who @ ..] if !who.is_empty() => {
                let who = who.join(" ");
                Ok(Cmd::Assign {
                    id: issue_id(id)?,
                    who: match who.to_lowercase().as_str() {
                        "me" => Who::Me,
                        "none" => Who::Nobody,
                        _ => Who::Name(who),
                    },
                })
            }
            _ => Err("assign needs an issue identifier and me, none or a name".into()),
        },
        "comment" => match rest {
            [id, text @ ..] if !text.is_empty() => Ok(Cmd::Comment {
                id: issue_id(id)?,
                body: if text == ["-"] {
                    Body::Stdin
                } else {
                    Body::Text(text.join(" "))
                },
            }),
            _ => Err("comment needs an issue identifier and the text (or - for stdin)".into()),
        },
        other => Err(format!("unknown command `{other}`")),
    }
}

// ---------------------------------------------------------------------------
// Reading what Linear answered.

fn is_closed(state: &Value) -> bool {
    matches!(state["type"].as_str(), Some("completed" | "canceled"))
}

/// Text from Linear made safe for a terminal: titles and links can come from
/// anyone who opens a GitHub issue, so control characters (escape sequences,
/// carriage returns, newlines that would fake extra lines) become spaces.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `ARAKUN-32 [In Progress] Rik Visser: title`.
fn issue_line(issue: &Value) -> String {
    plain(&format!(
        "{} [{}] {}: {}",
        issue["identifier"].as_str().unwrap_or("?"),
        issue["state"]["name"].as_str().unwrap_or("?"),
        issue["assignee"]["name"].as_str().unwrap_or("unassigned"),
        issue["title"].as_str().unwrap_or_default().trim(),
    ))
}

/// The issue's line, then its children and attachments, indented.
fn show_text(issue: &Value) -> String {
    let mut out = issue_line(issue);
    if let Some(meta) = meta_line(issue) {
        out.push_str("\n  ");
        out.push_str(&plain(&meta));
    }
    let children = issue["children"]["nodes"].as_array();
    if let Some(children) = children.filter(|c| !c.is_empty()) {
        let open: Vec<&str> = children
            .iter()
            .filter(|c| !is_closed(&c["state"]))
            .filter_map(|c| c["identifier"].as_str())
            .collect();
        out.push_str(&format!(
            "\n  children {}/{} done",
            children.len() - open.len(),
            children.len()
        ));
        if !open.is_empty() {
            out.push_str(&plain(&format!(": {}", open.join(","))));
        }
    }
    for a in issue["attachments"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        out.push_str("\n  ");
        out.push_str(&plain(&attachment_line(a)));
    }
    out
}

/// `project: Cloud · priority: Urgent · estimate: 3 · labels: Bug, area: app`,
/// with only the parts the issue has: what an agent needs to weigh it.
fn meta_line(issue: &Value) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(p) = issue["project"]["name"].as_str() {
        parts.push(format!("project: {p}"));
    }
    if let Some(p) = issue["priorityLabel"]
        .as_str()
        .filter(|p| *p != "No priority")
    {
        parts.push(format!("priority: {p}"));
    }
    if let Some(e) = issue["estimate"].as_f64() {
        parts.push(format!("estimate: {e}"));
    }
    let labels: Vec<&str> = issue["labels"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["name"].as_str())
        .collect();
    if !labels.is_empty() {
        parts.push(format!("labels: {}", labels.join(", ")));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// One attachment, saying what it is: a GitHub link becomes `pr` or `issue`
/// with its repository, so an agent knows which command reads it.
fn attachment_line(a: &Value) -> String {
    let url = a["url"].as_str().unwrap_or_default();
    let title = a["title"].as_str().unwrap_or_default().trim();
    let github = url
        .strip_prefix("https://github.com/")
        .map(|rest| rest.splitn(5, '/').collect::<Vec<_>>())
        .filter(|p| p.len() >= 4 && matches!(p[2], "pull" | "issues"));
    match github {
        Some(p) => {
            let kind = if p[2] == "pull" { "pr" } else { "issue" };
            let number = p[3].split(['#', '?']).next().unwrap_or(p[3]);
            let title = title.trim_start_matches(&format!("#{number}")).trim();
            format!("{kind} {}/{}#{number}: {title}", p[0], p[1])
        }
        None if title.is_empty() => format!("link {url}"),
        None => format!("link {url}: {title}"),
    }
}

/// The id and name of the state called `wanted` (any case) among `states`;
/// the error lists the names that are valid.
fn resolve_state(states: &Value, wanted: &str) -> Result<(String, String), String> {
    let nodes = states.as_array().map(Vec::as_slice).unwrap_or_default();
    let found = nodes.iter().find(|s| {
        s["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(wanted.trim()))
    });
    match found {
        Some(s) => Ok((
            s["id"].as_str().unwrap_or_default().to_string(),
            s["name"].as_str().unwrap_or_default().to_string(),
        )),
        None => {
            let names: Vec<&str> = nodes.iter().filter_map(|s| s["name"].as_str()).collect();
            Err(format!(
                "no state called `{wanted}`; this team has: {}",
                names.join(", ")
            ))
        }
    }
}

/// The user called `wanted` by name or display name, any case. Only when no
/// one is called exactly that, a part of a name that fits one user.
fn match_user(users: &Value, wanted: &str) -> Result<(String, String), String> {
    let wanted = wanted.trim().to_lowercase();
    let active: Vec<&Value> = users
        .as_array()
        .into_iter()
        .flatten()
        .filter(|u| u["active"].as_bool() != Some(false))
        .collect();
    let by = |u: &Value, same: &dyn Fn(&str) -> bool| {
        ["name", "displayName"]
            .iter()
            .any(|k| u[*k].as_str().is_some_and(|n| same(&n.to_lowercase())))
    };
    let mut hits: Vec<&Value> = active
        .iter()
        .copied()
        .filter(|u| by(u, &|n| n == wanted))
        .collect();
    if hits.is_empty() {
        hits = active
            .iter()
            .copied()
            .filter(|u| by(u, &|n| n.contains(&wanted)))
            .collect();
    }
    match hits.as_slice() {
        [u] => Ok((
            u["id"].as_str().unwrap_or_default().to_string(),
            u["name"].as_str().unwrap_or_default().to_string(),
        )),
        [] => Err(format!("no user called `{wanted}`")),
        many => Err(format!(
            "`{wanted}` fits more than one user: {}",
            many.iter()
                .filter_map(|u| u["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

// ---------------------------------------------------------------------------
// Asking Linear.

const FIELDS: &str = "identifier title state { name type } assignee { name }";

fn show_query(n: usize) -> String {
    let params: Vec<String> = (0..n).map(|i| format!("$a{i}: String!")).collect();
    let issues: Vec<String> = (0..n)
        .map(|i| format!("i{i}: issue(id: $a{i}) {{ ...F }}"))
        .collect();
    format!(
        "query({}) {{ {} }} fragment F on Issue {{ {FIELDS} \
         priorityLabel estimate project {{ name }} labels(first: 20) {{ nodes {{ name }} }} \
         children(first: 50) {{ nodes {{ identifier state {{ type }} }} }} \
         attachments(first: 20) {{ nodes {{ title url }} }} }}",
        params.join(", "),
        issues.join(" ")
    )
}

fn show(s: &Session, ids: &[String], as_json: bool) -> Result<String, String> {
    let vars: serde_json::Map<String, Value> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (format!("a{i}"), json!(id)))
        .collect();
    let data = call(s, &show_query(ids.len()), Value::Object(vars))?;
    let issues = shown(&data, ids.len());
    Ok(if as_json {
        serde_json::to_string_pretty(&issues).unwrap_or_default()
    } else {
        issues.iter().map(show_text).collect::<Vec<_>>().join("\n")
    })
}

/// The `n` issues in the answer to [`show_query`], which `--json` prints as they are.
fn shown(data: &Value, n: usize) -> Vec<Value> {
    (0..n).map(|i| data[format!("i{i}")].clone()).collect()
}

fn list_query() -> String {
    format!(
        "query($n: Int!, $f: IssueFilter) {{ issues(first: $n, filter: $f, orderBy: updatedAt) \
         {{ nodes {{ {FIELDS} }} }} }}"
    )
}

fn list_filter(state: Option<&str>, assignee: Option<&str>, team: Option<&str>) -> Value {
    let mut f = serde_json::Map::new();
    if let Some(s) = state {
        f.insert("state".into(), json!({"name": {"eqIgnoreCase": s}}));
    }
    match assignee {
        Some(a) if a.eq_ignore_ascii_case("me") => {
            f.insert("assignee".into(), json!({"isMe": {"eq": true}}));
        }
        Some(a) => {
            f.insert(
                "assignee".into(),
                json!({"or": [{"name": {"eqIgnoreCase": a}}, {"displayName": {"eqIgnoreCase": a}}]}),
            );
        }
        None => {}
    }
    if let Some(t) = team {
        f.insert("team".into(), json!({"key": {"eqIgnoreCase": t}}));
    }
    Value::Object(f)
}

fn list(
    s: &Session,
    (state, assignee, team): (Option<&str>, Option<&str>, Option<&str>),
    count: usize,
    as_json: bool,
) -> Result<String, String> {
    let vars = json!({"n": count, "f": list_filter(state, assignee, team)});
    let data = call(s, &list_query(), vars)?;
    let nodes = data["issues"]["nodes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok(if as_json {
        serde_json::to_string_pretty(&nodes).unwrap_or_default()
    } else {
        nodes.iter().map(issue_line).collect::<Vec<_>>().join("\n")
    })
}

fn set_state(s: &Session, id: &str, wanted: &str) -> Result<String, String> {
    let data = call(
        s,
        "query($id: String!) { issue(id: $id) { id identifier state { name } \
         team { states { nodes { id name } } } } }",
        json!({"id": id}),
    )?;
    let issue = &data["issue"];
    let (state_id, name) = resolve_state(&issue["team"]["states"]["nodes"], wanted)?;
    let was = issue["state"]["name"].as_str().unwrap_or("?");
    let done = call(
        s,
        "mutation($id: String!, $s: String!) { issueUpdate(id: $id, input: {stateId: $s}) \
         { success } }",
        json!({"id": issue["id"], "s": state_id}),
    )?;
    succeeded(&done["issueUpdate"])?;
    Ok(format!("{id}: {was} -> {name}"))
}

fn assign(s: &Session, id: &str, who: &Who) -> Result<String, String> {
    let users = if matches!(who, Who::Name(_)) {
        " users(first: 250) { nodes { id name displayName active } }"
    } else {
        ""
    };
    let data = call(
        s,
        &format!(
            "query($id: String!) {{ issue(id: $id) {{ id assignee {{ name }} }} \
             viewer {{ id name }}{users} }}"
        ),
        json!({"id": id}),
    )?;
    let (user_id, name) = match who {
        Who::Me => (
            json!(data["viewer"]["id"]),
            data["viewer"]["name"].as_str().unwrap_or("you").to_string(),
        ),
        Who::Nobody => (Value::Null, "nobody".to_string()),
        Who::Name(n) => {
            let (u, name) = match_user(&data["users"]["nodes"], n)?;
            (json!(u), name)
        }
    };
    let issue = &data["issue"];
    let was = issue["assignee"]["name"].as_str().unwrap_or("nobody");
    let done = call(
        s,
        "mutation($id: String!, $u: String) { issueUpdate(id: $id, input: {assigneeId: $u}) \
         { success } }",
        json!({"id": issue["id"], "u": user_id}),
    )?;
    succeeded(&done["issueUpdate"])?;
    Ok(format!("{id}: {was} -> {name}"))
}

fn comment(s: &Session, id: &str, body: &str) -> Result<String, String> {
    // The issue's own id first: a comment is made against it, not its identifier.
    let data = call(
        s,
        "query($id: String!) { issue(id: $id) { id } }",
        json!({"id": id}),
    )?;
    let done = call(
        s,
        "mutation($i: String!, $b: String!) { commentCreate(input: {issueId: $i, body: $b}) \
         { success } }",
        json!({"i": data["issue"]["id"], "b": body}),
    )?;
    succeeded(&done["commentCreate"])?;
    Ok(format!("{id}: commented"))
}

fn succeeded(result: &Value) -> Result<(), String> {
    if result["success"].as_bool() == Some(true) {
        Ok(())
    } else {
        Err("Linear did not make the change".into())
    }
}

fn call(s: &Session, query: &str, variables: Value) -> Result<Value, String> {
    let key = super::key_for(s).map_err(|e| e.message())?;
    arakun_core::linear::call(&key, query, variables).map_err(|e| e.message())
}

// ---------------------------------------------------------------------------

fn read_body(body: Body) -> Result<String, String> {
    let text = match body {
        Body::Text(t) => t,
        Body::Stdin => {
            let mut t = String::new();
            std::io::stdin()
                .read_to_string(&mut t)
                .map_err(|e| format!("could not read stdin: {e}"))?;
            t
        }
    };
    if text.trim().is_empty() {
        return Err("the comment is empty".into());
    }
    Ok(text)
}

fn execute(cmd: Cmd) -> Result<String, String> {
    // Read before the key is: a bad comment asks nothing of the keyring.
    let cmd = match cmd {
        Cmd::Comment { id, body } => Cmd::Comment {
            id,
            body: Body::Text(read_body(body)?),
        },
        other => other,
    };
    let session = super::sessions().into_iter().next().ok_or_else(|| {
        "not signed in to Linear; add a personal API key in Arakun's Linear tab".to_string()
    })?;
    match cmd {
        Cmd::Show { ids, json } => show(&session, &ids, json),
        Cmd::List {
            state,
            assignee,
            team,
            count,
            json,
        } => list(
            &session,
            (state.as_deref(), assignee.as_deref(), team.as_deref()),
            count,
            json,
        ),
        Cmd::State { id, name } => set_state(&session, &id, &name),
        Cmd::Assign { id, who } => assign(&session, &id, &who),
        Cmd::Comment { id, body } => match body {
            Body::Text(t) => comment(&session, &id, &t),
            Body::Stdin => Err("the comment was not read".into()),
        },
    }
}

/// `arakun linear …`. Exit 2 for a mistake in the arguments, 1 when Linear or
/// the keyring failed.
pub fn run(args: &[String]) -> i32 {
    if args.is_empty() || args.iter().any(|a| crate::control::is_help(a)) || args[0] == "help" {
        println!(
            "{}",
            crate::cli::help("linear").unwrap_or_default().trim_end()
        );
        return 0;
    }
    let cmd = match parse(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("arakun linear: {e}\nusage: {}", usage());
            return 2;
        }
    };
    match execute(cmd) {
        Ok(out) => {
            println!("{out}");
            0
        }
        Err(e) => {
            eprintln!("arakun linear: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_shape::Shape;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn show_takes_identifiers_and_json() {
        assert_eq!(
            parse(&args("show arakun-32 ARAKUN-1 --json")),
            Ok(Cmd::Show {
                ids: vec!["ARAKUN-32".into(), "ARAKUN-1".into()],
                json: true
            })
        );
        assert!(parse(&args("show")).is_err());
        assert!(parse(&args("show nonsense")).is_err());
    }

    #[test]
    fn list_defaults_to_thirty_and_takes_its_flags() {
        let Ok(Cmd::List { count, state, .. }) = parse(&args("list")) else {
            panic!("list did not parse");
        };
        assert_eq!((count, state), (30, None));
        assert_eq!(
            parse(&args(
                "list --state In_Progress --assignee me --team ARAKUN -n 5 --json"
            )),
            Ok(Cmd::List {
                state: Some("In_Progress".into()),
                assignee: Some("me".into()),
                team: Some("ARAKUN".into()),
                count: 5,
                json: true
            })
        );
        assert!(parse(&args("list -n 0")).is_err());
        assert!(parse(&args("list -n")).is_err());
        assert!(parse(&args("list --nope")).is_err());
    }

    #[test]
    fn state_joins_a_name_of_several_words() {
        assert_eq!(
            parse(&args("state ARAKUN-32 In Progress")),
            Ok(Cmd::State {
                id: "ARAKUN-32".into(),
                name: "In Progress".into()
            })
        );
        assert!(parse(&args("state ARAKUN-32")).is_err());
    }

    #[test]
    fn assign_knows_me_none_and_names() {
        let who = |s: &str| match parse(&args(s)) {
            Ok(Cmd::Assign { who, .. }) => who,
            other => panic!("{other:?}"),
        };
        assert_eq!(who("assign ARAKUN-1 me"), Who::Me);
        assert_eq!(who("assign ARAKUN-1 NONE"), Who::Nobody);
        assert_eq!(
            who("assign ARAKUN-1 Rik Visser"),
            Who::Name("Rik Visser".into())
        );
        assert!(parse(&args("assign ARAKUN-1")).is_err());
    }

    #[test]
    fn comment_takes_text_or_stdin() {
        assert_eq!(
            parse(&args("comment ARAKUN-1 looks good")),
            Ok(Cmd::Comment {
                id: "ARAKUN-1".into(),
                body: Body::Text("looks good".into())
            })
        );
        assert_eq!(
            parse(&args("comment ARAKUN-1 -")),
            Ok(Cmd::Comment {
                id: "ARAKUN-1".into(),
                body: Body::Stdin
            })
        );
        assert!(parse(&args("comment ARAKUN-1")).is_err());
        assert!(parse(&args("frobnicate")).is_err());
    }

    #[test]
    fn a_state_is_found_in_any_case_or_the_valid_names_are_listed() {
        let states = json!([{"id": "s1", "name": "Todo"}, {"id": "s2", "name": "In Progress"}]);
        assert_eq!(
            resolve_state(&states, "in progress"),
            Ok(("s2".into(), "In Progress".into()))
        );
        let e = resolve_state(&states, "Doing").unwrap_err();
        assert!(e.contains("Todo, In Progress"), "{e}");
    }

    #[test]
    fn users_match_by_name_or_display_name() {
        let users = json!([
            {"id": "u1", "name": "Rik Visser", "displayName": "rik", "active": true},
            {"id": "u2", "name": "Rikke Jansen", "displayName": "rikke", "active": true},
            {"id": "u3", "name": "Gone Person", "displayName": "gone", "active": false}
        ]);
        assert_eq!(match_user(&users, "RIK").unwrap().0, "u1");
        assert_eq!(match_user(&users, "rik visser").unwrap().0, "u1");
        assert_eq!(match_user(&users, "jansen").unwrap().0, "u2");
        // "ri" is part of two names, and no one is called that.
        assert!(
            match_user(&users, "ri")
                .unwrap_err()
                .contains("more than one")
        );
        assert!(match_user(&users, "gone").is_err());
        assert!(match_user(&users, "nobody").is_err());
    }

    fn fixture() -> Value {
        json!({
            "identifier": "ARAKUN-32", "title": " Add the thing ",
            "state": {"name": "In Progress", "type": "started"},
            "assignee": {"name": "Rik Visser"},
            "children": {"nodes": [
                {"identifier": "ARAKUN-1", "state": {"type": "started"}},
                {"identifier": "ARAKUN-2", "state": {"type": "unstarted"}},
                {"identifier": "ARAKUN-3", "state": {"type": "completed"}},
                {"identifier": "ARAKUN-4", "state": {"type": "canceled"}},
                {"identifier": "ARAKUN-5", "state": {"type": "completed"}}
            ]},
            "attachments": {"nodes": [
                {"title": "#12 Fix it", "url": "https://github.com/ArakunAI/arakun/issues/12"},
                {"title": "fix: the thing", "url": "https://github.com/ArakunAI/arakun.ai/pull/7"},
                {"title": null, "url": "https://x"}
            ]}
        })
    }

    #[test]
    fn show_prints_the_line_children_and_attachments() {
        assert_eq!(
            show_text(&fixture()),
            "ARAKUN-32 [In Progress] Rik Visser: Add the thing\n  \
             children 3/5 done: ARAKUN-1,ARAKUN-2\n  \
             issue ArakunAI/arakun#12: Fix it\n  \
             pr ArakunAI/arakun.ai#7: fix: the thing\n  \
             link https://x"
        );
    }

    #[test]
    fn show_says_project_priority_estimate_and_labels_when_set() {
        let issue = json!({"identifier": "A-1", "title": "t", "state": {"name": "Todo"},
            "assignee": null, "children": {"nodes": []}, "attachments": {"nodes": []},
            "project": {"name": "Cloud"}, "priorityLabel": "Urgent", "estimate": 3.0,
            "labels": {"nodes": [{"name": "Bug"}, {"name": "area: app"}]}});
        assert_eq!(
            show_text(&issue),
            "A-1 [Todo] unassigned: t\n  project: Cloud · priority: Urgent · estimate: 3 · labels: Bug, area: app"
        );
        let none = json!({"priorityLabel": "No priority", "labels": {"nodes": []}});
        assert_eq!(meta_line(&none), None);
    }

    #[test]
    fn linear_text_cannot_inject_terminal_codes_or_lines() {
        let issue = json!({"identifier": "A-1", "title": "ok\u{1b}[2J\nARAKUN-9 [Done] fake",
            "state": {"name": "Todo"}, "assignee": null, "children": {"nodes": []},
            "attachments": {"nodes": [{"title": "t\r\u{7}", "url": "https://x"}]}});
        let out = show_text(&issue);
        assert!(!out.chars().any(|c| c.is_control() && c != '\n'));
        assert_eq!(out.lines().count(), 2);
    }

    #[test]
    fn an_unassigned_issue_without_children_is_one_line() {
        let issue = json!({"identifier": "A-1", "title": "t", "state": {"name": "Todo"},
            "assignee": null, "children": {"nodes": []}, "attachments": {"nodes": []}});
        assert_eq!(show_text(&issue), "A-1 [Todo] unassigned: t");
        assert_eq!(issue_line(&issue), "A-1 [Todo] unassigned: t");
    }

    #[test]
    fn the_show_query_has_one_alias_per_issue() {
        let q = show_query(2);
        assert!(q.contains("i0: issue(id: $a0)") && q.contains("i1: issue(id: $a1)"));
    }

    #[test]
    fn the_list_filter_has_only_what_was_asked() {
        assert_eq!(list_filter(None, None, None), json!({}));
        let f = list_filter(Some("Done"), Some("me"), Some("ARAKUN"));
        assert_eq!(f["assignee"], json!({"isMe": {"eq": true}}));
        assert_eq!(f["state"]["name"]["eqIgnoreCase"], "Done");
        assert_eq!(f["team"]["key"]["eqIgnoreCase"], "ARAKUN");
        let by_name = list_filter(None, Some("Rik"), None);
        assert_eq!(
            by_name["assignee"]["or"][1]["displayName"]["eqIgnoreCase"],
            "Rik"
        );
    }

    /// The fields a query asks for, as the paths they have in the answer.
    fn asked(selection: &str) -> std::collections::BTreeSet<String> {
        let (mut out, mut open, mut last) = (std::collections::BTreeSet::new(), vec![], "");
        let mut in_args = false;
        for word in selection.split_whitespace() {
            in_args |= word.contains('(');
            let name = word.split('(').next().unwrap_or_default();
            match word {
                "{" => open.push(last),
                "}" => {
                    open.pop();
                }
                _ if !name.is_empty() && (!in_args || word.contains('(')) => {
                    last = name;
                    out.insert([open.as_slice(), &[name]].concat().join("."));
                }
                _ => {}
            }
            in_args &= !word.contains(')');
        }
        out
    }

    fn given(value: &Value, at: &str, out: &mut std::collections::BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (name, value) in map {
                    let path = format!("{at}{name}");
                    given(value, &format!("{path}."), out);
                    out.insert(path);
                }
            }
            Value::Array(items) => items.iter().for_each(|v| given(v, at, out)),
            _ => {}
        }
    }

    /// Linear answers with the fields asked for, so the samples have to be those.
    fn assert_asked(query: &str, samples: &[Value]) {
        let selection = query.split_once("on Issue {").map(|(_, s)| s);
        let selection = selection.or(query.split_once("nodes {").map(|(_, s)| s));
        let selection = selection.unwrap().replace("}", " } ");
        let mut fields = std::collections::BTreeSet::new();
        for sample in samples {
            given(sample, "", &mut fields);
        }
        assert_eq!(asked(&selection), fields);
    }

    #[test]
    fn json_shape_of_linear_issues() {
        let mut full = fixture();
        full["project"] = json!({"name": "Cloud"});
        full["priorityLabel"] = json!("Urgent");
        full["estimate"] = json!(2.5);
        full["labels"] = json!({"nodes": [{"name": "Bug"}]});
        let mut bare = full.clone();
        for field in ["assignee", "estimate", "project"] {
            bare[field] = Value::Null;
        }
        let issues = shown(&json!({"i0": full, "i1": bare}), 2);
        assert_asked(&show_query(2), &issues);
        Shape::new("arakun linear show --json", [Value::Array(issues.clone())]).check();

        let listed: Vec<Value> = issues
            .into_iter()
            .map(|mut issue| {
                let of_show = issue.as_object_mut().unwrap();
                of_show.retain(|k, _| FIELDS.split(' ').any(|f| f == k));
                issue
            })
            .collect();
        assert_asked(&list_query(), &listed);
        Shape::new("arakun linear list --json", [Value::Array(listed)]).check();
    }
}
