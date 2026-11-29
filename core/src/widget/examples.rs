//! Tests for Arakun's own community widgets in `examples/widgets/`: each
//! passes the install checks, draws its sample at every size it declares,
//! refreshes from made-up answers, says what went wrong instead of failing,
//! and reaches no host it didn't name.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use rhai::{Dynamic, Map};

use super::blocks::{Block, ListRow, Tone};
use super::manifest::{self, Grant, MIN_EVERY, Manifest};
use super::sandbox::{self, Failure, GitInfo, Host, Request, Response, SessionInfo, Stop, Token};
use super::store;

const CI: &str = "ci-status";
const PRS: &str = "pr-queue";
const LINEAR: &str = "linear-cycle";
const ALL: [&str; 3] = [CI, PRS, LINEAR];

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../examples/widgets")
        .join(name)
}

fn file(name: &str, file: &str) -> String {
    std::fs::read_to_string(folder(name).join(file)).unwrap()
}

fn manifest(name: &str) -> Manifest {
    Manifest::parse(&file(name, "widget.toml")).unwrap()
}

fn preview(name: &str, size: &str) -> Block {
    sandbox::preview(
        manifest(name),
        &file(name, "main.rhai"),
        &file(name, "sample.json"),
        size,
    )
    .unwrap_or_else(|e| panic!("{name} at {size}: {e}"))
}

/// A host with made-up answers, picked by the first part of the address
/// they contain, that remembers every request.
#[derive(Default)]
struct Fake {
    asked: Rc<RefCell<Vec<Request>>>,
    answers: Vec<(&'static str, u16, String)>,
    token: Option<String>,
    git: Option<GitInfo>,
}

impl Host for Fake {
    fn fetch(&mut self, req: &Request) -> Result<Response, String> {
        self.asked.borrow_mut().push(req.clone());
        let (_, status, body) = self
            .answers
            .iter()
            .find(|(part, _, _)| req.url.contains(part))
            .ok_or_else(|| format!("no answer for {}", req.url))?;
        Ok(Response {
            status: *status,
            body: body.clone().into_bytes(),
        })
    }
    fn read_file(&mut self, _: &str) -> Result<String, String> {
        Err("no files".into())
    }
    fn git(&mut self) -> Option<GitInfo> {
        self.git.clone()
    }
    fn sessions(&mut self) -> Vec<SessionInfo> {
        Vec::new()
    }
    fn notice(&mut self, _: &str, _: &str) {}
    fn token(&mut self, _: &str) -> Token {
        self.token.clone().map_or(Token::Missing, Token::Found)
    }
}

fn repo() -> Option<GitInfo> {
    Some(GitInfo {
        branch: "feature/widgets".into(),
        head: "3fe213d812181e915e6b96e0edc800df4ffebe83".into(),
        owner: "ArakunHQ".into(),
        repo: "arakun".into(),
    })
}

/// The widget `name` with its own needs granted, the token "tok", this
/// repository and `answers`.
fn widget(
    name: &str,
    answers: Vec<(&'static str, u16, String)>,
) -> (sandbox::Widget, Rc<RefCell<Vec<Request>>>) {
    with_host(
        name,
        &file(name, "main.rhai"),
        Fake {
            answers,
            token: Some("tok".into()),
            git: repo(),
            ..Fake::default()
        },
    )
}

fn with_host(
    name: &str,
    src: &str,
    mut fake: Fake,
) -> (sandbox::Widget, Rc<RefCell<Vec<Request>>>) {
    let m = manifest(name);
    let grant = Grant::of(&m);
    let asked = Rc::new(RefCell::new(Vec::new()));
    fake.asked = asked.clone();
    (
        sandbox::Widget::new(m, src, grant, Box::new(fake)).unwrap(),
        asked,
    )
}

fn empty_state() -> Dynamic {
    Map::new().into()
}

fn stack(b: Block) -> Vec<Block> {
    match b {
        Block::Stack(c) => c,
        other => panic!("not a stack: {other:?}"),
    }
}

fn list(b: &Block) -> &[ListRow] {
    match b {
        Block::List(rows) => rows,
        other => panic!("not a list: {other:?}"),
    }
}

fn texts(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text { text, .. } | Block::Empty(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn badge(b: &Block) -> (&str, Tone) {
    match b {
        Block::Badge { text, tone } => (text, *tone),
        Block::Row(c) => badge(&c[0]),
        other => panic!("no badge: {other:?}"),
    }
}

/// The state's number at `key`, as refresh left it.
fn int(state: &Dynamic, key: &str) -> i64 {
    state.read_lock::<Map>().unwrap()[key].as_int().unwrap()
}

#[test]
fn every_example_passes_the_install_checks() {
    for name in ALL {
        let files = store::read_dir(&folder(name)).unwrap();
        manifest::check_files(&files).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(files.contains_key("README.md"), "{name} has a README");
        let m = manifest(name);
        assert_eq!(m.widget.id, format!("arakun/{name}"));
        assert_eq!(m.widget.version, "0.1.0");
        assert_eq!(m.widget.license, "MIT");
        assert!(m.every() >= MIN_EVERY);
        assert_eq!(m.widget.sizes, ["wide", "small", "tab"]);
        for n in &m.needs.net {
            assert!(manifest::seconds(&n.every).unwrap() >= MIN_EVERY);
            assert!(!n.why.is_empty());
        }
        // Each asks for one host and one token for it, nothing more.
        assert_eq!(m.needs.net.len(), 1, "{name}");
        assert_eq!(m.needs.secret.len(), 1, "{name}");
        assert_eq!(m.needs.secret[0].host, m.needs.net[0].host);
        assert!(m.needs.file.is_empty() && m.needs.action.is_empty());
        assert!(!m.needs.sessions && !m.needs.notices);
        for size in &m.widget.sizes {
            preview(name, size);
        }
    }
}

const CHECK_RUNS: &str = r#"{"total_count": 5, "check_runs": [
    {"name": "Rust", "status": "completed", "conclusion": "success",
     "started_at": "2026-11-28T10:00:00Z", "completed_at": "2026-11-28T10:12:34Z",
     "head_sha": "3fe213d812181e915e6b96e0edc800df4ffebe83"},
    {"name": "Cloud", "status": "completed", "conclusion": "failure",
     "started_at": "2026-11-28T10:00:00Z", "completed_at": "2026-11-28T10:01:36Z",
     "head_sha": "3fe213d812181e915e6b96e0edc800df4ffebe83"},
    {"name": "Windows", "status": "in_progress", "conclusion": null,
     "started_at": "2026-11-28T10:00:00Z", "completed_at": null,
     "head_sha": "3fe213d812181e915e6b96e0edc800df4ffebe83"},
    {"name": "Cloud", "status": "completed", "conclusion": "success",
     "started_at": "2026-11-28T09:00:00Z", "completed_at": "2026-11-28T09:01:00Z",
     "head_sha": "3fe213d812181e915e6b96e0edc800df4ffebe83"},
    {"name": "Lint", "status": "completed", "conclusion": "success",
     "started_at": "2026-11-28T23:59:30Z", "completed_at": "2026-11-29T00:00:15Z",
     "head_sha": "3fe213d812181e915e6b96e0edc800df4ffebe83"}
]}"#;

#[test]
fn ci_status_draws_its_sample() {
    let c = stack(preview(CI, "wide"));
    assert_eq!(badge(&c[0]), ("Failing", Tone::Error));
    assert!(texts(&c).contains(&"3 passed · 1 failed · 2 running".to_string()));
    let rows = list(c.iter().find(|b| matches!(b, Block::List(_))).unwrap());
    assert_eq!(rows[0].title, "Cloud", "failures first");
    assert_eq!(rows[0].dot, Some(Tone::Error));
    assert_eq!(rows[0].time, "1m 36s");
    assert_eq!(rows[1].dot, Some(Tone::Link));
    assert_eq!(rows.last().unwrap().title, "Conventional title");
    assert!(matches!(c.last(), Some(Block::Link { url, .. })
        if url == "https://github.com/ArakunHQ/arakun/commit/3fe213d812181e915e6b96e0edc800df4ffebe83/checks"));

    // Small: only the state and the counts.
    let small = stack(preview(CI, "small"));
    assert_eq!(small.len(), 2);
    assert_eq!(badge(&small[0]), ("Failing", Tone::Error));
    assert_eq!(texts(&small), ["3 passed · 1 failed · 2 running"]);

    let tab = stack(preview(CI, "tab"));
    let rows = list(tab.iter().find(|b| matches!(b, Block::List(_))).unwrap());
    assert_eq!(rows.len(), 7);
}

#[test]
fn ci_status_asks_for_the_head_commits_checks() {
    let (mut w, asked) = widget(CI, vec![("/check-runs", 200, CHECK_RUNS.into())]);
    let state = w.refresh(&empty_state()).unwrap();
    let req = &asked.borrow()[0];
    assert_eq!(
        req.url,
        "https://api.github.com/repos/ArakunHQ/arakun/commits/3fe213d812181e915e6b96e0edc800df4ffebe83/check-runs?per_page=100"
    );
    assert!(
        req.headers
            .contains(&("Authorization".into(), "Bearer tok".into()))
    );
    let c = stack(w.view(&state, "wide").unwrap());
    assert_eq!(badge(&c[0]), ("Failing", Tone::Error));
    let rows = list(c.iter().find(|b| matches!(b, Block::List(_))).unwrap());
    let names: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
    // The older run of Cloud shows no more; failures first.
    assert_eq!(names, ["Cloud", "Windows", "Rust", "Lint"]);
    assert_eq!(rows[0].time, "1m 36s");
    assert_eq!(rows[1].time, "", "still running");
    assert_eq!(rows[2].time, "12m 34s");
    assert_eq!(rows[3].time, "45s", "across midnight");
}

#[test]
fn ci_status_shows_the_branch_when_the_commit_is_not_pushed() {
    let (mut w, asked) = widget(
        CI,
        vec![
            (
                "/commits/3fe213d8",
                422,
                r#"{"message": "No commit found for SHA"}"#.into(),
            ),
            ("/commits/feature/widgets/", 200, CHECK_RUNS.into()),
        ],
    );
    let state = w.refresh(&empty_state()).unwrap();
    assert_eq!(asked.borrow().len(), 2);
    let c = stack(w.view(&state, "wide").unwrap());
    assert!(
        texts(&c)
            .iter()
            .any(|t| t.contains("not on GitHub yet") && t.contains("feature/widgets"))
    );
}

#[test]
fn ci_status_says_what_went_wrong_and_backs_off() {
    let (mut w, asked) = widget(CI, vec![("/check-runs", 401, r#"{"message": "Bad credentials"}"#.into())]);
    let state = w.refresh(&empty_state()).unwrap();
    assert_eq!(
        w.view(&state, "small").unwrap(),
        Block::Empty(
            "GitHub did not accept the token. Add a new one in the widget's settings.".into()
        )
    );
    assert_eq!((int(&state, "failures"), int(&state, "wait")), (1, 1));
    // The next refresh skips; the one after asks again, then waits longer.
    let state = w.refresh(&state).unwrap();
    assert_eq!(asked.borrow().len(), 1);
    let state = w.refresh(&state).unwrap();
    assert_eq!(asked.borrow().len(), 2);
    assert_eq!((int(&state, "failures"), int(&state, "wait")), (2, 3));

    // A rate limit after good checks keeps them below the message.
    let (mut w, _) = widget(CI, vec![("/check-runs", 200, CHECK_RUNS.into())]);
    let good = w.refresh(&empty_state()).unwrap();
    let (mut w, _) = widget(
        CI,
        vec![(
            "/check-runs",
            403,
            r#"{"message": "API rate limit exceeded for user ID 1."}"#.into(),
        )],
    );
    let state = w.refresh(&good).unwrap();
    let c = stack(w.view(&state, "wide").unwrap());
    assert_eq!(
        c[0],
        Block::Text {
            text: "GitHub's rate limit is used up. Trying again in a few minutes.".into(),
            tone: Tone::Attention
        }
    );
    assert_eq!(badge(&c[1]), ("Failing", Tone::Error));

    // A network failure is a message too, not a crash.
    let (mut w, _) = widget(CI, Vec::new());
    let state = w.refresh(&empty_state()).unwrap();
    assert!(
        matches!(w.view(&state, "wide").unwrap(), Block::Empty(t) if t.starts_with("Can't reach GitHub"))
    );
}

#[test]
fn the_github_widgets_need_a_remote_and_a_token() {
    for name in [CI, PRS] {
        let (mut w, asked) = with_host(name, &file(name, "main.rhai"), Fake::default());
        let state = w.refresh(&empty_state()).unwrap();
        assert!(asked.borrow().is_empty(), "{name}: no remote, no request");
        assert_eq!(
            w.view(&state, "wide").unwrap(),
            Block::Empty("This project has no GitHub remote".into())
        );

        let (mut w, asked) = with_host(
            name,
            &file(name, "main.rhai"),
            Fake {
                git: repo(),
                ..Fake::default()
            },
        );
        assert_eq!(
            w.refresh(&empty_state()).unwrap_err(),
            Failure::Stop(Stop::NeedsToken("Needs your GitHub token".into()))
        );
        assert!(asked.borrow().is_empty(), "{name}: nothing sent without it");
    }
}

const PULLS: &str = r#"{"data": {"repository": {"pullRequests": {"totalCount": 4, "nodes": [
    {"number": 10, "title": "Draft work", "url": "https://github.com/ArakunHQ/arakun/pull/10",
     "isDraft": true, "reviewDecision": null, "mergeable": "UNKNOWN", "author": {"login": "a"},
     "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}},
    {"number": 11, "title": "Needs eyes", "url": "https://github.com/ArakunHQ/arakun/pull/11",
     "isDraft": false, "reviewDecision": "REVIEW_REQUIRED", "mergeable": "MERGEABLE", "author": {"login": "b"},
     "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}},
    {"number": 12, "title": "Good to go", "url": "https://github.com/ArakunHQ/arakun/pull/12",
     "isDraft": false, "reviewDecision": "APPROVED", "mergeable": "MERGEABLE", "author": {"login": "c"},
     "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}},
    {"number": 13, "title": "Red", "url": "https://github.com/ArakunHQ/arakun/pull/13",
     "isDraft": false, "reviewDecision": "APPROVED", "mergeable": "MERGEABLE", "author": null,
     "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE"}}}]}}
]}}}}"#;

/// Each pull request row: the dot's tone and word, and the link's name and
/// address.
fn pr_rows(blocks: &[Block]) -> Vec<(Tone, String, String, String)> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Row(c) => match (&c[0], c.get(1)) {
                (Block::Dot { tone, label }, Some(Block::Link { label: name, url })) => {
                    Some((*tone, label.clone(), name.clone(), url.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn pr_queue_draws_its_sample() {
    let c = stack(preview(PRS, "wide"));
    assert_eq!(badge(&c[0]), ("1 ready to merge", Tone::Success));
    let rows = pr_rows(&c);
    assert_eq!(rows.len(), 6);
    assert_eq!(
        rows[0],
        (
            Tone::Success,
            "Ready to merge".into(),
            "#1548 fix(usage): add up the Usage tab once per change, off the main thread".into(),
            "https://github.com/ArakunHQ/arakun/pull/1548".into()
        )
    );
    assert_eq!(rows[1].1, "Needs review");
    assert_eq!(rows.last().unwrap().1, "Draft");

    let small = stack(preview(PRS, "small"));
    let Block::Row(stats) = &small[0] else {
        panic!("{small:?}")
    };
    let values: Vec<(&str, &str)> = stats
        .iter()
        .map(|b| match b {
            Block::Stat { label, value, .. } => (label.as_str(), value.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(values, [("ready", "1"), ("need review", "1"), ("open", "6")]);

    // The tab adds the review and checks of each.
    let tab = stack(preview(PRS, "tab"));
    let Block::Row(first) = &tab[1] else { panic!() };
    assert_eq!(
        first[2],
        Block::Text {
            text: "Approved · checks pass · mrvn".into(),
            tone: Tone::Muted
        }
    );
}

#[test]
fn pr_queue_asks_github_once_and_sorts_ready_first() {
    let (mut w, asked) = widget(PRS, vec![("/graphql", 200, PULLS.into())]);
    let state = w.refresh(&empty_state()).unwrap();
    {
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].url, "https://api.github.com/graphql");
        assert_eq!(asked[0].method, "POST");
        let body: serde_json::Value =
            serde_json::from_str(asked[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(
            body["variables"],
            serde_json::json!({"owner": "ArakunHQ", "name": "arakun"})
        );
        assert!(
            asked[0]
                .headers
                .contains(&("Authorization".into(), "Bearer tok".into()))
        );
    }
    let rows = pr_rows(&stack(w.view(&state, "wide").unwrap()));
    let order: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r.1.as_str(), r.2.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            ("Ready to merge", "#12 Good to go"),
            ("Needs review", "#11 Needs eyes"),
            ("Checks failing", "#13 Red"),
            ("Draft", "#10 Draft work"),
        ]
    );
}

#[test]
fn pr_queue_says_what_went_wrong() {
    for (status, body, says) in [
        (
            200,
            r#"{"data": null, "errors": [{"type": "RATE_LIMITED", "message": "API rate limit exceeded"}]}"#,
            "GitHub's rate limit is used up. Trying again in a few minutes.",
        ),
        (
            200,
            r#"{"data": {"repository": null}, "errors": [{"type": "NOT_FOUND", "message": "Could not resolve"}]}"#,
            "GitHub can't find ArakunHQ/arakun, or the token can't see it",
        ),
        (
            401,
            r#"{"message": "Bad credentials"}"#,
            "GitHub did not accept the token. Add a new one in the widget's settings.",
        ),
    ] {
        let (mut w, _) = widget(PRS, vec![("/graphql", status, body.into())]);
        let state = w.refresh(&empty_state()).unwrap();
        assert_eq!(w.view(&state, "small").unwrap(), Block::Empty(says.into()));
        assert_eq!(int(&state, "wait"), 1);
    }
}

const CYCLE: &str = r#"{"data": {"viewer": {
    "teams": {"nodes": [
        {"key": "WEB", "name": "Website", "activeCycle": null},
        {"key": "ARAKUN", "name": "Arakun", "activeCycle": {
            "number": 42, "name": "",
            "startsAt": "2026-11-23T08:00:00.000Z", "endsAt": "2026-12-07T08:00:00.000Z",
            "scopeHistory": [34, 36, 33.5, 31, 27, 24],
            "completedScopeHistory": [0, 2, 3.5, 5, 9, 12],
            "issueCountHistory": [20, 22, 24, 25, 26, 26],
            "completedIssueCountHistory": [0, 1, 3, 6, 9, 11]
        }}
    ]},
    "assignedIssues": {"nodes": [
        {"identifier": "ARAKUN-493", "title": "Seed the index", "url": "https://linear.app/arakun/issue/ARAKUN-493",
         "state": {"name": "In Progress"}, "team": {"key": "ARAKUN"}}
    ]}
}}}"#;

#[test]
fn linear_cycle_draws_its_sample() {
    assert_eq!(
        stack(preview(LINEAR, "small")),
        [Block::Text {
            text: "15 left · Cycle 42 · 9 days".into(),
            tone: Tone::Plain
        }]
    );
    let c = stack(preview(LINEAR, "wide"));
    assert_eq!(badge(&c[0]), ("Cycle 42 · Widgets", Tone::Link));
    assert!(
        matches!(&c[1], Block::Meter { value, label, .. }
            if (value - 11. / 26.).abs() < 1e-3 && label == "11 of 26 issues done")
    );
    assert!(matches!(&c[3], Block::Sparkline { values, .. } if values.len() == 6));
    let rows = list(c.iter().find(|b| matches!(b, Block::List(_))).unwrap());
    assert_eq!(rows[0].title, "ARAKUN-493 Seed the index with Arakun's own widgets");
    assert_eq!(rows[0].detail, "In Progress");

    // The tab links each issue.
    let tab = stack(preview(LINEAR, "tab"));
    assert!(tab.iter().any(|b| matches!(b, Block::Row(r)
        if matches!(&r[1], Block::Link { url, .. } if url == "https://linear.app/arakun/issue/ARAKUN-493"))));
}

#[test]
fn linear_cycle_reads_the_first_running_cycle() {
    let (mut w, asked) = widget(LINEAR, vec![("api.linear.app/graphql", 200, CYCLE.into())]);
    let state = w.refresh(&empty_state()).unwrap();
    {
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].method, "POST");
        // A personal API key goes as it is, without "Bearer".
        assert!(
            asked[0]
                .headers
                .contains(&("Authorization".into(), "tok".into()))
        );
    }
    // 14 days, 5 of them gone.
    assert_eq!((int(&state, "days"), int(&state, "days_left")), (14, 9));
    assert_eq!(
        stack(w.view(&state, "small").unwrap()),
        [Block::Text {
            text: "15 left · Cycle 42 · 9 days".into(),
            tone: Tone::Plain
        }]
    );
    let c = stack(w.view(&state, "wide").unwrap());
    assert_eq!(badge(&c[0]), ("Cycle 42", Tone::Link));
    let Block::Sparkline { values, .. } = &c[3] else {
        panic!("{c:?}")
    };
    assert_eq!(values, &[34., 34., 30., 26., 18., 12.]);
}

#[test]
fn linear_cycle_says_what_went_wrong() {
    let none = CYCLE.replace(
        r#""activeCycle": {"#,
        r#""activeCycle": null, "old": {"#,
    );
    let auth = r#"{"errors": [{"message": "Authentication required, not authenticated",
        "extensions": {"code": "AUTHENTICATION_ERROR"}}]}"#;
    let limit = r#"{"errors": [{"message": "Rate limit exceeded", "extensions": {"code": "RATELIMITED"}}]}"#;
    for (status, body, says) in [
        (200, none.as_str(), "None of your teams has a cycle running"),
        (
            401,
            auth,
            "Linear did not accept the API key. Add a new one in the widget's settings.",
        ),
        (
            400,
            limit,
            "Linear's rate limit is used up. Trying again in a few minutes.",
        ),
    ] {
        let (mut w, _) = widget(LINEAR, vec![("/graphql", status, body.into())]);
        let state = w.refresh(&empty_state()).unwrap();
        assert_eq!(w.view(&state, "wide").unwrap(), Block::Empty(says.into()));
    }

    let (mut w, asked) = with_host(LINEAR, &file(LINEAR, "main.rhai"), Fake::default());
    assert_eq!(
        w.refresh(&empty_state()).unwrap_err(),
        Failure::Stop(Stop::NeedsToken("Needs your Linear API key".into()))
    );
    assert!(asked.borrow().is_empty());
}

/// A host that answers every request and has a token and a repository.
fn answering() -> Fake {
    Fake {
        answers: vec![("", 200, "{}".into())],
        token: Some("tok".into()),
        git: repo(),
        ..Fake::default()
    }
}

#[test]
fn each_reaches_only_the_host_it_named() {
    for name in ALL {
        let own = manifest(name).needs.net[0].host.clone();
        let others = [
            "https://api.github.com/user",
            "https://api.linear.app/graphql",
            "https://evil.example.com/",
            "https://github.com/ArakunHQ/arakun",
        ];
        for url in others.iter().filter(|u| !u.contains(&format!("//{own}/"))) {
            let src = format!(
                r#"fn refresh(s) {{ try {{ fetch(#{{ url: "{url}" }}) }} catch {{}} ; #{{}} }}
                   fn view(s, z) {{ empty("") }}"#
            );
            let (mut w, asked) = with_host(name, &src, answering());
            let r = w.refresh(&empty_state());
            assert!(
                matches!(&r, Err(Failure::Stop(Stop::Denied(why))) if why.contains("did not allow")),
                "{name} reaching {url}: {r:?}"
            );
            assert!(asked.borrow().is_empty());
        }
        // Nor the token of another widget, nor files, sessions or notices,
        // nor Git when it didn't ask for it.
        let mut calls = vec![
            r#"fetch(#{ url: "https://api.github.com/user", auth: "linear" })"#,
            r#"fetch(#{ url: "https://api.linear.app/graphql", auth: "github" })"#,
            r#"read_file("README.md")"#,
            "sessions()",
            r#"notice("a", "b")"#,
        ];
        if !manifest(name).needs.git {
            calls.push("git()");
        }
        for call in calls {
            let src = format!(
                r#"fn refresh(s) {{ try {{ {call} }} catch {{}} ; #{{}} }}
                   fn view(s, z) {{ empty("") }}"#
            );
            let (mut w, asked) = with_host(name, &src, answering());
            let r = w.refresh(&empty_state());
            assert!(
                matches!(&r, Err(Failure::Stop(Stop::Denied(_)))),
                "{name}: {call}: {r:?}"
            );
            assert!(asked.borrow().is_empty(), "{name}: {call} was sent");
        }
    }
}
