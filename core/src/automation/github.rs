//! What the triggers that repeat need from GitHub, read with one GraphQL call
//! for all of them: new pull requests, the checks of the reader's own open
//! ones, and where branches are. It reads nothing nobody waits for. The host
//! makes the call; asking and reading the answer are here.

use std::collections::HashMap;

use serde_json::Value;

use super::facts::{BranchHead, ByRun, Checks, PullFacts};
use super::{Automation, Event, EventKind, Facts, Makers, Place, Trigger};
use crate::t;
use crate::when::parse_iso;

/// New pull requests read of one repository: more than anyone opens between
/// two reads.
const NEWEST: usize = 30;
/// Open pull requests of the reader's own read of one repository.
const MINE: usize = 50;
/// A pull request opened this long before the last reading can still have been
/// missing from it: GitHub's search lags, and clocks differ.
const LAG_SECS: u64 = 120;

/// What to read of one repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// `owner/name`.
    pub repo: String,
    /// The newest open pull requests.
    pub opened: bool,
    /// The reader's own open pull requests.
    pub mine: bool,
    pub default_branch: bool,
    pub branches: Vec<String>,
    /// Pull requests by number, open or not.
    pub pulls: Vec<u64>,
}

impl Wanted {
    /// What the automations this computer runs need, a repository once.
    pub fn by<'a>(automations: impl Iterator<Item = &'a Automation>) -> Vec<Self> {
        let mut all: Vec<Self> = Vec::new();
        for a in automations.filter(|a| a.on && a.place == Place::ThisComputer) {
            let Some(one) = Self::of(&a.trigger) else {
                continue;
            };
            join_into(&mut all, one);
        }
        all
    }

    /// [`Wanted::by`] with the pull requests a trigger names. The app reads
    /// those with its GitHub tab; a server has none.
    pub fn with_named<'a>(automations: impl Iterator<Item = &'a Automation> + Clone) -> Vec<Self> {
        let mut all = Self::by(automations.clone());
        for a in automations.filter(|a| a.on && a.trigger.pull().is_some()) {
            let Some(one) = Self::for_event(&a.trigger, None) else {
                continue;
            };
            join_into(&mut all, one);
        }
        all
    }

    /// None for a trigger that is read another way, or not from GitHub.
    fn of(trigger: &Trigger) -> Option<Self> {
        let mut w = Self::default();
        w.repo = match trigger {
            Trigger::PrOpened { repo, .. } => {
                w.opened = true;
                repo
            }
            Trigger::ChecksFailOnMine { repo } => {
                w.mine = true;
                repo
            }
            Trigger::BranchMoves { repo, branch } => {
                match branch {
                    Some(branch) => w.branches.push(branch.clone()),
                    None => w.default_branch = true,
                }
                repo
            }
            _ => return None,
        }
        .clone();
        is_repo(&w.repo).then_some(w)
    }

    /// What a run by hand needs read to know its event: pull request `number`
    /// for a trigger about pull requests, else the branch.
    pub fn for_event(trigger: &Trigger, number: Option<u64>) -> Option<Self> {
        if !trigger.from_pull() {
            return Self::of(trigger);
        }
        let (repo, number) = pull_of(trigger, number)?;
        is_repo(repo).then(|| Self {
            repo: repo.to_string(),
            pulls: vec![number],
            ..Self::default()
        })
    }

    fn join(&mut self, other: Self) {
        self.opened |= other.opened;
        self.mine |= other.mine;
        self.default_branch |= other.default_branch;
        for branch in other.branches {
            if !self.branches.contains(&branch) {
                self.branches.push(branch);
            }
        }
        for number in other.pulls {
            if !self.pulls.contains(&number) {
                self.pulls.push(number);
            }
        }
    }

    fn reads_repository(&self) -> bool {
        self.opened || self.default_branch || !self.branches.is_empty() || !self.pulls.is_empty()
    }

    fn wants_pull(&self, p: &PullFacts) -> bool {
        self.repo.eq_ignore_ascii_case(&p.repo)
            && (self.opened || self.mine || self.pulls.contains(&p.number))
    }

    fn wants_head(&self, h: &BranchHead) -> bool {
        self.repo.eq_ignore_ascii_case(&h.repo)
            && ((h.is_default && self.default_branch) || self.branches.contains(&h.branch))
    }
}

fn join_into(all: &mut Vec<Wanted>, one: Wanted) {
    match all
        .iter_mut()
        .find(|w| w.repo.eq_ignore_ascii_case(&one.repo))
    {
        Some(w) => w.join(one),
        None => all.push(one),
    }
}

/// The pull request a trigger names, or the one picked for it.
fn pull_of(trigger: &Trigger, picked: Option<u64>) -> Option<(&str, u64)> {
    if let Some(named) = trigger.pull() {
        return Some(named);
    }
    match trigger {
        Trigger::PrOpened { repo, .. } | Trigger::ChecksFailOnMine { repo } => {
            Some((repo, picked?))
        }
        _ => None,
    }
}

/// `owner/name` and nothing else: it goes into a search, where a space would
/// add a term.
fn is_repo(repo: &str) -> bool {
    let ok = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| ok(owner) && ok(name))
}

// l10n: GraphQL.
const PULL: &str = "fragment P on PullRequest{number title url state createdAt author{login} \
                    headRefName headRefOid mergeable reviewDecision \
                    commits(last:1){nodes{commit{statusCheckRollup{state}}}}}";

/// The arguments for `gh` that read `wanted`. Names go in as variables, never
/// in the query's text.
pub fn args(wanted: &[Wanted]) -> Vec<String> {
    let mut names = Vec::new();
    let mut values = Vec::new();
    let mut var = |name: String, value: String| {
        names.push(format!("${name}:String!"));
        values.extend(["-f".to_string(), format!("{name}={value}")]);
    };
    let mut body = String::from("viewer{login}");
    let mut pulls = false;
    for (i, w) in wanted.iter().enumerate() {
        if w.reads_repository() {
            let (owner, name) = w.repo.split_once('/').unwrap_or_default();
            var(format!("o{i}"), owner.into());
            var(format!("n{i}"), name.into());
            body += &format!(" r{i}:repository(owner:$o{i},name:$n{i}){{id");
            if w.opened {
                body += &format!(
                    // l10n: GraphQL.
                    " opened:pullRequests(states:OPEN,first:{NEWEST},\
                     orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{...P}}}}"
                );
            }
            if w.default_branch {
                body += " defaultBranchRef{name target{oid}}";
            }
            for (j, branch) in w.branches.iter().enumerate() {
                var(format!("b{i}_{j}"), format!("refs/heads/{branch}"));
                body += &format!(" b{j}:ref(qualifiedName:$b{i}_{j}){{target{{oid}}}}");
            }
            for number in &w.pulls {
                body += &format!(" p{number}:pullRequest(number:{number}){{...P}}");
            }
            body += "}";
        }
        if w.mine {
            let search = format!(
                "repo:{} is:pr is:open author:@me sort:created-desc", // l10n: GitHub's search
                w.repo
            );
            var(format!("s{i}"), search);
            body += &format!(" m{i}:search(query:$s{i},type:ISSUE,first:{MINE}){{nodes{{...P}}}}");
        }
        pulls |= w.opened || w.mine || !w.pulls.is_empty();
    }
    let head = match names.is_empty() {
        true => String::new(),
        false => format!("({})", names.join(",")),
    };
    let fragment = if pulls { PULL } else { "" };
    let mut args = vec!["api".into(), "graphql".into(), "-f".into()];
    args.push(format!("query=query{head}{{{body}}}{fragment}"));
    args.extend(values);
    args
}

/// One answer from GitHub.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// The login GitHub is signed in with.
    pub me: String,
    pub pulls: Vec<PullFacts>,
    pub heads: Vec<BranchHead>,
    /// Repositories GitHub gave no full answer about: gone, or not allowed.
    pub missing: Vec<String>,
}

impl Reading {
    /// Reads what `gh` printed for [`args`]. One repository GitHub can't find
    /// makes `gh` fail, but it still prints the answer about the others. None
    /// when there is no answer at all.
    pub fn parse(bytes: &[u8], wanted: &[Wanted]) -> Option<Self> {
        let answer: Value = serde_json::from_slice(bytes).ok()?;
        let data = answer.get("data").filter(|d| d.is_object())?;
        let mut out = Self {
            me: text(&data["viewer"]["login"]),
            ..Self::default()
        };
        for (i, w) in wanted.iter().enumerate() {
            let repository = &data[format!("r{i}")];
            let mine = &data[format!("m{i}")];
            if (w.reads_repository() && repository.is_null()) || (w.mine && mine.is_null()) {
                out.missing.push(w.repo.clone());
            }
            let nodes = [&repository["opened"], mine]
                .into_iter()
                .filter_map(|list| list["nodes"].as_array())
                .flatten()
                .chain(w.pulls.iter().map(|n| &repository[format!("p{n}")]));
            for node in nodes {
                if let Some(pull) = pull(&w.repo, node)
                    && !out
                        .pulls
                        .iter()
                        .any(|p| p.repo == pull.repo && p.number == pull.number)
                {
                    out.pulls.push(pull);
                }
            }
            let main = &repository["defaultBranchRef"];
            let default = text(&main["name"]);
            out.add_head(&w.repo, &default, true, main);
            for (j, branch) in w.branches.iter().enumerate() {
                out.add_head(&w.repo, branch, false, &repository[format!("b{j}")]);
            }
        }
        Some(out)
    }

    fn add_head(&mut self, repo: &str, branch: &str, is_default: bool, at: &Value) {
        let sha = text(&at["target"]["oid"]);
        // The default branch can be asked for by its name as well.
        let known = |h: &BranchHead| h.repo == repo && h.branch == branch;
        if sha.is_empty() || branch.is_empty() || self.heads.iter().any(known) {
            return;
        }
        self.heads.push(BranchHead {
            repo: repo.into(),
            branch: branch.into(),
            is_default,
            sha,
            ..BranchHead::default()
        });
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn pull(repo: &str, p: &Value) -> Option<PullFacts> {
    let state = text(&p["state"]);
    Some(PullFacts {
        repo: repo.into(),
        number: p["number"].as_u64()?,
        title: text(&p["title"]),
        branch: text(&p["headRefName"]),
        url: text(&p["url"]),
        head: text(&p["headRefOid"]),
        author: text(&p["author"]["login"]),
        opened_at: parse_iso(&text(&p["createdAt"])).unwrap_or(0),
        open: state == "OPEN",
        merged: state == "MERGED",
        checks: match p["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str() {
            Some("SUCCESS") => Checks::Passed,
            Some("FAILURE" | "ERROR") => Checks::Failed,
            Some(_) => Checks::Running,
            None => Checks::Unknown,
        },
        mergeable: text(&p["mergeable"]),
        review: text(&p["reviewDecision"]),
        ..PullFacts::default()
    })
}

/// What the last readings showed, with when it changed.
#[derive(Clone, Debug, Default)]
pub struct Watched {
    pub me: String,
    pulls: Vec<PullFacts>,
    heads: Vec<BranchHead>,
    /// When each repository's pull requests were last read, in unix seconds.
    read_at: HashMap<String, u64>,
}

impl Watched {
    /// Forgets what `wanted` leaves out. What changes while nobody waits for
    /// it must not count when someone does again.
    pub fn keep_only(&mut self, wanted: &[Wanted]) {
        self.pulls
            .retain(|p| wanted.iter().any(|w| w.wants_pull(p)));
        self.heads
            .retain(|h| wanted.iter().any(|w| w.wants_head(h)));
        self.read_at.retain(|repo, _| {
            wanted
                .iter()
                .any(|w| w.mine && w.repo.eq_ignore_ascii_case(repo))
        });
    }

    /// Takes the answer about `wanted`, read at `now`.
    pub fn take(&mut self, wanted: &[Wanted], reading: Reading, now: u64) {
        let Reading {
            me,
            pulls,
            heads,
            missing,
        } = reading;
        if !me.is_empty() {
            self.me = me;
        }
        let gone = |repo: &str| missing.iter().any(|m| m == repo);
        let before = std::mem::take(&mut self.pulls);
        self.pulls = pulls
            .into_iter()
            .map(|p| {
                let old = before
                    .iter()
                    .find(|b| b.repo == p.repo && b.number == p.number);
                let last = self.read_at.get(&p.repo);
                // Not there at the last reading because it did not exist:
                // its checks ran since.
                let is_new = last.is_some_and(|at| p.opened_at + LAG_SECS >= *at);
                let nothing = PullFacts::default();
                p.after(old.or(is_new.then_some(&nothing)), now)
            })
            .collect();
        for old in before {
            let read = |p: &PullFacts| p.repo == old.repo && p.number == old.number;
            if gone(&old.repo) && !self.pulls.iter().any(read) {
                self.pulls.push(old);
            }
        }
        let before = std::mem::take(&mut self.heads);
        self.heads = heads
            .into_iter()
            .map(|mut h| {
                if let Some(old) = before
                    .iter()
                    .find(|b| b.repo == h.repo && b.branch == h.branch)
                {
                    h.moved_at = if old.sha == h.sha { old.moved_at } else { now };
                }
                h
            })
            .collect();
        for old in before {
            let read = |h: &BranchHead| h.repo == old.repo && h.branch == old.branch;
            if gone(&old.repo) && !self.heads.iter().any(read) {
                self.heads.push(old);
            }
        }
        for w in wanted.iter().filter(|w| w.mine && !gone(&w.repo)) {
            self.read_at.insert(w.repo.clone(), now);
        }
    }

    pub fn pulls(&self) -> &[PullFacts] {
        &self.pulls
    }

    pub fn heads(&self) -> &[BranchHead] {
        &self.heads
    }

    /// The commits whose maker has to be known before they count.
    pub fn commits(&self) -> impl Iterator<Item = &str> {
        let pulls = self.pulls.iter().map(|p| p.head.as_str());
        pulls.chain(self.heads.iter().map(|h| h.sha.as_str()))
    }

    /// Adds what was read to `facts`, with the runs that made it. A commit
    /// `made` does not know yet is left out: it could start the automation
    /// that made it. `opened` gives the run that opened a pull request.
    pub fn add_to(
        &self,
        facts: &mut Facts,
        made: &Makers,
        opened: impl Fn(&PullFacts) -> Option<ByRun>,
    ) {
        if facts.me.is_empty() {
            facts.me.clone_from(&self.me);
        }
        for p in &self.pulls {
            let Some(head_by) = made.of(&p.head) else {
                continue;
            };
            let mut p = p.clone();
            p.head_by = head_by;
            // Seen on GitHub before its session says so: by its commit.
            p.by = opened(&p).or(head_by);
            facts.pulls.push(p);
        }
        for h in &self.heads {
            if let Some(by) = made.of(&h.sha) {
                let mut h = h.clone();
                h.by = by;
                facts.heads.push(h);
            }
        }
    }
}

/// What a run by hand needs before it can start ([`Event::to_run`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToRun {
    /// Nothing: it is about this event, or about none.
    About(Option<Event>),
    /// This read from GitHub, for [`Event::from_reading`].
    Read(Wanted),
    /// It can't run, in the reader's words.
    Refused(String),
}

impl Event {
    /// What a run by hand is about: pull request `number` of the trigger's
    /// repository, or the branch's current head, its newest failed run, or the
    /// session. A trigger that names its pull request takes that one, whatever
    /// `number` is.
    pub fn to_run(trigger: &Trigger, number: Option<u64>, facts: &Facts) -> ToRun {
        if let Some(event) = Self::picked(trigger, number, facts) {
            return ToRun::About(Some(event));
        }
        if !trigger.needs_github() {
            return ToRun::About(None);
        }
        if trigger.wants_pull() && number.is_none() {
            return ToRun::Refused(t!("automations-pick-pull").to_string());
        }
        match Wanted::for_event(trigger, number) {
            Some(wanted) => ToRun::Read(wanted),
            None => ToRun::Refused(t!("automations-no-event").to_string()),
        }
    }

    /// The same once GitHub answered.
    pub fn from_reading(
        trigger: &Trigger,
        number: Option<u64>,
        read: Reading,
    ) -> Result<Self, String> {
        let facts = Facts {
            me: read.me,
            pulls: read.pulls,
            heads: read.heads,
            ..Facts::default()
        };
        Self::picked(trigger, number, &facts).ok_or_else(|| t!("automations-no-event").to_string())
    }

    /// The event a run by hand is about: pull request `number` for a trigger
    /// about pull requests (one that names its own takes that), else the
    /// branch's head, its newest failed run, or the session. None when `facts`
    /// don't show it, and for a trigger without an event.
    pub fn picked(trigger: &Trigger, number: Option<u64>, facts: &Facts) -> Option<Self> {
        let kind = match trigger {
            Trigger::PrChecksPass { .. } => EventKind::ChecksPass,
            Trigger::PrMerged { .. } => EventKind::Merged,
            Trigger::PrOpened { .. } => EventKind::Opened,
            Trigger::ChecksFailOnMine { .. } => EventKind::ChecksFail,
            Trigger::BranchMoves { repo, branch } => {
                return facts
                    .heads
                    .iter()
                    .find(|h| h.is_on(repo, branch.as_deref()))
                    .map(Self::head);
            }
            Trigger::CiFailed { project, branch } => {
                return facts
                    .failed_runs
                    .iter()
                    .filter(|r| Some(&r.project) == project.as_ref() && &r.branch == branch)
                    .max_by_key(|r| r.at)
                    .map(Self::failed_run);
            }
            Trigger::SessionDone { id, title } => return Some(Self::session(id, title)),
            Trigger::ByHand | Trigger::Schedule(_) | Trigger::At { .. } => return None,
        };
        let (repo, number) = pull_of(trigger, number)?;
        facts.pull(repo, number).map(|p| Self::pull(kind, p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{Memory, Outcome, Step, check};
    use serde_json::json;

    #[test]
    fn a_run_by_hand_says_what_it_still_needs() {
        let opened = Trigger::PrOpened {
            repo: REPO.into(),
            by_others: false,
        };
        let none = Facts::default();
        assert_eq!(
            Event::to_run(&Trigger::ByHand, None, &none),
            ToRun::About(None)
        );
        assert!(matches!(
            Event::to_run(&opened, None, &none),
            ToRun::Refused(_)
        ));
        let ToRun::Read(wanted) = Event::to_run(&opened, Some(64), &none) else {
            panic!("it is not known yet");
        };
        assert_eq!(wanted.pulls, [64]);
        let read = Reading {
            pulls: vec![PullFacts {
                repo: REPO.into(),
                number: 64,
                ..Default::default()
            }],
            ..Default::default()
        };
        let event = Event::from_reading(&opened, Some(64), read.clone()).unwrap();
        assert_eq!(event.number, Some(64));
        assert!(Event::from_reading(&opened, Some(65), read).is_err());
    }

    const REPO: &str = "ArakunAI/arakun";
    const T0: u64 = 1_767_600_000;

    fn opened(repo: &str) -> Trigger {
        Trigger::PrOpened {
            repo: repo.into(),
            by_others: true,
        }
    }

    fn mine(repo: &str) -> Trigger {
        Trigger::ChecksFailOnMine { repo: repo.into() }
    }

    fn moves(repo: &str, branch: Option<&str>) -> Trigger {
        Trigger::BranchMoves {
            repo: repo.into(),
            branch: branch.map(Into::into),
        }
    }

    fn automation(trigger: Trigger) -> Automation {
        Automation {
            id: 7,
            name: "Test".into(),
            repeat: trigger.default_repeat(),
            trigger,
            steps: vec![Step::Notify { text: "x".into() }],
            made: T0,
            ..Default::default()
        }
    }

    fn wanted(triggers: &[Trigger]) -> Vec<Wanted> {
        let all: Vec<_> = triggers.iter().cloned().map(automation).collect();
        Wanted::by(all.iter())
    }

    /// A pull request as GitHub answers it.
    fn node(number: u64, author: &str, head: &str, checks: Option<&str>) -> Value {
        json!({
            "number": number, "title": "Fix the relay", "state": "OPEN",
            "url": format!("https://github.com/{REPO}/pull/{number}"),
            "createdAt": "2026-01-05T08:00:10Z", "author": {"login": author},
            "headRefName": "fix/relay", "headRefOid": head,
            "mergeable": "MERGEABLE", "reviewDecision": null,
            "commits": {"nodes": [{"commit": {
                "statusCheckRollup": checks.map(|state| json!({"state": state}))}}]},
        })
    }

    fn read(answer: Value, wanted: &[Wanted]) -> Reading {
        Reading::parse(answer.to_string().as_bytes(), wanted).unwrap()
    }

    #[test]
    fn a_server_also_reads_the_pull_requests_that_are_named() {
        let named = |number| Trigger::PrChecksPass {
            repo: REPO.into(),
            number,
        };
        let mut off = automation(named(9));
        off.on = false;
        let all = [
            automation(opened(REPO)),
            automation(named(64)),
            automation(named(64)),
            off,
        ];
        assert!(Wanted::by(all.iter())[0].pulls.is_empty());
        let wanted = Wanted::with_named(all.iter());
        assert_eq!(wanted.len(), 1);
        assert_eq!((wanted[0].opened, &wanted[0].pulls[..]), (true, &[64][..]));
        // What was read of one stays until nobody waits for it.
        let only = Wanted::with_named(all[1..2].iter());
        let pull = PullFacts {
            repo: REPO.into(),
            number: 64,
            ..Default::default()
        };
        assert!(only[0].wants_pull(&pull));
        assert!(!only[0].wants_pull(&PullFacts { number: 65, ..pull }));
    }

    #[test]
    fn it_reads_only_what_an_automation_that_is_on_waits_for() {
        assert_eq!(wanted(&[Trigger::ByHand]), []);
        let mut off = automation(opened(REPO));
        off.on = false;
        let mut elsewhere = automation(opened(REPO));
        elsewhere.place = Place::Server("studio".into());
        assert_eq!(Wanted::by([off, elsewhere].iter()), []);

        let all = wanted(&[
            opened(REPO),
            moves("arakunai/ARAKUN", None),
            moves(REPO, Some("next")),
            moves(REPO, Some("next")),
            mine("o/r"),
            // Would add a term to the search.
            mine("o/r is:closed"),
        ]);
        assert_eq!(
            all,
            [
                Wanted {
                    repo: REPO.into(),
                    opened: true,
                    default_branch: true,
                    branches: vec!["next".into()],
                    ..Default::default()
                },
                Wanted {
                    repo: "o/r".into(),
                    mine: true,
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn all_repositories_are_read_with_one_call() {
        let args = args(&wanted(&[opened(REPO), moves("o/r", Some("a\"){evil}"))]));
        assert_eq!(args[..3], ["api", "graphql", "-f"]);
        let query = &args[3];
        assert!(
            query.starts_with(
                "query=query($o0:String!,$n0:String!,$o1:String!,$n1:String!,$b1_0:String!)"
            ),
            "{query}"
        );
        assert_eq!(query.matches("fragment P").count(), 1);
        assert_eq!(query.matches('{').count(), query.matches('}').count());
        // A branch name can't change the query.
        assert!(!query.contains("evil"));
        assert_eq!(args.last().unwrap(), "b1_0=refs/heads/a\"){evil}");
        // Nothing about pull requests when only branches are waited for.
        let args = super::args(&wanted(&[moves(REPO, None)]));
        assert!(!args[3].contains("PullRequest") && args[3].contains("defaultBranchRef"));
    }

    #[test]
    fn an_answer_becomes_facts() {
        let wanted = wanted(&[
            opened(REPO),
            mine(REPO),
            moves(REPO, None),
            moves(REPO, Some("main")),
        ]);
        let reading = read(
            json!({"data": {
                "viewer": {"login": "rik"},
                "r0": {
                    "opened": {"nodes": [node(65, "dani", "abc", None), node(64, "rik", "def", Some("PENDING"))]},
                    "defaultBranchRef": {"name": "main", "target": {"oid": "111"}},
                    "b0": {"target": {"oid": "111"}},
                },
                "m0": {"nodes": [node(64, "rik", "def", Some("PENDING"))]},
            }}),
            &wanted,
        );
        assert_eq!(reading.me, "rik");
        assert_eq!(
            reading.pulls.iter().map(|p| p.number).collect::<Vec<_>>(),
            [65, 64]
        );
        let p = &reading.pulls[0];
        assert_eq!(
            (
                p.author.as_str(),
                p.branch.as_str(),
                p.head.as_str(),
                p.open
            ),
            ("dani", "fix/relay", "abc", true)
        );
        assert_eq!((p.opened_at, p.checks), (T0 + 10, Checks::Unknown));
        assert_eq!(reading.pulls[1].checks, Checks::Running);
        assert_eq!(reading.heads.len(), 1);
        assert!(reading.heads[0].is_default && reading.heads[0].moved_at == 0);
        assert_eq!(Reading::parse(b"gh: not signed in", &wanted), None);
        assert_eq!(Reading::parse(br#"{"data":null}"#, &wanted), None);
    }

    #[test]
    fn a_repository_that_is_gone_keeps_the_others_and_its_own_last_reading() {
        let wanted = wanted(&[moves("o/gone", None), moves(REPO, None)]);
        let head =
            |sha: &str| json!({"defaultBranchRef": {"name": "main", "target": {"oid": sha}}});
        let mut w = Watched::default();
        w.take(
            &wanted,
            read(json!({"data": {"r0": head("a"), "r1": head("b")}}), &wanted),
            T0,
        );
        w.take(
            &wanted,
            read(
                json!({"data": {"r0": null, "r1": head("c")}, "errors": []}),
                &wanted,
            ),
            T0 + 60,
        );
        let seen: Vec<_> = w
            .heads()
            .iter()
            .map(|h| (h.sha.as_str(), h.moved_at))
            .collect();
        assert_eq!(seen, [("c", T0 + 60), ("a", 0)]);
    }

    /// Checks `a` on each answer, a minute apart, and gives what it fired on.
    fn fired(a: &Automation, answers: &[Value]) -> Vec<String> {
        let wanted = Wanted::by([a.clone()].iter());
        let (mut w, mut memory) = (Watched::default(), Memory::made(T0));
        let mut fired = Vec::new();
        for (i, answer) in answers.iter().enumerate() {
            let now = T0 + 60 * (i as u64 + 1);
            w.take(&wanted, read(answer.clone(), &wanted), now);
            let facts = Facts {
                me: w.me.clone(),
                pulls: w.pulls().to_vec(),
                heads: w.heads().to_vec(),
                ..Default::default()
            };
            if let Outcome::Fire(all) = check(a, &mut memory, &facts, now) {
                fired.extend(all.into_iter().filter_map(|f| f.event.map(|e| e.key)));
            }
        }
        fired
    }

    #[test]
    fn a_new_pull_request_fires_once_and_not_for_its_author() {
        let answer = |nodes: Vec<Value>| json!({"data": {"viewer": {"login": "rik"}, "r0": {"opened": {"nodes": nodes}}}});
        let mut old = node(1, "dani", "a", None);
        old["createdAt"] = "2025-12-01T00:00:00Z".into();
        let theirs = node(65, "dani", "b", None);
        let own = node(66, "rik", "c", None);
        let answers = [
            answer(vec![old.clone()]),
            answer(vec![own.clone(), theirs.clone(), old.clone()]),
            answer(vec![own, theirs, old]),
        ];
        assert_eq!(
            fired(&automation(opened(REPO)), &answers),
            ["pull:arakunai/arakun#65:opened"]
        );
    }

    #[test]
    fn checks_that_fail_fire_once_for_each_commit() {
        let answer = |head: &str, checks: &str| {
            let nodes = [node(64, "rik", head, Some(checks))];
            json!({"data": {"viewer": {"login": "rik"}, "m0": {"nodes": nodes}}})
        };
        let mut before = answer("a", "FAILURE");
        before["data"]["m0"]["nodes"][0]["createdAt"] = "2025-12-01T00:00:00Z".into();
        let answers = [
            // They failed before anyone waited.
            before,
            answer("b", "PENDING"),
            answer("b", "FAILURE"),
            answer("b", "FAILURE"),
            // Pushed and failed between two readings.
            answer("c", "ERROR"),
        ];
        assert_eq!(
            fired(&automation(mine(REPO)), &answers),
            [
                "pull:arakunai/arakun#64:checks-fail:b",
                "pull:arakunai/arakun#64:checks-fail:c"
            ]
        );
    }

    #[test]
    fn a_pull_request_opened_and_failed_between_two_readings_fires() {
        let answer = |nodes: Vec<Value>| json!({"data": {"viewer": {"login": "rik"}, "m0": {"nodes": nodes}}});
        let answers = [
            answer(vec![]),
            answer(vec![node(64, "rik", "a", Some("FAILURE"))]),
        ];
        assert_eq!(
            fired(&automation(mine(REPO)), &answers),
            ["pull:arakunai/arakun#64:checks-fail:a"]
        );
    }

    #[test]
    fn new_commits_on_a_branch_fire_but_not_the_ones_already_there() {
        let answer = |sha: &str| {
            json!({"data": {"r0": {
                "defaultBranchRef": {"name": "main", "target": {"oid": sha}},
                "b0": {"target": {"oid": sha}}}}})
        };
        let answers = [answer("a"), answer("a"), answer("b"), answer("b")];
        for branch in [None, Some("main")] {
            let a = automation(moves(REPO, branch));
            assert_eq!(fired(&a, &answers), ["head:b"], "{branch:?}");
        }
    }

    #[test]
    fn what_changed_while_nobody_waited_does_not_count() {
        let on = wanted(&[moves(REPO, None)]);
        let answer = |sha: &str| {
            let r = json!({"defaultBranchRef": {"name": "main", "target": {"oid": sha}}});
            read(json!({"data": {"r0": r}}), &on)
        };
        let mut w = Watched::default();
        w.take(&on, answer("a"), T0);
        w.keep_only(&on);
        assert_eq!(w.heads().len(), 1);
        w.keep_only(&wanted(&[moves(REPO, Some("next"))]));
        w.take(&on, answer("b"), T0 + 60);
        assert_eq!(w.heads()[0].moved_at, 0);
    }

    #[test]
    fn a_run_by_hand_gets_the_event_picked_for_it() {
        let facts = Facts {
            pulls: vec![PullFacts {
                repo: REPO.into(),
                number: 64,
                head: "abc".into(),
                ..Default::default()
            }],
            heads: vec![BranchHead {
                repo: REPO.into(),
                branch: "main".into(),
                is_default: true,
                sha: "def".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let key = |t: Trigger, n| Event::picked(&t, n, &facts).map(|e| e.key);
        assert_eq!(
            key(opened(REPO), Some(64)).as_deref(),
            Some("pull:arakunai/arakun#64:opened")
        );
        assert_eq!(
            key(mine(REPO), Some(64)).as_deref(),
            Some("pull:arakunai/arakun#64:checks-fail:abc")
        );
        // It needs a pick, and one that is there.
        assert_eq!(key(opened(REPO), None), None);
        assert_eq!(key(opened(REPO), Some(9)), None);
        // One that names its pull request takes that one.
        let merged = Trigger::PrMerged {
            repo: REPO.into(),
            number: 64,
        };
        assert_eq!(
            key(merged.clone(), Some(9)).as_deref(),
            Some("pull:arakunai/arakun#64:merged")
        );
        assert_eq!(key(moves(REPO, None), None).as_deref(), Some("head:def"));
        assert_eq!(key(moves(REPO, Some("next")), None), None);
        assert_eq!(key(Trigger::ByHand, Some(64)), None);

        let pulls = |t: &Trigger, n| Wanted::for_event(t, n).map(|w| w.pulls);
        assert_eq!(pulls(&opened(REPO), Some(9)), Some(vec![9]));
        assert_eq!(pulls(&opened(REPO), None), None);
        assert_eq!(pulls(&merged, None), Some(vec![64]));
        let branch = Wanted::for_event(&moves(REPO, Some("next")), None).unwrap();
        assert_eq!(branch.branches, ["next"]);
        assert_eq!(Wanted::for_event(&Trigger::ByHand, Some(1)), None);
    }
}
