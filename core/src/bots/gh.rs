//! What a `gh` command would do: read, or one of the things the person
//! decides ([`Act`]). What is not known to only read counts as the strictest,
//! so a command added to `gh` later is asked about, never let through.

use super::autonomy::Act;
use super::held::What;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    Reads,
    /// Prints the person's token, which would get around everything here.
    ShowsToken,
    Acts(Vec<Act>, What),
}

/// Commands that only read, or only change this computer.
const READS: &[(&str, &[&str])] = &[
    (
        "pr",
        &[
            "list", "ls", "view", "status", "diff", "checks", "checkout", "co",
        ],
    ),
    ("issue", &["list", "ls", "view", "status"]),
    ("run", &["list", "ls", "view", "watch", "download"]),
    ("workflow", &["list", "ls", "view"]),
    ("repo", &["list", "ls", "view", "clone"]),
    ("release", &["list", "ls", "view", "download"]),
    ("label", &["list", "ls"]),
    ("gist", &["list", "ls", "view", "clone"]),
    ("cache", &["list", "ls"]),
    ("ruleset", &["list", "ls", "view", "check"]),
    (
        "project",
        &["list", "ls", "view", "item-list", "field-list"],
    ),
    ("org", &["list", "ls"]),
    ("auth", &["status"]),
    ("config", &["get", "list", "ls"]),
    ("extension", &["list", "ls", "search"]),
    ("alias", &["list", "ls"]),
    ("variable", &["list", "ls", "get"]),
    ("secret", &["list", "ls"]),
];

/// GraphQL changes that are a comment or an answer to a review.
const COMMENT_MUTATIONS: &[&str] = &[
    "addComment",
    "addPullRequestReviewComment",
    "addPullRequestReviewThread",
    "addPullRequestReviewThreadReply",
    "updateIssueComment",
    "updatePullRequestReviewComment",
    "resolveReviewThread",
    "unresolveReviewThread",
    "minimizeComment",
    "addReaction",
];

/// The value of `flag` (`-X`, `--method`) at `args[i]`, and how many words it
/// took: `-X POST`, `-XPOST`, `--method=POST`.
fn value<'a>(args: &'a [String], i: usize, short: &str, long: &str) -> Option<(&'a str, usize)> {
    let a = args[i].as_str();
    if a == short || a == long {
        return Some((args.get(i + 1).map_or("", String::as_str), 2));
    }
    if let Some(v) = a.strip_prefix(long).and_then(|v| v.strip_prefix('=')) {
        return Some((v, 1));
    }
    if a.starts_with("--") {
        return None;
    }
    let v = a.strip_prefix(short)?;
    Some((v.strip_prefix('=').unwrap_or(v), 1))
}

/// The last value of a flag anywhere in `args`.
pub fn flag<'a>(args: &'a [String], short: &str, long: &str) -> Option<&'a str> {
    (0..args.len())
        .rev()
        .find_map(|i| value(args, i, short, long).map(|(v, _)| v))
}

fn has(args: &[String], flags: &[&str]) -> bool {
    args.iter().any(|a| {
        flags
            .iter()
            .any(|f| a == f || a.strip_prefix(f).is_some_and(|r| r.starts_with('=')))
    })
}

/// The command and its verb, past `-R owner/repo` between them.
fn words(args: &[String]) -> (&str, &str, &[String]) {
    let first = args.first().map_or("", String::as_str);
    let mut i = 1;
    while i < args.len() {
        match value(args, i, "-R", "--repo") {
            Some((_, n)) => i += n,
            None => break,
        }
    }
    let verb = args.get(i).map_or("", String::as_str);
    (first, verb, args.get(i + 1..).unwrap_or_default())
}

/// The pull request or issue a command names, for the question. The person
/// also sees the whole command, so a flag read wrong here misleads nobody.
fn subject(args: &[String], rest: &[String]) -> String {
    let mut it = rest.iter();
    let mut found = None;
    while let Some(a) = it.next() {
        if a.starts_with('-') {
            let takes = matches!(
                a.as_str(),
                "-R" | "--repo" | "-b" | "--body" | "-F" | "--body-file" | "-t" | "--subject"
            ) || matches!(
                a.as_str(),
                "--title" | "--match-head-commit" | "--author-email"
            );
            if takes {
                it.next();
            }
        } else {
            found = Some(a.as_str());
            break;
        }
    }
    let Some(s) = found else {
        return String::new();
    };
    if let Some((repo, n)) = super::event::parse_subject(s) {
        return format!("{repo}#{n}");
    }
    match (s.parse::<u64>(), flag(args, "-R", "--repo")) {
        (Ok(n), Some(repo)) => format!("{repo}#{n}"),
        (Ok(n), None) => format!("#{n}"),
        _ => s.to_string(),
    }
}

/// `file` reads a file a flag names, `-` being the standard input.
pub fn does(args: &[String], file: &dyn Fn(&str) -> Option<String>) -> Does {
    let whole = || What::Command {
        line: super::held::line("gh", args),
    };
    let other = || Does::Acts(vec![Act::Merge], whole());
    let (first, verb, rest) = words(args);
    // Only when nothing else is asked: `--help` may also be a flag's value.
    let plain = args.iter().filter(|a| a.starts_with('-')).count();
    if args.is_empty()
        || matches!(
            first,
            "help" | "version" | "--version" | "--help" | "-h" | "completion"
        )
        || (plain == 1 && args.last().is_some_and(|a| a == "--help" || a == "-h"))
    {
        return Does::Reads;
    }
    if first == "auth" && (verb == "token" || has(rest, &["-t", "--show-token"])) {
        return Does::ShowsToken;
    }
    if matches!(first, "status" | "search" | "browse") {
        return Does::Reads;
    }
    if READS.iter().any(|(c, v)| *c == first && v.contains(&verb)) {
        return Does::Reads;
    }
    let on = || subject(args, rest);
    let gone = has(rest, &["-d", "--delete-branch"]);
    let with_delete = |act: Act| match gone {
        true => vec![act, Act::Delete],
        false => vec![act],
    };
    match (first, verb) {
        ("api", _) => api(&args[1..], file).unwrap_or_else(other),
        ("pr", "merge") => Does::Acts(with_delete(Act::Merge), What::Merge { pull: on() }),
        ("pr", "review") if has(rest, &["-a", "--approve"]) => {
            Does::Acts(vec![Act::Merge], What::Approve { pull: on() })
        }
        ("pr", "review") => Does::Acts(vec![Act::Comment], What::Review { pull: on() }),
        ("pr" | "issue", "comment") => Does::Acts(vec![Act::Comment], What::Comment { on: on() }),
        ("pr" | "issue", "create" | "new") => {
            let title = flag(rest, "-t", "--title").unwrap_or_default().to_string();
            let what = match first {
                "pr" => What::OpenPull { title },
                _ => What::OpenIssue { title },
            };
            Does::Acts(vec![Act::Open], what)
        }
        ("pr", "close") => Does::Acts(with_delete(Act::Open), whole()),
        ("pr", "edit" | "ready" | "reopen" | "update-branch" | "lock" | "unlock")
        | (
            "issue",
            "edit" | "close" | "reopen" | "develop" | "pin" | "unpin" | "lock" | "unlock",
        )
        | ("label", "create" | "edit") => Does::Acts(vec![Act::Open], whole()),
        // Starts the checks again, as a push does.
        ("run", "rerun" | "cancel") => Does::Acts(vec![Act::Push], whole()),
        _ => other(),
    }
}

/// `gh api …`; None when it is not known what it changes.
fn api(args: &[String], file: &dyn Fn(&str) -> Option<String>) -> Option<Does> {
    let (mut method, mut path, mut input) = (None, None, None);
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let take = |short: &str, long: &str| value(args, i, short, long);
        if let Some((v, n)) = take("-X", "--method") {
            method = Some(v.to_uppercase());
            i += n;
        } else if let Some((v, n)) = take("-F", "--field") {
            let (k, v) = v.split_once('=')?;
            let v = match v.strip_prefix('@') {
                Some(f) => file(f)?,
                None => v.to_string(),
            };
            fields.push((k.into(), v));
            i += n;
        } else if let Some((v, n)) = take("-f", "--raw-field") {
            let (k, v) = v.split_once('=')?;
            fields.push((k.into(), v.into()));
            i += n;
        } else if let Some((v, n)) = take("-H", "--header") {
            // Asks for another method than the one read here.
            if v.to_lowercase().contains("method-override") {
                return None;
            }
            i += n;
        } else if a.starts_with("--input") {
            let (v, n) = value(args, i, "--input", "--input")?;
            input = Some(file(v)?);
            i += n;
        } else if let Some((_, n)) = take("-q", "--jq")
            .or_else(|| take("-t", "--template"))
            .or_else(|| take("-p", "--preview"))
            .or_else(|| value(args, i, "--cache", "--cache"))
            .or_else(|| value(args, i, "--hostname", "--hostname"))
        {
            i += n;
        } else if a.starts_with('-') {
            if !matches!(
                a.as_str(),
                "--paginate" | "--slurp" | "-i" | "--include" | "--silent" | "--verbose"
            ) {
                return None;
            }
            i += 1;
        } else {
            if path.is_some() {
                return None;
            }
            path = Some(a.as_str());
            i += 1;
        }
    }
    let path = path?;
    let path = path
        .strip_prefix("https://api.github.com")
        .unwrap_or(path)
        .trim_start_matches('/');
    let path = path.split(['?', '#']).next()?;
    let line = || What::Command {
        line: super::held::line("gh", &[&["api".to_string()], args].concat()),
    };
    if path == "graphql" {
        let query = fields
            .iter()
            .find(|(k, _)| k == "query")
            .map(|(_, v)| v.clone())
            .or_else(|| {
                let v: serde_json::Value = serde_json::from_str(input.as_deref()?).ok()?;
                Some(v["query"].as_str()?.to_string())
            })?;
        return match mutations(&query) {
            None => Some(Does::Reads),
            Some(names) if !names.is_empty() => names
                .iter()
                .all(|n| COMMENT_MUTATIONS.contains(&n.as_str()))
                .then(|| Does::Acts(vec![Act::Comment], line())),
            Some(_) => None,
        };
    }
    let sends = !fields.is_empty() || input.is_some();
    let method = method.unwrap_or_else(|| if sends { "POST" } else { "GET" }.into());
    if matches!(method.as_str(), "GET" | "HEAD") {
        return Some(Does::Reads);
    }
    // Past `repos/{owner}/{repo}`.
    let parts: Vec<&str> = path.split('/').collect();
    let ["repos", owner, repo, parts @ ..] = parts.as_slice() else {
        return None;
    };
    let on = |n: &str| match owner.starts_with(['{', ':']) {
        true => format!("#{n}"),
        false => format!("{owner}/{repo}#{n}"),
    };
    let comment = |on: String| Some(Does::Acts(vec![Act::Comment], What::Comment { on }));
    let act = |a: Act| Some(Does::Acts(vec![a], line()));
    match (method.as_str(), parts) {
        ("PUT", ["pulls", n, "merge"]) => {
            Some(Does::Acts(vec![Act::Merge], What::Merge { pull: on(n) }))
        }
        ("POST", ["pulls", n, "reviews"]) => {
            let approves = fields
                .iter()
                .any(|(k, v)| k == "event" && v.eq_ignore_ascii_case("approve"))
                || input.as_deref().is_some_and(|i| i.contains("APPROVE"));
            Some(match approves {
                true => Does::Acts(vec![Act::Merge], What::Approve { pull: on(n) }),
                false => Does::Acts(vec![Act::Comment], What::Review { pull: on(n) }),
            })
        }
        ("POST", ["pulls" | "issues", n, "comments"])
        | ("POST", ["pulls", n, "comments", _, "replies"]) => comment(on(n)),
        ("PATCH", ["pulls" | "issues", "comments", _])
        | ("POST", ["pulls" | "issues", "comments", _, "reactions"])
        | ("POST", ["issues", _, "reactions"]) => act(Act::Comment),
        ("POST", ["pulls" | "issues"])
        | ("PATCH", ["pulls" | "issues", _])
        | ("POST" | "PUT", ["issues", _, "labels" | "assignees"])
        | ("POST", ["pulls", _, "requested_reviewers"]) => act(Act::Open),
        (
            "POST",
            [
                "actions",
                "runs",
                _,
                "rerun" | "rerun-failed-jobs" | "cancel",
            ],
        ) => act(Act::Push),
        ("DELETE", ["git", "refs", "heads", branch @ ..]) if !branch.is_empty() => {
            Some(Does::Acts(
                vec![Act::Delete],
                What::DeleteBranch {
                    branch: branch.join("/"),
                },
            ))
        }
        _ => None,
    }
}

/// The changes a GraphQL document asks for, by name; None when it only reads.
fn mutations(query: &str) -> Option<Vec<String>> {
    let (mut names, mut word, mut changes) = (Vec::new(), String::new(), false);
    let (mut braces, mut parens, mut quoted, mut comment) = (0i32, 0i32, false, false);
    let mut last = '\n';
    for c in query.chars() {
        let was = std::mem::replace(&mut last, c);
        if comment {
            comment = c != '\n';
            continue;
        }
        if quoted {
            quoted = c != '"' || was == '\\';
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        // `mutation`, wherever it stands outside a text: a name of its own
        // costs one question more, never one less.
        changes |= word == "mutation" || word == "subscription";
        if c == '(' && braces == 1 && parens == 0 && !word.is_empty() {
            names.push(word.clone());
        }
        word.clear();
        match c {
            '{' => braces += 1,
            '}' => braces -= 1,
            '(' => parens += 1,
            ')' => parens -= 1,
            '"' => quoted = true,
            '#' => comment = true,
            _ => {}
        }
    }
    (changes || word == "mutation").then_some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Does {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        does(&args, &|_| None)
    }

    fn acts(line: &str) -> Vec<Act> {
        match read(line) {
            Does::Acts(a, _) => a,
            d => panic!("{line}: {d:?}"),
        }
    }

    #[test]
    fn reading_goes_through() {
        for line in [
            "",
            "--version",
            "pr --help",
            "pr merge --help",
            "pr list",
            "pr view 41 --json title",
            "pr -R a/b view 41",
            "pr checks 41 --watch",
            "issue list -R a/b",
            "run view 7 --log-failed",
            "search prs --author @me",
            "auth status",
            "api repos/a/b/pulls/41",
            "api -X GET search/issues -f q=x",
            "api repos/a/b/pulls --paginate --jq .[].number",
            "api graphql -f query={viewer{login}}",
        ] {
            assert_eq!(read(line), Does::Reads, "{line}");
        }
    }

    #[test]
    fn each_change_is_one_the_person_decides() {
        for (line, want) in [
            ("pr merge 41 --squash", vec![Act::Merge]),
            ("pr merge 41 -d", vec![Act::Merge, Act::Delete]),
            ("pr -R a/b merge 41", vec![Act::Merge]),
            ("pr review 41 --approve", vec![Act::Merge]),
            ("pr review 41 --comment -b hi", vec![Act::Comment]),
            ("pr comment 41 -b hi", vec![Act::Comment]),
            ("issue comment 7 -b hi", vec![Act::Comment]),
            ("pr create -t Fix -b x", vec![Act::Open]),
            ("pr close 41 --delete-branch", vec![Act::Open, Act::Delete]),
            ("issue close 7", vec![Act::Open]),
            ("run rerun 7 --failed", vec![Act::Push]),
            ("api -X PUT repos/a/b/pulls/41/merge", vec![Act::Merge]),
            (
                "api repos/a/b/issues/41/comments -f body=hi",
                vec![Act::Comment],
            ),
            (
                "api repos/a/b/pulls/41/comments/9/replies -f body=hi",
                vec![Act::Comment],
            ),
            (
                "api repos/a/b/pulls/41/reviews -f event=APPROVE",
                vec![Act::Merge],
            ),
            (
                "api --method=PATCH repos/a/b/pulls/41 -f title=x",
                vec![Act::Open],
            ),
            (
                "api -XDELETE repos/a/b/git/refs/heads/feat/x",
                vec![Act::Delete],
            ),
        ] {
            assert_eq!(acts(line), want, "{line}");
        }
    }

    #[test]
    fn what_is_not_known_asks_like_a_merge() {
        for line in [
            "repo delete a/b --yes",
            "release create v1",
            "secret set X",
            "workflow run deploy.yml",
            "alias set m pr",
            "my-extension go",
            "api -X DELETE repos/a/b",
            "api repos/a/b/pulls/41 -H X-HTTP-Method-Override:PUT",
            "api --new-flag repos/a/b/pulls",
            "api user/repos -f name=x",
            "api graphql -F query=@missing.graphql",
            "pr merge 41 -b --help",
        ] {
            assert_eq!(acts(line), [Act::Merge], "{line}");
        }
    }

    #[test]
    fn the_token_is_not_shown() {
        assert_eq!(read("auth token"), Does::ShowsToken);
        assert_eq!(read("auth status --show-token"), Does::ShowsToken);
        assert_eq!(read("auth status -t"), Does::ShowsToken);
    }

    fn graphql(q: &str) -> Does {
        let args = ["api", "graphql", "-f", &format!("query={q}")].map(String::from);
        does(&args, &|_| None)
    }

    #[test]
    fn graphql_is_read_for_what_it_changes() {
        let reply = "mutation($t:ID!,$b:String!){ addPullRequestReviewThreadReply(input:{threadId:$t, body:$b}){ comment{ reactions(first:1){ totalCount } } } }";
        assert!(matches!(graphql(reply), Does::Acts(a, _) if a == [Act::Comment]));
        let two = "mutation { a: resolveReviewThread(input:{threadId:\"mergePullRequest(\"}){clientMutationId} b: mergePullRequest(input:{}){clientMutationId} }";
        assert!(matches!(graphql(two), Does::Acts(a, _) if a == [Act::Merge]));
        assert_eq!(
            graphql(
                "query($q:String!){ search(query:$q, type:ISSUE, first:5){ nodes { __typename } } }"
            ),
            Does::Reads
        );
        assert_eq!(graphql("# mutation\n{ viewer { login } }"), Does::Reads);
    }

    #[test]
    fn a_query_in_a_file_is_read_too() {
        let args = ["api", "graphql", "--input", "-"].map(String::from);
        let body = r#"{"query":"mutation{mergePullRequest(input:{}){clientMutationId}}"}"#;
        let got = does(&args, &|f| (f == "-").then(|| body.to_string()));
        assert!(matches!(got, Does::Acts(a, _) if a == [Act::Merge]));
        let read = r#"{"query":"{viewer{login}}"}"#;
        assert_eq!(does(&args, &|_| Some(read.into())), Does::Reads);
    }

    #[test]
    fn the_question_names_the_pull_request() {
        for (line, want) in [
            ("pr merge 41 --squash", "#41"),
            ("pr merge --squash -R a/b 41", "a/b#41"),
            ("pr merge https://github.com/a/b/pull/41", "a/b#41"),
            ("api -X PUT repos/a/b/pulls/41/merge", "a/b#41"),
            ("api -X PUT repos/{owner}/{repo}/pulls/41/merge", "#41"),
            ("pr merge", ""),
        ] {
            let Does::Acts(_, What::Merge { pull }) = read(line) else {
                panic!("{line}");
            };
            assert_eq!(pull, want, "{line}");
        }
    }
}
