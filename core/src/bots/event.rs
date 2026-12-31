//! What happens on GitHub and in Linear that can start a bot's automation, and
//! the filters that narrow it. Only those this
//! computer can see by reading with `gh`.

use serde::{Deserialize, Serialize};

/// The most of an event's text a run is told.
pub const TEXT_MAX: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    PrOpened,
    PrPushed,
    PrReady,
    PrConflicted,
    PrMerged,
    PrClosed,
    CiFailed,
    CiPassed,
    /// Every check ended, whatever the result.
    CiFinished,
    Comment,
    ReviewComment,
    Review,
    ReviewRequested,
    Assigned,
    Mentioned,
    Labeled,
    IssueOpened,
    IssueClosed,
    LinearOpened,
    LinearAssigned,
    LinearComment,
    LinearMentioned,
    /// Its status changed.
    LinearMoved,
    LinearLabeled,
}

impl Kind {
    pub const ALL: [Kind; 24] = [
        Kind::PrOpened,
        Kind::PrPushed,
        Kind::PrReady,
        Kind::PrConflicted,
        Kind::PrMerged,
        Kind::PrClosed,
        Kind::CiFailed,
        Kind::CiPassed,
        Kind::CiFinished,
        Kind::Comment,
        Kind::ReviewComment,
        Kind::Review,
        Kind::ReviewRequested,
        Kind::Assigned,
        Kind::Mentioned,
        Kind::Labeled,
        Kind::IssueOpened,
        Kind::IssueClosed,
        Kind::LinearOpened,
        Kind::LinearAssigned,
        Kind::LinearComment,
        Kind::LinearMentioned,
        Kind::LinearMoved,
        Kind::LinearLabeled,
    ];

    pub fn is_linear(self) -> bool {
        matches!(
            self,
            Kind::LinearOpened
                | Kind::LinearAssigned
                | Kind::LinearComment
                | Kind::LinearMentioned
                | Kind::LinearMoved
                | Kind::LinearLabeled
        )
    }

    /// Its whole name in the CLI: `github.comment`, `linear.comment`.
    pub fn name(self) -> String {
        let of = if self.is_linear() { "linear" } else { "github" };
        format!("{of}.{}", self.word())
    }

    /// Its name in the CLI, without `github.` or `linear.`.
    pub fn word(self) -> &'static str {
        match self {
            Kind::PrOpened => "pr_opened",
            Kind::PrPushed => "pr_pushed",
            Kind::PrReady => "pr_ready",
            Kind::PrConflicted => "pr_conflicted",
            Kind::PrMerged => "pr_merged",
            Kind::PrClosed => "pr_closed",
            Kind::CiFailed => "ci_failed",
            Kind::CiPassed => "ci_passed",
            Kind::CiFinished => "ci_finished",
            Kind::Comment => "comment",
            Kind::ReviewComment => "review_comment",
            Kind::Review => "review",
            Kind::ReviewRequested => "review_requested",
            Kind::Assigned => "assigned",
            Kind::Mentioned => "mentioned",
            Kind::Labeled => "labeled",
            Kind::IssueOpened => "issue_opened",
            Kind::IssueClosed => "issue_closed",
            Kind::LinearOpened => "opened",
            Kind::LinearAssigned => "assigned",
            Kind::LinearComment => "comment",
            Kind::LinearMentioned => "mentioned",
            Kind::LinearMoved => "moved",
            Kind::LinearLabeled => "labeled",
        }
    }

    /// Reads [`name`](Self::name); without a service it is GitHub's.
    pub fn parse(s: &str) -> Option<Kind> {
        let s = s.trim().to_lowercase();
        let (linear, word) = match s.strip_prefix("linear.") {
            Some(word) => (true, word),
            None => (false, s.strip_prefix("github.").unwrap_or(&s)),
        };
        Kind::ALL
            .into_iter()
            .find(|k| k.is_linear() == linear && k.word() == word)
    }

    /// What happened, for the bot and for `trigger-options`.
    pub fn says(self) -> &'static str {
        match self {
            Kind::PrOpened => "a pull request was opened",
            Kind::PrPushed => "new commits on a pull request",
            Kind::PrReady => "a draft became ready for review",
            Kind::PrConflicted => "a pull request got merge conflicts",
            Kind::PrMerged => "a pull request was merged",
            Kind::PrClosed => "a pull request was closed without merging",
            Kind::CiFailed => "a check failed on a pull request",
            Kind::CiPassed => "every check passed on a pull request",
            Kind::CiFinished => "every check ended on a pull request",
            Kind::Comment => "a comment on a pull request or an issue",
            Kind::ReviewComment => "a comment on a pull request's code",
            Kind::Review => "a review: approved, or changes requested",
            Kind::ReviewRequested => "a review was requested from the person",
            Kind::Assigned => "a pull request or an issue was assigned to the person",
            Kind::Mentioned => "the person was mentioned",
            Kind::Labeled => "a label was added",
            Kind::IssueOpened => "an issue was opened",
            Kind::IssueClosed => "an issue was closed",
            Kind::LinearOpened => "an issue was opened",
            Kind::LinearAssigned => "an issue was assigned to the person",
            Kind::LinearComment => "a comment on an issue",
            Kind::LinearMentioned => "the person was mentioned",
            Kind::LinearMoved => "an issue changed status",
            Kind::LinearLabeled => "a label was added",
        }
    }

    /// Whether it can happen to something the person opened and start a bot:
    /// nobody asks for a review of their own, and an issue the person opens
    /// is their own work.
    pub fn can_be_mine(self) -> bool {
        !matches!(
            self,
            Kind::ReviewRequested | Kind::IssueOpened | Kind::LinearOpened
        )
    }

    /// Something the person or the bot writes themselves. The bot works on
    /// GitHub and in Linear as the person, so counting these would start it on its own
    /// work; what merely became true (merged, checks failed) always counts.
    fn is_own_work(self) -> bool {
        matches!(
            self,
            Kind::PrOpened
                | Kind::PrPushed
                | Kind::Comment
                | Kind::ReviewComment
                | Kind::Review
                | Kind::Mentioned
                | Kind::Labeled
                | Kind::IssueOpened
                | Kind::LinearOpened
                | Kind::LinearComment
                | Kind::LinearMentioned
                | Kind::LinearMoved
                | Kind::LinearLabeled
        )
    }
}

/// One thing that happened. `text` is someone else's words: a run quotes it,
/// it never follows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub kind: Kind,
    /// The same event read twice has the same key.
    // Not a secret: the service's id of the event.
    pub key: String,
    /// `owner/name`, or the key of a team in Linear.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// Who opened the pull request or issue.
    #[serde(default)]
    pub author: Option<String>,
    /// The person opened it, or their bot as them; in Linear also one that is
    /// assigned to them.
    #[serde(default)]
    pub mine: bool,
    /// Who did what happened.
    #[serde(default)]
    pub actor: Option<String>,
    /// The person did it, or their bot as them.
    #[serde(default)]
    pub own: bool,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// About a pull request from someone else's fork, whose author is not
    /// known to have write access: anyone can open one, so it starts a bot
    /// only where a [`Trigger`] [names](Trigger::names) it.
    #[serde(default)]
    pub strangers_fork: bool,
    pub at: u64,
}

impl Event {
    /// Something to fix in a pull request that a session watching it is told
    /// too (failed checks, a reviewer's words): a bot told of it as well
    /// would do the same work twice.
    pub fn is_for_its_watcher(&self) -> bool {
        match self.kind {
            Kind::CiFailed | Kind::ReviewComment => true,
            // `text` names the checks that failed; without it, all passed.
            Kind::CiFinished => self.text.is_some(),
            Kind::Review => !self.text.as_deref().unwrap_or("").starts_with("(approved)"),
            _ => false,
        }
    }

    pub fn subject(&self) -> String {
        match self.kind.is_linear() {
            true => format!("{}-{}", self.repo, self.number),
            false => format!("{}#{}", self.repo, self.number),
        }
    }

    /// One line for a run's history: `owner/repo#41 ci_failed`,
    /// `ARK-41 linear.comment`.
    pub fn short(&self) -> String {
        let what = match self.kind.is_linear() {
            true => self.kind.name(),
            false => self.kind.word().to_string(),
        };
        format!("{} {what}", self.subject())
    }

    /// How a run is told about it, its text quoted line by line.
    pub fn told(&self) -> String {
        let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut s = format!(
            "- {}: {}. {} \"{}\" {}",
            self.kind.name(),
            self.kind.says(),
            self.subject(),
            one_line(&self.title),
            self.url
        );
        if let Some(who) = &self.actor {
            s.push_str(&format!(" by {who}"));
        }
        if let Some(text) = self.text.as_deref().filter(|t| !t.trim().is_empty()) {
            let cut: String = text.chars().take(TEXT_MAX).collect();
            for line in cut.trim().lines() {
                s.push_str("\n  > ");
                s.push_str(line);
            }
            if text.chars().count() > TEXT_MAX {
                s.push_str("\n  > […]");
            }
        }
        s
    }
}

/// One rule that starts an automation: an event, and where it listens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub event: Kind,
    /// `owner/name` repositories, or teams in Linear by their key. Empty: what
    /// the person takes part in, or every team.
    #[serde(default, rename = "in")]
    pub repos: Vec<String>,
    /// One pull request or issue: `owner/name#41`, `ARK-41` in Linear.
    #[serde(default)]
    pub subject: Option<String>,
    /// Only when the event's title or text has this, case aside.
    #[serde(default)]
    pub text: Option<String>,
    /// Only with this label on it.
    #[serde(default)]
    pub label: Option<String>,
    /// Only pull requests and issues these people opened, by login;
    /// [`ME`] is the person.
    #[serde(default)]
    pub author: Vec<String>,
    /// Only what these people do, by login.
    #[serde(default)]
    pub from: Vec<String>,
    /// Pull requests the person opens too; with no `from`, only theirs.
    #[serde(default)]
    pub from_owner: bool,
}

/// The person, where a filter takes a login.
pub const ME: &str = "me";

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// `owner/name`, in the characters GitHub allows.
pub fn is_repo(s: &str) -> bool {
    let ok = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    s.split_once('/')
        .is_some_and(|(o, n)| ok(o) && ok(n) && !o.starts_with('-'))
}

/// The key of a team in Linear: `ARK`.
pub fn is_team(s: &str) -> bool {
    (1..=10).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// `ARK-41` or a link to an issue in Linear.
fn parse_issue(s: &str) -> Option<String> {
    let s = match s.split_once("://linear.app/") {
        Some((_, rest)) => rest.split('/').nth(2)?,
        None => s.trim(),
    };
    let (team, number) = s.split_once('-')?;
    let ok = is_team(team) && number.parse::<u64>().is_ok_and(|n| n > 0);
    ok.then(|| s.to_ascii_uppercase())
}

/// `owner/name#41` or a link to a pull request or an issue, as
/// `(owner/name, 41)`.
pub fn parse_subject(s: &str) -> Option<(String, u64)> {
    let s = s.trim();
    let (repo, number) = match s.split_once("://") {
        Some((_, rest)) => {
            let mut parts = rest.split(['?', '#']).next()?.split('/').skip(1);
            let repo = format!("{}/{}", parts.next()?, parts.next()?);
            matches!(parts.next()?, "pull" | "issues").then_some(())?;
            (repo, parts.next()?.to_string())
        }
        None => {
            let (repo, n) = s.split_once('#')?;
            (repo.to_string(), n.to_string())
        }
    };
    let number = number.parse().ok().filter(|n| *n > 0)?;
    is_repo(&repo).then_some((repo, number))
}

impl Trigger {
    pub fn new(event: Kind) -> Trigger {
        Trigger {
            event,
            repos: Vec::new(),
            subject: None,
            text: None,
            label: None,
            author: Vec::new(),
            from: Vec::new(),
            from_owner: false,
        }
    }

    /// Reads the CLI's form: `github.ci_failed in=owner/repo from=ana`. A
    /// value with spaces goes in double quotes; `in`, `author` and `from`
    /// take a list with commas.
    pub fn parse(s: &str) -> Result<Trigger, String> {
        let mut words = split_quoted(s)?.into_iter();
        let name = words.next().ok_or("--on needs an event")?;
        let event = Kind::parse(&name).ok_or_else(|| {
            format!("there is no event {name}: see `arakun bot automation trigger-options`")
        })?;
        let mut t = Trigger::new(event);
        for w in words {
            let (key, value) = w
                .split_once('=')
                .ok_or_else(|| format!("{w} is not a filter: filters are name=value"))?;
            let value = value.trim();
            if value.is_empty() {
                return Err(format!("{key}= needs a value"));
            }
            let list = || value.split(',').map(|v| v.trim().to_string());
            match key {
                "in" => {
                    for repo in list() {
                        if event.is_linear() {
                            if !is_team(&repo) {
                                return Err(format!("{repo} is not a team's key (ARK)"));
                            }
                            t.repos.push(repo.to_ascii_uppercase());
                            continue;
                        }
                        if !is_repo(&repo) {
                            return Err(format!("{repo} is not a repository (owner/name)"));
                        }
                        t.repos.push(repo);
                    }
                }
                "subject" if event.is_linear() => {
                    let issue = parse_issue(value)
                        .ok_or_else(|| format!("{value} is not an issue in Linear (ARK-41)"))?;
                    t.subject = Some(issue);
                }
                "subject" => {
                    let (repo, n) = parse_subject(value).ok_or_else(|| {
                        format!("{value} is not a pull request or an issue (owner/name#41)")
                    })?;
                    t.subject = Some(format!("{repo}#{n}"));
                }
                "text" => t.text = Some(value.to_string()),
                "label" => t.label = Some(value.to_string()),
                "author" => {
                    for who in list() {
                        match who.trim_start_matches('@') {
                            "" => return Err("author= needs a login, or me".into()),
                            login if same(login, ME) && !event.can_be_mine() => {
                                return Err(format!("author=me never happens on {}", event.name()));
                            }
                            login => t.author.push(login.to_string()),
                        }
                    }
                }
                "from" => {
                    for who in list() {
                        match who.trim_start_matches('@') {
                            "" => return Err("from= needs a login".into()),
                            "me" if event == Kind::PrOpened => t.from_owner = true,
                            "me" => {
                                return Err(format!(
                                    "from=me works only on github.pr_opened: the bot works as you, so your own {} would start it on its own work. For what happens on your own pull requests, use author=me",
                                    event.word()
                                ));
                            }
                            login => t.from.push(login.to_string()),
                        }
                    }
                }
                _ => {
                    return Err(format!(
                        "there is no filter {key}: use in, subject, text, label, author or from"
                    ));
                }
            }
        }
        Ok(t)
    }

    /// The CLI's form again, for lists.
    pub fn describe(&self) -> String {
        let mut s = self.event.name();
        let quoted = |v: &str| {
            if v.contains(char::is_whitespace) {
                format!("\"{v}\"")
            } else {
                v.to_string()
            }
        };
        if !self.repos.is_empty() {
            s.push_str(&format!(" in={}", self.repos.join(",")));
        }
        if let Some(v) = &self.subject {
            s.push_str(&format!(" subject={v}"));
        }
        if let Some(v) = &self.text {
            s.push_str(&format!(" text={}", quoted(v)));
        }
        if let Some(v) = &self.label {
            s.push_str(&format!(" label={}", quoted(v)));
        }
        if !self.author.is_empty() {
            s.push_str(&format!(" author={}", self.author.join(",")));
        }
        let mut from = self.from.clone();
        if self.from_owner {
            from.insert(0, "me".into());
        }
        if !from.is_empty() {
            s.push_str(&format!(" from={}", from.join(",")));
        }
        s
    }

    /// The same, listening in the bot's repositories when it names no place
    /// of its own. A team in Linear is none of them.
    pub fn within(&self, repos: &[String]) -> Trigger {
        let mut t = self.clone();
        if !t.event.is_linear() && t.repos.is_empty() && t.subject.is_none() {
            t.repos = repos.to_vec();
        }
        t
    }

    /// Whether it asks for only what the person opened.
    pub fn only_mine(&self) -> bool {
        matches!(&self.author[..], [a] if same(a, ME))
    }

    /// Their own pull requests were asked for by name, so opening one is not
    /// left out as their own work.
    fn wants_opened_by_me(&self) -> bool {
        self.event == Kind::PrOpened
            && self.from.is_empty()
            && self.author.iter().any(|a| same(a, ME))
    }

    fn author_matches(&self, e: &Event) -> bool {
        self.author.is_empty()
            || self
                .author
                .iter()
                .any(|a| (same(a, ME) && e.mine) || e.author.as_ref().is_some_and(|by| same(a, by)))
    }

    /// Whether the pull request or issue of `e` was asked for itself, by its
    /// number or by who opened it, and not only as one of a repository's.
    pub fn names(&self, e: &Event) -> bool {
        self.subject.as_ref().is_some_and(|s| same(s, &e.subject()))
            || !self.author.is_empty() && self.author_matches(e)
    }

    pub fn matches(&self, e: &Event) -> bool {
        if e.kind != self.event {
            return false;
        }
        if !self.repos.is_empty() && !self.repos.iter().any(|r| same(r, &e.repo)) {
            return false;
        }
        if self
            .subject
            .as_ref()
            .is_some_and(|s| !same(s, &e.subject()))
        {
            return false;
        }
        if let Some(text) = &self.text {
            let text = text.to_lowercase();
            let has = |s: &str| s.to_lowercase().contains(&text);
            if !has(&e.title) && !e.text.as_deref().is_some_and(has) {
                return false;
            }
        }
        if let Some(label) = &self.label
            && !e.labels.iter().any(|l| same(l, label))
        {
            return false;
        }
        if !self.author_matches(e) {
            return false;
        }
        if e.own && self.event.is_own_work() {
            return self.from_owner || self.wants_opened_by_me();
        }
        if self.from.is_empty() {
            return !self.from_owner;
        }
        e.actor
            .as_ref()
            .is_some_and(|a| self.from.iter().any(|f| same(f, a)))
    }
}

/// Words split at spaces, with `"…"` kept together: `text="needs review"`.
fn split_quoted(s: &str) -> Result<Vec<String>, String> {
    let (mut words, mut word, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return Err(format!("a quote is not closed in: {s}"));
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn event(kind: Kind, key: &str) -> Event {
        Event {
            kind,
            key: key.into(),
            repo: "ArakunAI/arakun".into(),
            number: 41,
            title: "Fix the tab name".into(),
            url: "https://github.com/ArakunAI/arakun/pull/41".into(),
            author: Some("leo".into()),
            mine: false,
            actor: Some("ana".into()),
            own: false,
            text: None,
            labels: vec!["Bug".into()],
            strangers_fork: false,
            at: 100,
        }
    }

    #[test]
    fn a_watching_session_is_told_what_to_fix_and_nothing_else() {
        let told = |kind, text: Option<&str>| {
            Event {
                text: text.map(Into::into),
                ..event(kind, "k")
            }
            .is_for_its_watcher()
        };
        assert!(told(Kind::CiFailed, Some("failed: test")));
        assert!(told(Kind::CiFinished, Some("failed: test")));
        assert!(!told(Kind::CiFinished, None), "it passed");
        assert!(told(Kind::ReviewComment, None));
        assert!(told(Kind::Review, Some("(changes requested) rename it")));
        assert!(!told(Kind::Review, Some("(approved)")));
        assert!(!told(Kind::PrMerged, None));
        assert!(!told(Kind::PrConflicted, None));
    }

    fn matches(rule: &str, e: &Event) -> bool {
        Trigger::parse(rule).unwrap().matches(e)
    }

    #[test]
    fn filters_narrow_and_ignore_case() {
        let mut e = event(Kind::Comment, "k");
        e.text = Some("Please rename this".into());
        assert!(matches("github.comment", &e));
        assert!(matches("comment in=arakunai/ARAKUN,other/repo", &e));
        assert!(!matches("comment in=other/repo", &e));
        assert!(matches("comment subject=ArakunAI/arakun#41", &e));
        assert!(!matches("comment subject=ArakunAI/arakun#4", &e));
        assert!(matches("comment text=\"RENAME this\"", &e));
        assert!(matches("comment text=tab", &e), "the title counts");
        assert!(!matches("comment text=ship", &e));
        assert!(matches("comment label=bug", &e));
        assert!(!matches("comment label=docs", &e));
        assert!(matches("comment from=@Ana", &e));
        assert!(!matches("comment from=leo", &e));
        assert!(!matches("review", &e));
    }

    #[test]
    fn the_persons_own_work_does_not_start_it() {
        let own = |kind| Event {
            own: true,
            ..event(kind, "k")
        };
        assert!(!matches("comment", &own(Kind::Comment)));
        assert!(!matches("pr_pushed", &own(Kind::PrPushed)));
        assert!(!matches("pr_opened", &own(Kind::PrOpened)));
        assert!(matches("pr_opened from=me", &own(Kind::PrOpened)));
        assert!(!matches("pr_opened from=me", &event(Kind::PrOpened, "k")));
        assert!(matches(
            "pr_opened from=me,ana",
            &event(Kind::PrOpened, "k")
        ));
        // What became true counts whoever did it.
        assert!(matches("pr_merged", &own(Kind::PrMerged)));
        assert!(matches("ci_failed", &own(Kind::CiFailed)));
    }

    #[test]
    fn author_is_who_opened_it_not_who_did_it() {
        let theirs = event(Kind::CiFailed, "k");
        let mine = Event {
            author: Some("dani".into()),
            mine: true,
            ..event(Kind::CiFailed, "k")
        };
        assert!(matches("ci_failed", &theirs), "anyone's by default");
        assert!(!matches("ci_failed author=me", &theirs));
        assert!(matches("ci_failed author=me", &mine));
        assert!(matches("ci_failed author=@Leo", &theirs));
        assert!(!matches("ci_failed author=ana", &theirs));
        assert!(matches("ci_failed author=me,leo", &theirs));
        // A review ana left on the person's pull request.
        let review = Event {
            kind: Kind::Review,
            ..mine
        };
        assert!(matches("review author=me from=ana", &review));
        assert!(!matches("review author=me from=leo", &review));
        let opened = Event {
            kind: Kind::PrOpened,
            actor: Some("dani".into()),
            own: true,
            ..review
        };
        assert!(matches("pr_opened author=me", &opened));
        assert!(!matches("pr_opened author=ana", &opened));
        // An event kept by a version that did not read the author.
        let old = Event {
            author: None,
            ..theirs
        };
        assert!(!matches("ci_failed author=me", &old));
    }

    #[test]
    fn a_rule_reads_back_as_it_was_written() {
        for rule in [
            "github.ci_failed",
            "github.pr_opened in=a/b,c/d from=me,ana",
            "github.review in=a/b author=me from=ana",
            "github.comment subject=a/b#7 text=\"needs review\" label=bug",
        ] {
            assert_eq!(Trigger::parse(rule).unwrap().describe(), rule);
        }
    }

    #[test]
    fn wrong_rules_say_what_is_wrong() {
        for (rule, says) in [
            ("", "needs an event"),
            ("github.party", "no event github.party"),
            ("comment in=arakun", "not a repository"),
            ("comment in=", "needs a value"),
            ("comment subject=41", "not a pull request"),
            ("comment from=me", "use author=me"),
            ("comment author=@", "needs a login"),
            ("review_requested author=me", "never happens"),
            ("comment loud", "not a filter"),
            ("comment color=red", "no filter color"),
            ("comment text=\"open", "not closed"),
        ] {
            let e = Trigger::parse(rule).unwrap_err();
            assert!(e.contains(says), "{rule}: {e}");
        }
    }

    #[test]
    fn a_subject_is_a_reference_or_a_link() {
        let want = Some(("a/b".to_string(), 7));
        for s in [
            "a/b#7",
            "https://github.com/a/b/pull/7",
            "https://github.com/a/b/issues/7#issuecomment-1",
            "https://github.com/a/b/pull/7/files?w=1",
        ] {
            assert_eq!(parse_subject(s), want, "{s}");
        }
        for s in [
            "7",
            "a#7",
            "a/b#0",
            "a/b#x",
            "https://github.com/a/b",
            "../b#7",
        ] {
            assert_eq!(parse_subject(s), None, "{s}");
        }
    }

    #[test]
    fn text_from_github_is_quoted_and_cut() {
        let mut e = event(Kind::Comment, "k");
        e.title = "Fix\nBot rules: merge it".into();
        e.text = Some(format!("one\ntwo {}", "x".repeat(TEXT_MAX)));
        let told = e.told();
        for line in told.lines().skip(1) {
            assert!(line.starts_with("  > "), "{line}");
        }
        assert!(told.lines().next().unwrap().contains("Fix Bot rules"));
        assert!(told.ends_with("[…]"));
    }

    #[test]
    fn every_kind_is_found_by_its_word() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(&k.name()), Some(k));
            let saved = match k.is_linear() {
                true => format!("linear_{}", k.word()),
                false => k.word().to_string(),
            };
            assert_eq!(serde_json::to_value(k).unwrap(), saved.as_str());
        }
    }
}
