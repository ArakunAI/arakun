//! Turns what GitHub says into events. Each place an automation listens in
//! (a repository, one pull request, or whatever the person takes part in) is
//! one GraphQL read of its newest items with their timelines, whose entries
//! carry their own time, author and id. What a timeline does not date (the
//! checks, conflicts, the head commit) is compared with the last look.
//!
//! The window runs `gh` (`src/github/bot_events.rs`); this makes the query,
//! reads the answer and keeps `bots/github.json`, so what happened while
//! Arakun was closed is seen when it opens.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::automation::Automation;
use super::event::{Event, Kind, parse_subject};

/// GitHub may show an entry some time after its date, and this computer's
/// clock may be ahead: entries this much older than the last look still
/// count, once each.
const OVERLAP_SECS: u64 = 10 * 60;
/// How long ids and items are remembered.
const KEEP_SECS: u64 = 14 * 24 * 60 * 60;
/// GraphQL points an hour the reads may use, of the 5000 the person's `gh`
/// has: their agents use the same ones.
const POINTS_AN_HOUR: u64 = 1500;
const MIN_INTERVAL: u64 = 60;
const MAX_INTERVAL: u64 = 10 * 60;
/// With fewer points left than this, reads slow down to the longest interval.
const POINTS_LEFT: u64 = 500;

/// A place to read.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// What the person wrote, is assigned to, takes part in or must review.
    Mine,
    Repo(String),
    Item(String, u64),
}

impl Source {
    /// Its key in the file.
    pub fn key(&self) -> String {
        match self {
            Source::Mine => "@me".into(),
            Source::Repo(r) => r.to_lowercase(),
            Source::Item(r, n) => format!("{}#{n}", r.to_lowercase()),
        }
    }

    /// Where the automations that are on listen, `repos` being their bot's.
    pub fn wanted<'a>(
        list: impl IntoIterator<Item = &'a Automation>,
        repos: &[String],
    ) -> BTreeSet<Source> {
        let mut out = BTreeSet::new();
        let on = list.into_iter().filter(|a| a.enabled).flat_map(|a| &a.on);
        for t in on.filter(|t| !t.event.is_linear()) {
            let t = t.within(repos);
            match t.subject.as_deref().and_then(parse_subject) {
                Some((repo, n)) => {
                    out.insert(Source::Item(repo.to_lowercase(), n));
                }
                None if t.repos.is_empty() => {
                    out.insert(Source::Mine);
                }
                None => out.extend(t.repos.iter().map(|r| Source::Repo(r.to_lowercase()))),
            }
        }
        out
    }

    /// The arguments of `gh api` that read it.
    pub fn gh_args(&self) -> Vec<String> {
        let (head, vars) = match self {
            Source::Mine => (
                "query{rateLimit{cost remaining} viewer{login} \
                 a:search(type:ISSUE,first:25,query:\"involves:@me sort:updated-desc\"){nodes{...P ...I}} \
                 b:search(type:ISSUE,first:15,query:\"review-requested:@me is:open sort:updated-desc\"){nodes{...P ...I}}}",
                Vec::new(),
            ),
            Source::Repo(repo) => (
                "query($o:String!,$n:String!){rateLimit{cost remaining} viewer{login} \
                 repository(owner:$o,name:$n){\
                 a:pullRequests(first:25,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{...P}} \
                 b:issues(first:15,orderBy:{field:UPDATED_AT,direction:DESC}){nodes{...I}}}}",
                named(repo),
            ),
            Source::Item(repo, n) => (
                "query($o:String!,$n:String!,$i:Int!){rateLimit{cost remaining} viewer{login} \
                 repository(owner:$o,name:$n){issueOrPullRequest(number:$i){...P ...I}}}",
                [named(repo), vec!["-F".into(), format!("i={n}")]].concat(),
            ),
        };
        let mut args = vec!["api".into(), "graphql".into(), "-f".into()];
        args.push(format!("query={head}\n{FRAGMENTS}"));
        args.extend(vars);
        args
    }
}

fn named(repo: &str) -> Vec<String> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    vec![
        "-f".into(),
        format!("o={owner}"),
        "-f".into(),
        format!("n={name}"),
    ]
}

const FRAGMENTS: &str = "\
fragment P on PullRequest{__typename number title url createdAt body state isCrossRepository author{login} repository{nameWithOwner}
 labels(first:20){nodes{name}} headRefOid mergeable
 commits(last:1){nodes{commit{author{user{login}} statusCheckRollup{contexts(first:100){nodes{__typename
  ...on CheckRun{name status conclusion startedAt completedAt checkSuite{workflowRun{workflow{name}}}}
  ...on StatusContext{context state}}}}}}}
 timelineItems(last:20,itemTypes:[ISSUE_COMMENT,PULL_REQUEST_REVIEW,ASSIGNED_EVENT,REVIEW_REQUESTED_EVENT,LABELED_EVENT,CLOSED_EVENT,MERGED_EVENT,READY_FOR_REVIEW_EVENT]){nodes{...T}}}
fragment I on Issue{__typename number title url createdAt body state author{login} repository{nameWithOwner}
 labels(first:20){nodes{name}}
 timelineItems(last:20,itemTypes:[ISSUE_COMMENT,ASSIGNED_EVENT,LABELED_EVENT,CLOSED_EVENT]){nodes{...T}}}
fragment T on Node{__typename id
 ...on IssueComment{createdAt body url author{login}}
 ...on PullRequestReview{submittedAt reviewState:state body url author{login}
  comments(first:20){nodes{id createdAt body url path author{login}}}}
 ...on AssignedEvent{createdAt actor{login} assignee{...on User{login}}}
 ...on ReviewRequestedEvent{createdAt actor{login} requestedReviewer{...on User{login}}}
 ...on LabeledEvent{createdAt actor{login} label{name}}
 ...on ClosedEvent{createdAt actor{login}}
 ...on MergedEvent{createdAt actor{login}}
 ...on ReadyForReviewEvent{createdAt actor{login}}}";

/// The checks of a head commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Checks {
    failed: BTreeSet<String>,
    /// None is running, and at least one passed or failed.
    over: bool,
}

impl Checks {
    /// Reads them from a pull request, a check that ran again by its latest
    /// run only.
    fn of(pull: &Value) -> Checks {
        let mut latest: BTreeMap<String, (&str, &str)> = BTreeMap::new();
        let all = "/commits/nodes/0/commit/statusCheckRollup/contexts/nodes";
        for c in nodes(pull, all) {
            let (name, at, state) = match text(c, "/context") {
                Some(name) => (name.to_string(), "", text(c, "/state")),
                None => {
                    let Some(name) = text(c, "/name") else {
                        continue;
                    };
                    let flow = text(c, "/checkSuite/workflowRun/workflow/name");
                    // Two workflows may both have a `Tests`.
                    let name = flow.map_or_else(|| name.to_string(), |f| format!("{f}/{name}"));
                    let at = text(c, "/startedAt").max(text(c, "/completedAt"));
                    let state = match text(c, "/status") {
                        Some("COMPLETED") => text(c, "/conclusion"),
                        _ => Some("PENDING"),
                    };
                    // One in the queue has no date yet, and is the newest.
                    let none = if state == Some("PENDING") { "~" } else { "" };
                    (name, at.unwrap_or(none), state)
                }
            };
            let new = (at, state.unwrap_or("PENDING"));
            // ISO dates sort as text. GitHub lists a rerun after what it
            // replaces, so a tie goes to the later one.
            let seen = latest.entry(name).or_insert(new);
            if new.0 >= seen.0 {
                *seen = new;
            }
        }
        let (mut failed, mut running, mut passed) = (BTreeSet::new(), false, false);
        for (name, (_, state)) in latest {
            match state {
                "SUCCESS" => passed = true,
                "SKIPPED" | "NEUTRAL" => {}
                "PENDING" | "EXPECTED" => running = true,
                _ => {
                    failed.insert(name);
                }
            }
        }
        Checks {
            over: !running && (passed || !failed.is_empty()),
            failed,
        }
    }
}

/// What the last look saw of a pull request that has no date of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    head: String,
    checks: Checks,
    conflicted: bool,
    /// When it was last read.
    at: u64,
}

/// `bots/github.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Github {
    /// When each source was last read, by its key.
    read: BTreeMap<String, u64>,
    /// Pull requests by `owner/name#n`.
    pulls: BTreeMap<String, Seen>,
    /// Timeline entries already looked at, with their dates.
    ids: BTreeMap<String, u64>,
    /// Why the last look failed, for `arakun bot automation list`.
    pub problem: Option<String>,
}

/// What an answer says about the reads left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub points: u64,
    pub left: Option<u64>,
}

/// Clears [`Event::strangers_fork`] where the author can write to the
/// repository. `can_push` is asked once for each repository and author.
pub fn trust_who_can_push(events: &mut [Event], can_push: impl Fn(&str, &str) -> bool) {
    let mut known: BTreeMap<(String, String), bool> = BTreeMap::new();
    for e in events.iter_mut().filter(|e| e.strangers_fork) {
        let Some(author) = &e.author else { continue };
        let ok = known
            .entry((e.repo.clone(), author.clone()))
            .or_insert_with(|| can_push(&e.repo, author));
        e.strangers_fork = !*ok;
    }
}

/// Seconds until the next look, after one that cost `points` in all.
pub fn interval(points: u64, left: Option<u64>) -> u64 {
    if left.is_some_and(|l| l < POINTS_LEFT) {
        return MAX_INTERVAL;
    }
    (points * 3600 / POINTS_AN_HOUR).clamp(MIN_INTERVAL, MAX_INTERVAL)
}

fn text<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path)?.as_str().filter(|s| !s.is_empty())
}

fn date(v: &Value, path: &str) -> Option<u64> {
    crate::when::parse_iso(text(v, path)?)
}

fn nodes<'a>(v: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|n| !n.is_null())
}

/// Whether `body` mentions `login`: `@ana`, not `@anabel` nor `x@ana`.
fn mentions(body: &str, login: &str) -> bool {
    let (body, at) = (body.to_lowercase(), format!("@{}", login.to_lowercase()));
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    body.match_indices(&at).any(|(i, _)| {
        !body[..i].chars().next_back().is_some_and(word)
            && !body[i + at.len()..].chars().next().is_some_and(word)
    })
}

impl Github {
    /// Forgets sources nobody listens to. One listened to again later, as
    /// after a pause, starts from then.
    pub fn keep_only(&mut self, wanted: &BTreeSet<Source>) {
        let keys: BTreeSet<String> = wanted.iter().map(Source::key).collect();
        self.read.retain(|k, _| keys.contains(k));
    }

    /// Reads GitHub's answer about `source`: what happened since the last
    /// look at it. The first look at a source only remembers.
    ///
    /// Each event of someone else's fork counts as a stranger's until
    /// [`trust_who_can_push`] finds that its author is none.
    pub fn take(
        &mut self,
        source: &Source,
        answer: &[u8],
        now: u64,
    ) -> Result<(Vec<Event>, Cost), String> {
        let v: Value =
            serde_json::from_slice(answer).map_err(|e| format!("GitHub's answer: {e}"))?;
        let data = &v["data"];
        let cost = Cost {
            points: data
                .pointer("/rateLimit/cost")
                .and_then(Value::as_u64)
                .unwrap_or(1),
            left: data.pointer("/rateLimit/remaining").and_then(Value::as_u64),
        };
        let me = text(data, "/viewer/login").ok_or("GitHub did not say who you are")?;
        let items: Vec<&Value> = match source {
            Source::Mine => nodes(data, "/a/nodes")
                .chain(nodes(data, "/b/nodes"))
                .collect(),
            Source::Repo(_) => nodes(data, "/repository/a/nodes")
                .chain(nodes(data, "/repository/b/nodes"))
                .collect(),
            Source::Item(..) => data
                .pointer("/repository/issueOrPullRequest")
                .filter(|i| !i.is_null())
                .into_iter()
                .collect(),
        };
        let since = self.read.get(&source.key()).copied();
        let mut out = Vec::new();
        for item in items {
            self.item(item, me, since, now, &mut out);
        }
        self.read.insert(source.key(), now);
        self.problem = None;
        let old = now.saturating_sub(KEEP_SECS);
        self.ids.retain(|_, at| *at >= old);
        self.pulls.retain(|_, s| s.at >= old);
        out.sort_by_key(|e| e.at);
        Ok((out, cost))
    }

    fn item(&mut self, item: &Value, me: &str, since: Option<u64>, now: u64, out: &mut Vec<Event>) {
        let (Some(repo), Some(number), Some(url), Some(created)) = (
            text(item, "/repository/nameWithOwner"),
            item["number"].as_u64(),
            text(item, "/url"),
            date(item, "/createdAt"),
        ) else {
            return;
        };
        let pull = item["__typename"] == "PullRequest";
        let author = text(item, "/author/login");
        let is_me = |who: Option<&str>| who.is_some_and(|w| w.eq_ignore_ascii_case(me));
        let base = Event {
            kind: Kind::Comment,
            key: String::new(),
            repo: repo.to_string(),
            number,
            title: text(item, "/title").unwrap_or_default().to_string(),
            url: url.to_string(),
            author: author.map(String::from),
            mine: is_me(author),
            actor: None,
            own: false,
            text: None,
            labels: nodes(item, "/labels/nodes")
                .filter_map(|l| text(l, "/name"))
                .map(String::from)
                .collect(),
            strangers_fork: pull && item["isCrossRepository"] != false && !is_me(author),
            at: now,
        };
        let subject = base.subject().to_lowercase();
        let make = |kind: Kind, id: &str, at: u64, who: Option<&str>| Event {
            kind,
            key: format!("{}:{id}", kind.word()),
            actor: who.map(String::from),
            own: is_me(who),
            // Someone who can write to the repository took this code in.
            strangers_fork: base.strangers_fork && kind != Kind::PrMerged,
            at,
            ..base.clone()
        };
        // Something written, and the mention in it if it has one.
        let write = |out: &mut Vec<Event>, kind, id: &str, at, v: &Value| {
            let said = text(v, "/body");
            let e = Event {
                // Only what a run is told is kept until then.
                text: said.map(|s| s.chars().take(super::event::TEXT_MAX + 1).collect()),
                url: text(v, "/url").unwrap_or(url).to_string(),
                ..make(kind, id, at, text(v, "/author/login"))
            };
            if said.is_some_and(|s| mentions(s, me)) {
                out.push(Event {
                    kind: Kind::Mentioned,
                    key: format!("mentioned:{id}"),
                    ..e.clone()
                });
            }
            out.push(e);
        };
        // An entry counts once, and only when it is newer than the last look.
        let ids = &mut self.ids;
        let mut fresh = |id: &str, at: u64| {
            let new = at + KEEP_SECS >= now && ids.insert(id.to_string(), at).is_none();
            new && since.is_some_and(|s| at + OVERLAP_SECS >= s)
        };

        let opened = fresh(&format!("opened:{subject}"), created);
        if opened {
            let kind = if pull {
                Kind::PrOpened
            } else {
                Kind::IssueOpened
            };
            write(out, kind, &subject, created, item);
        }
        for n in nodes(item, "/timelineItems/nodes") {
            let what = n["__typename"].as_str().unwrap_or_default();
            let dated = date(n, "/createdAt").or_else(|| date(n, "/submittedAt"));
            // A review not sent yet has no date.
            let (Some(id), Some(at)) = (text(n, "/id"), dated) else {
                continue;
            };
            if what == "PullRequestReview" {
                for c in nodes(n, "/comments/nodes") {
                    let (Some(cid), Some(at)) = (text(c, "/id"), date(c, "/createdAt")) else {
                        continue;
                    };
                    // Written before it was sent, maybe long before.
                    let at = at.max(date(n, "/submittedAt").unwrap_or(at));
                    if fresh(cid, at) {
                        write(out, Kind::ReviewComment, cid, at, c);
                    }
                }
            }
            if !fresh(id, at) {
                continue;
            }
            let who = text(n, "/actor/login");
            match what {
                "IssueComment" => write(out, Kind::Comment, id, at, n),
                "PullRequestReview" => {
                    // One made only of line comments was told as those.
                    let state = text(n, "/reviewState").unwrap_or_default();
                    if state != "COMMENTED" || text(n, "/body").is_some() {
                        write(out, Kind::Review, id, at, n);
                        if let Some(e) = out.last_mut() {
                            let said = e.text.take().unwrap_or_default();
                            let state = state.to_lowercase().replace('_', " ");
                            e.text = Some(format!("({state}) {said}").trim_end().to_string());
                        }
                    }
                }
                "AssignedEvent" if is_me(text(n, "/assignee/login")) => {
                    out.push(make(Kind::Assigned, id, at, who));
                }
                "ReviewRequestedEvent" if is_me(text(n, "/requestedReviewer/login")) => {
                    out.push(make(Kind::ReviewRequested, id, at, who));
                }
                "LabeledEvent" => {
                    if let Some(label) = text(n, "/label/name") {
                        out.push(Event {
                            // A filter by label is about the one just added.
                            labels: vec![label.to_string()],
                            text: Some(label.to_string()),
                            ..make(Kind::Labeled, id, at, who)
                        });
                    }
                }
                "ReadyForReviewEvent" => out.push(make(Kind::PrReady, id, at, who)),
                "MergedEvent" => out.push(make(Kind::PrMerged, id, at, who)),
                // A merge closes it too.
                "ClosedEvent" if text(item, "/state") != Some("MERGED") => {
                    let kind = if pull {
                        Kind::PrClosed
                    } else {
                        Kind::IssueClosed
                    };
                    out.push(make(kind, id, at, who));
                }
                _ => {}
            }
        }

        if !pull || text(item, "/state") != Some("OPEN") {
            return;
        }
        let before = self.pulls.get(&subject).cloned();
        let is = Seen {
            head: text(item, "/headRefOid").unwrap_or_default().to_string(),
            checks: Checks::of(item),
            conflicted: match text(item, "/mergeable") {
                Some("CONFLICTING") => true,
                Some("MERGEABLE") => false,
                // GitHub is still working it out.
                _ => before.as_ref().is_some_and(|b| b.conflicted),
            },
            at: now,
        };
        self.pulls.insert(subject, is.clone());
        // One first seen now is news only if it was just opened: an old one
        // may have failed long ago.
        let Some(before) = before.or_else(|| opened.then(Seen::default)) else {
            return;
        };
        if since.is_none() {
            return;
        }
        let moved = is.head != before.head;
        let id = format!("{}:{now}", is.head);
        if moved && !before.head.is_empty() {
            let who = text(item, "/commits/nodes/0/commit/author/user/login");
            out.push(make(Kind::PrPushed, &id, now, who));
        }
        if is.conflicted && !before.conflicted {
            out.push(make(Kind::PrConflicted, &id, now, None));
        }
        let was = if moved {
            Checks::default()
        } else {
            before.checks
        };
        let names = is.checks.failed.iter().cloned().collect::<Vec<_>>();
        let failed = (!names.is_empty()).then(|| format!("failed: {}", names.join(", ")));
        let mut checks = |kind| {
            out.push(Event {
                text: failed.clone(),
                ..make(kind, &id, now, None)
            });
        };
        if !names.is_empty() && was.failed.is_empty() {
            checks(Kind::CiFailed);
        }
        if is.checks.over && !was.over {
            checks(Kind::CiFinished);
            if names.is_empty() {
                checks(Kind::CiPassed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::event::Trigger;
    use serde_json::json;

    /// 2026-12-23T10:00:00Z.
    const T: u64 = 1_798_020_000;

    fn iso(at: u64) -> String {
        let s = at - (T - 10 * 3600);
        format!(
            "2026-12-23T{:02}:{:02}:{:02}Z",
            s / 3600,
            s / 60 % 60,
            s % 60
        )
    }

    fn check(name: &str, conclusion: &str, at: u64) -> Value {
        let done = !conclusion.is_empty();
        json!({"__typename": "CheckRun", "name": name,
            "status": if done { "COMPLETED" } else { "IN_PROGRESS" },
            "conclusion": done.then_some(conclusion), "startedAt": iso(at),
            "checkSuite": {"workflowRun": {"workflow": {"name": "CI"}}}})
    }

    fn pr(created: u64, head: &str, checks: Vec<Value>, timeline: Vec<Value>) -> Value {
        json!({"__typename": "PullRequest", "number": 41, "title": "Fix the tab",
            "url": "https://github.com/a/b/pull/41", "createdAt": iso(created),
            "body": "It was wrong", "state": "OPEN", "author": {"login": "dani"},
            "repository": {"nameWithOwner": "a/b"}, "labels": {"nodes": [{"name": "bug"}]},
            "headRefOid": head, "mergeable": "MERGEABLE",
            "commits": {"nodes": [{"commit": {"author": {"user": {"login": "dani"}},
                "statusCheckRollup": {"contexts": {"nodes": checks}}}}]},
            "timelineItems": {"nodes": timeline}})
    }

    fn answer(items: Vec<Value>) -> Vec<u8> {
        json!({"data": {"rateLimit": {"cost": 9, "remaining": 4000},
            "viewer": {"login": "Dani"}, "repository": {"a": {"nodes": items}, "b": {"nodes": []}}}})
        .to_string()
        .into_bytes()
    }

    fn look(g: &mut Github, now: u64, item: Value) -> Vec<Event> {
        g.take(&Source::Repo("a/b".into()), &answer(vec![item]), now)
            .unwrap()
            .0
    }

    fn kinds(events: &[Event]) -> Vec<&'static str> {
        events.iter().map(|e| e.kind.word()).collect()
    }

    #[test]
    fn the_first_look_only_remembers() {
        let mut g = Github::default();
        let old = json!({"__typename": "IssueComment", "id": "c1", "createdAt": iso(T - 60),
            "body": "hi", "url": "u", "author": {"login": "ana"}});
        let item = pr(
            T - 3600,
            "h1",
            vec![check("Tests", "FAILURE", T)],
            vec![old],
        );
        assert!(look(&mut g, T, item.clone()).is_empty());
        assert!(look(&mut g, T + 60, item).is_empty());
    }

    #[test]
    fn checks_are_told_as_they_change() {
        let mut g = Github::default();
        let at = |checks| pr(T - 3600, "h1", checks, vec![]);
        look(
            &mut g,
            T,
            at(vec![check("Tests", "", T), check("Lint", "", T)]),
        );
        let failed = look(
            &mut g,
            T + 60,
            at(vec![check("Tests", "FAILURE", T), check("Lint", "", T)]),
        );
        assert_eq!(kinds(&failed), ["ci_failed"]);
        assert_eq!(failed[0].text.as_deref(), Some("failed: CI/Tests"));
        let over = look(
            &mut g,
            T + 120,
            at(vec![
                check("Tests", "FAILURE", T),
                check("Lint", "SUCCESS", T),
            ]),
        );
        assert_eq!(kinds(&over), ["ci_finished"]);
        // Run again: the old failure is behind it.
        let again = |c: &str| {
            at(vec![
                check("Tests", "FAILURE", T),
                check("Tests", c, T + 130),
                check("Lint", "SUCCESS", T),
            ])
        };
        assert!(look(&mut g, T + 180, again("")).is_empty());
        let passed = look(&mut g, T + 240, again("SUCCESS"));
        assert_eq!(kinds(&passed), ["ci_finished", "ci_passed"]);
        assert!(look(&mut g, T + 300, again("SUCCESS")).is_empty());
    }

    #[test]
    fn someone_elses_fork_is_a_strangers_until_its_author_can_push() {
        let opened = |by: &str, fork: Value| {
            let mut g = Github::default();
            g.take(&Source::Repo("a/b".into()), &answer(vec![]), T)
                .unwrap();
            let mut item = pr(
                T + 30,
                "h1",
                vec![check("Tests", "FAILURE", T + 40)],
                vec![],
            );
            item["author"]["login"] = json!(by);
            item["isCrossRepository"] = fork;
            look(&mut g, T + 60, item)
        };
        let strangers = |e: &[Event]| e.iter().filter(|e| e.strangers_fork).count();
        assert_eq!(strangers(&opened("dani", json!(true))), 0, "the person's");
        assert_eq!(strangers(&opened("eve", json!(false))), 0, "no fork");
        assert_eq!(strangers(&opened("eve", Value::Null)), 3, "not said");
        let mut events = opened("eve", json!(true));
        assert_eq!(strangers(&events), 3);

        let asked = std::cell::RefCell::new(Vec::new());
        let answers = |ok: bool| {
            let asked = &asked;
            move |repo: &str, who: &str| {
                asked.borrow_mut().push(format!("{repo} {who}"));
                ok
            }
        };
        trust_who_can_push(&mut events, answers(false));
        assert_eq!(strangers(&events), 3);
        assert_eq!(asked.take(), ["a/b eve"], "once for all three");
        trust_who_can_push(&mut events, answers(true));
        assert_eq!(strangers(&events), 0);
        asked.take();
        trust_who_can_push(&mut events, answers(false));
        assert!(asked.take().is_empty(), "nobody left to ask about");
    }

    #[test]
    fn a_merged_fork_is_no_strangers_any_more() {
        let mut g = Github::default();
        let at = |timeline| {
            let mut p = pr(T - 3600, "h1", vec![], timeline);
            p["author"]["login"] = json!("eve");
            p["isCrossRepository"] = json!(true);
            p
        };
        look(&mut g, T, at(vec![]));
        let c = json!({"__typename": "IssueComment", "id": "c1", "createdAt": iso(T + 4),
            "body": "hi", "url": "u", "author": {"login": "ana"}});
        let m = json!({"__typename": "MergedEvent", "id": "m", "createdAt": iso(T + 5),
            "actor": {"login": "ana"}});
        let got = look(&mut g, T + 60, at(vec![c, m]));
        assert_eq!(kinds(&got), ["comment", "pr_merged"]);
        assert_eq!(
            (got[0].strangers_fork, got[1].strangers_fork),
            (true, false)
        );
    }

    #[test]
    fn a_push_starts_the_checks_over() {
        let mut g = Github::default();
        let at = |head, c| pr(T - 3600, head, vec![check("Tests", c, T)], vec![]);
        look(&mut g, T, at("h1", "FAILURE"));
        let pushed = look(&mut g, T + 60, at("h2", ""));
        assert_eq!(kinds(&pushed), ["pr_pushed"]);
        assert!(pushed[0].own, "the person's own commit");
        assert!(pushed[0].mine, "the person's own pull request");
        assert_eq!(pushed[0].author.as_deref(), Some("dani"));
        let failed = look(&mut g, T + 120, at("h2", "FAILURE"));
        assert_eq!(kinds(&failed), ["ci_failed", "ci_finished"]);
    }

    #[test]
    fn conflicts_are_told_once_and_unknown_changes_nothing() {
        let mut g = Github::default();
        let at = |m: &str| {
            let mut p = pr(T - 3600, "h1", vec![], vec![]);
            p["mergeable"] = json!(m);
            p
        };
        look(&mut g, T, at("MERGEABLE"));
        assert_eq!(
            kinds(&look(&mut g, T + 60, at("CONFLICTING"))),
            ["pr_conflicted"]
        );
        assert!(look(&mut g, T + 120, at("UNKNOWN")).is_empty());
        assert!(look(&mut g, T + 180, at("CONFLICTING")).is_empty());
    }

    #[test]
    fn the_timeline_is_told_once_with_who_did_it() {
        let mut g = Github::default();
        look(&mut g, T, pr(T - 3600, "h1", vec![], vec![]));
        let who = |w: &str| json!({ "login": w });
        let timeline = vec![
            json!({"__typename": "IssueComment", "id": "c1", "createdAt": iso(T + 10),
                "body": "@dani look", "url": "https://c1", "author": who("ana")}),
            json!({"__typename": "PullRequestReview", "id": "r1", "submittedAt": iso(T + 20),
                "reviewState": "CHANGES_REQUESTED", "body": "Rename it", "url": "https://r1",
                "author": who("leo"), "comments": {"nodes": [
                    {"id": "l1", "createdAt": iso(T - 5000), "body": "here", "url": "https://l1",
                     "author": who("leo")}]}}),
            // Only line comments: they are the news.
            json!({"__typename": "PullRequestReview", "id": "r2", "submittedAt": iso(T + 21),
                "reviewState": "COMMENTED", "body": "", "url": "https://r2",
                "author": who("leo"), "comments": {"nodes": []}}),
            json!({"__typename": "PullRequestReview", "id": "r3", "submittedAt": null,
                "reviewState": "PENDING", "body": "draft", "url": "https://r3",
                "author": who("dani"), "comments": {"nodes": []}}),
            json!({"__typename": "ReviewRequestedEvent", "id": "q1", "createdAt": iso(T + 22),
                "actor": who("ana"), "requestedReviewer": who("dani")}),
            json!({"__typename": "ReviewRequestedEvent", "id": "q2", "createdAt": iso(T + 22),
                "actor": who("ana"), "requestedReviewer": who("leo")}),
            json!({"__typename": "ReviewRequestedEvent", "id": "q3", "createdAt": iso(T + 22),
                "actor": who("ana"), "requestedReviewer": {}}),
            json!({"__typename": "LabeledEvent", "id": "b1", "createdAt": iso(T + 23),
                "actor": who("ana"), "label": {"name": "urgent"}}),
        ];
        let got = look(&mut g, T + 60, pr(T - 3600, "h1", vec![], timeline.clone()));
        assert_eq!(
            kinds(&got),
            [
                "mentioned",
                "comment",
                "review_comment",
                "review",
                "review_requested",
                "labeled"
            ]
        );
        assert_eq!(got[1].url, "https://c1");
        assert_eq!(got[1].actor.as_deref(), Some("ana"));
        assert_eq!(
            got[3].text.as_deref(),
            Some("(changes requested) Rename it")
        );
        let label = Trigger::parse("labeled label=urgent").unwrap();
        assert!(label.matches(&got[5]));
        assert!(look(&mut g, T + 120, pr(T - 3600, "h1", vec![], timeline)).is_empty());
    }

    #[test]
    fn a_merge_is_not_also_a_close() {
        let mut g = Github::default();
        look(&mut g, T, pr(T - 3600, "h1", vec![], vec![]));
        let ev = |t: &str, id: &str| {
            json!({"__typename": t, "id": id, "createdAt": iso(T + 5),
                "actor": {"login": "dani"}})
        };
        let mut merged = pr(
            T - 3600,
            "h1",
            vec![],
            vec![ev("MergedEvent", "m"), ev("ClosedEvent", "x")],
        );
        merged["state"] = json!("MERGED");
        assert_eq!(kinds(&look(&mut g, T + 60, merged)), ["pr_merged"]);

        let mut g = Github::default();
        look(&mut g, T, pr(T - 3600, "h1", vec![], vec![]));
        let mut closed = pr(T - 3600, "h1", vec![], vec![ev("ClosedEvent", "x")]);
        closed["state"] = json!("CLOSED");
        assert_eq!(kinds(&look(&mut g, T + 60, closed)), ["pr_closed"]);
    }

    #[test]
    fn a_new_pull_request_is_told_with_its_checks() {
        let mut g = Github::default();
        g.take(&Source::Repo("a/b".into()), &answer(vec![]), T)
            .unwrap();
        let item = pr(
            T + 30,
            "h1",
            vec![check("Tests", "FAILURE", T + 40)],
            vec![],
        );
        let got = look(&mut g, T + 60, item);
        assert_eq!(kinds(&got), ["pr_opened", "ci_failed", "ci_finished"]);
        assert!(got[0].own);
        // An old one that surfaces is not new, and its failure is old news.
        let mut old = pr(T - 9000, "h9", vec![check("Tests", "FAILURE", T)], vec![]);
        old["number"] = json!(7);
        assert!(look(&mut g, T + 120, old).is_empty());
    }

    #[test]
    fn what_happened_while_closed_is_seen_after() {
        let mut g = Github::default();
        look(&mut g, T, pr(T - 3600, "h1", vec![], vec![]));
        let json = serde_json::to_string(&g).unwrap();
        let mut g: Github = serde_json::from_str(&json).unwrap();
        let c = json!({"__typename": "IssueComment", "id": "c1", "createdAt": iso(T + 3600),
            "body": "hi", "url": "u", "author": {"login": "ana"}});
        let got = look(&mut g, T + 4 * 3600, pr(T - 3600, "h1", vec![], vec![c]));
        assert_eq!(kinds(&got), ["comment"]);
        assert_eq!(got[0].at, T + 3600);
    }

    #[test]
    fn a_source_left_and_taken_up_again_starts_from_then() {
        let mut g = Github::default();
        look(&mut g, T, pr(T - 3600, "h1", vec![], vec![]));
        g.keep_only(&BTreeSet::new());
        let c = json!({"__typename": "IssueComment", "id": "c1", "createdAt": iso(T + 5),
            "body": "hi", "url": "u", "author": {"login": "ana"}});
        assert!(look(&mut g, T + 60, pr(T - 3600, "h2", vec![], vec![c])).is_empty());
    }

    #[test]
    fn sources_are_where_the_rules_listen() {
        let a = |rules: &[&str], enabled| {
            let mut a = Automation::new("A", "x", 1);
            a.on = rules.iter().map(|r| Trigger::parse(r).unwrap()).collect();
            a.enabled = enabled;
            a
        };
        let list = [
            a(&["comment in=A/b,c/d", "review subject=a/B#7"], true),
            a(&["review_requested", "ci_failed in=a/b"], true),
            a(&["comment in=off/off"], false),
        ];
        let keys: Vec<String> = Source::wanted(&list, &[]).iter().map(Source::key).collect();
        assert_eq!(keys, ["@me", "a/b", "c/d", "a/b#7"]);
    }

    #[test]
    fn names_go_as_variables_not_in_the_query() {
        let args = Source::Item("a/b".into(), 7).gh_args();
        assert_eq!(args[..3], ["api", "graphql", "-f"]);
        assert!(args[3].starts_with("query="));
        assert_eq!(args[4..], ["-f", "o=a", "-f", "n=b", "-F", "i=7"]);
    }

    #[test]
    fn reads_slow_down_as_they_cost_more() {
        assert_eq!(interval(1, Some(4000)), 60);
        assert_eq!(interval(27, Some(4000)), 64);
        assert_eq!(interval(100, Some(4000)), 240);
        assert_eq!(interval(9999, None), 600);
        assert_eq!(interval(1, Some(100)), 600);
    }

    #[test]
    fn a_mention_is_the_whole_name() {
        assert!(mentions("hey @Dani, look", "dani"));
        assert!(mentions("@dani", "dani"));
        for s in ["@daniel", "@dani-bot", "mail x@dani", "dani"] {
            assert!(!mentions(s, "dani"), "{s}");
        }
    }

    #[test]
    fn an_answer_that_is_not_one_says_so() {
        let mut g = Github::default();
        let s = Source::Mine;
        assert!(g.take(&s, b"nope", T).is_err());
        assert!(g.take(&s, br#"{"data":null}"#, T).is_err());
        assert!(g.read.is_empty());
    }
}
