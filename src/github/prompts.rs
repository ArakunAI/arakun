//! The prompt that hands a GitHub notification to an agent session. It stays
//! English: an agent reads it, not the person (docs/adr/0003-localization.md).

use super::{Kind, Notification};

/// The thing in a sentence: "the pull request …".
fn noun(kind: Kind) -> &'static str {
    match kind {
        Kind::PullRequest => "pull request",
        Kind::Issue => "issue",
        Kind::Ci => "CI run",
        Kind::Release => "release",
        Kind::Commit => "commit",
        Kind::Discussion => "discussion",
        Kind::Other => "notification",
    }
}

/// The reason as the end of "It is in my inbox because …".
fn reason_sentence(reason: &str) -> String {
    match reason {
        "review_requested" => "my review was requested",
        "mention" => "I was mentioned",
        "team_mention" => "a team I am on was mentioned",
        "assign" => "it was assigned to me",
        "security_alert" => "GitHub found a security problem in the repository",
        "author" => "I opened it",
        "comment" => "I commented on it",
        "state_change" => "I changed its state",
        "subscribed" => "I watch the repository",
        "manual" => "I subscribed to it",
        "ci_activity" => "a workflow run I started finished",
        "approval_requested" => "a deployment waits for my approval",
        other => return format!("of the reason GitHub calls `{other}`"),
    }
    .to_string()
}

/// The prompt that hands a notification to an agent: read it, say what it
/// needs, and touch nothing on GitHub without asking.
pub fn ask_prompt(n: &Notification) -> String {
    let kind = n.kind();
    let url = n.web_url();
    let mut p = format!(
        "A GitHub notification needs a look: the {} \"{}\" in {}.\nIt is in my inbox because {}.\nURL: {url}\n\n",
        noun(kind),
        n.subject.title,
        n.repository.full_name,
        reason_sentence(&n.reason),
    );
    p.push_str("Read it with `gh` first: the description, the diff, the comments and the checks");
    match kind {
        Kind::PullRequest => p.push_str(&format!(
            " (`gh pr view {url} --comments`, `gh pr diff {url}`, `gh pr checks {url}`)"
        )),
        Kind::Issue => p.push_str(&format!(" (`gh issue view {url} --comments`)")),
        _ => p.push_str(&format!(
            " (`gh api` or `gh browse` with `-R {}`)",
            n.repository.full_name
        )),
    }
    p.push_str(
        ". Use the URL: this checkout may be another repository.\n\nThen tell me what it is about and what it needs from me.\n\nDon't post comments, approve, request changes, merge or close anything without asking me first.",
    );
    p
}
