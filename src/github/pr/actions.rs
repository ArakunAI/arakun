//! What the view can do on GitHub: comment, review, answer threads, merge, close.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::*;
use crate::github::Error;
use crate::t;

/// One call to `gh`: its arguments, and the text it reads from stdin. A body
/// always travels through stdin, never as an argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Approve,
    RequestChanges,
    Comment,
}

impl Verdict {
    /// As the `arakun github draft --verdict` value.
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Approve => "approve",
            Verdict::RequestChanges => "request-changes",
            Verdict::Comment => "comment",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Verdict::Approve, Verdict::RequestChanges, Verdict::Comment]
            .into_iter()
            .find(|v| v.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMethod {
    Squash,
    Merge,
    Rebase,
}

/// What every action answers when `ARAKUN_GITHUB=readonly`.
// l10n: a developer setting's answer; core gets it through `host` and it is matched by equality.
pub const READ_ONLY: &str = "GitHub is read-only here (ARAKUN_GITHUB=readonly): nothing was sent.";

/// Whether an action failed only because this Arakun must not write to GitHub.
pub fn refused_read_only(problem: &Error) -> bool {
    matches!(problem, Error::Other(text) if text == READ_ONLY)
}

pub(super) fn invalid(why: &str) -> Error {
    Error::Other(why.to_string())
}

pub(super) fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

pub(super) fn pulls_only(item: &ItemRef) -> Result<(), Error> {
    match item.kind {
        ItemKind::Pull => Ok(()),
        ItemKind::Issue => Err(invalid(&t!("pr-only-pull"))),
    }
}

fn with_body(body: &str) -> Result<Option<String>, Error> {
    if body.trim().is_empty() {
        Err(invalid(&t!("pr-write-first")))
    } else {
        Ok(Some(body.to_string()))
    }
}

fn comment_cmd(item: &ItemRef, body: &str) -> Result<Cmd, Error> {
    let stdin = with_body(body)?;
    let number = item.number.to_string();
    Ok(Cmd {
        args: strings(&[
            item.family(),
            "comment",
            &number,
            "-R",
            &item.repo,
            "--body-file",
            "-",
        ]),
        stdin,
    })
}

/// `head` is the commit the user (or the agent) read. An approval goes to
/// GitHub's review endpoint with that commit, so a push after the last look is
/// never approved unseen; without a full SHA nothing is approved.
fn review_cmd(item: &ItemRef, verdict: Verdict, body: &str, head: &str) -> Result<Cmd, Error> {
    pulls_only(item)?;
    let flag = match verdict {
        Verdict::Approve => return approve_cmd(item, body, head),
        Verdict::RequestChanges => "--request-changes",
        Verdict::Comment => "--comment",
    };
    let number = item.number.to_string();
    let mut args = strings(&["pr", "review", &number, "-R", &item.repo, flag]);
    let stdin = with_body(body)?;
    args.extend(strings(&["--body-file", "-"]));
    Ok(Cmd { args, stdin })
}

/// `gh pr review --approve` sends no commit, so it approves whatever the head
/// is when GitHub gets it. The REST call takes `commit_id`.
fn approve_cmd(item: &ItemRef, body: &str, head: &str) -> Result<Cmd, Error> {
    if !is_sha(head) {
        return Err(invalid(&t!("pr-approve-no-head")));
    }
    // An approval may come with no words.
    let stdin = (!body.trim().is_empty()).then(|| body.to_string());
    let mut args = review_api_args(item, "APPROVE", head, stdin.is_some());
    args.extend(strings(&["--jq", ".html_url"]));
    Ok(Cmd { args, stdin })
}

/// `gh api` posting a review on commit `sha`: the REST endpoint is the one
/// that takes a commit. `-F body=@-` takes the words from stdin, and as text
/// whatever they look like.
fn review_api_args(item: &ItemRef, event: &str, sha: &str, words: bool) -> Vec<String> {
    let path = format!("repos/{}/pulls/{}/reviews", item.repo, item.number);
    let mut args = strings(&[
        "api",
        "-X",
        "POST",
        &path,
        "-f",
        &format!("event={event}"),
        "-f",
        &format!("commit_id={sha}"),
    ]);
    if words {
        args.extend(strings(&["-F", "body=@-"]));
    }
    args
}

/// A review tied to one commit, through the REST API (`gh pr review` can't
/// name a commit): what was read is what gets approved, even if a push lands
/// while the review is sent.
fn review_at_cmd(item: &ItemRef, verdict: Verdict, body: &str, sha: &str) -> Result<Cmd, Error> {
    pulls_only(item)?;
    if !valid_repo(&item.repo) {
        return Err(invalid(&t!("pr-not-repo")));
    }
    if !(7..=64).contains(&sha.len()) || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid(&t!("pr-not-commit")));
    }
    let event = match verdict {
        Verdict::Approve => "APPROVE",
        Verdict::RequestChanges => "REQUEST_CHANGES",
        Verdict::Comment => "COMMENT",
    };
    let stdin = if verdict == Verdict::Approve && body.trim().is_empty() {
        None
    } else {
        with_body(body)?
    };
    let args = review_api_args(item, event, sha, stdin.is_some());
    Ok(Cmd { args, stdin })
}

fn reply_cmd(item: &ItemRef, comment_id: u64, body: &str) -> Result<Cmd, Error> {
    pulls_only(item)?;
    let stdin = with_body(body)?;
    let path = format!(
        "repos/{}/pulls/{}/comments/{comment_id}/replies",
        item.repo, item.number
    );
    // `-F body=@-` takes the field from stdin, and as text whatever it looks like.
    Ok(Cmd {
        args: strings(&[
            "api",
            "-X",
            "POST",
            &path,
            "-F",
            "body=@-",
            "--jq",
            ".html_url",
        ]),
        stdin,
    })
}

const UNRESOLVE_THREAD: &str =
    "mutation($id:ID!){unresolveReviewThread(input:{threadId:$id}){thread{id}}}";

/// Marks the thread `node` (`Thread::node`) resolved, or open again.
fn thread_cmd(node: &str, resolve: bool) -> Result<Cmd, Error> {
    // A node id is base64 and `_`: nothing else goes into the call.
    let ok = !node.is_empty()
        && node
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '=' | '+' | '/'));
    if !ok {
        return Err(invalid(&t!("pr-thread-unknown")));
    }
    let query = if resolve {
        RESOLVE_THREAD
    } else {
        UNRESOLVE_THREAD
    };
    Ok(Cmd {
        args: strings(&[
            "api",
            "graphql",
            "-f",
            &format!("query={query}"),
            "-f",
            &format!("id={node}"),
        ]),
        stdin: None,
    })
}

/// A comment on one line of the diff, not sent yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineComment {
    pub path: String,
    pub line: u32,
    /// On a line the change removed (GitHub's `LEFT` side).
    pub left: bool,
    pub body: String,
}

/// One review of commit `sha` that carries `comments`, each on its line.
fn line_review_cmd(item: &ItemRef, sha: &str, comments: &[LineComment]) -> Result<Cmd, Error> {
    if comments.is_empty() {
        return Err(invalid(&t!("pr-write-first")));
    }
    comment_review_cmd(item, sha, "", comments)
}

/// A comment review of commit `sha`: its text, and `comments` each on its
/// line. The body is JSON on stdin: the comments are a list, which `-f`
/// can't say.
fn comment_review_cmd(
    item: &ItemRef,
    sha: &str,
    text: &str,
    comments: &[LineComment],
) -> Result<Cmd, Error> {
    pulls_only(item)?;
    if !valid_repo(&item.repo) {
        return Err(invalid(&t!("pr-not-repo")));
    }
    if !is_sha(sha) {
        return Err(invalid(&t!("pr-lines-no-commit")));
    }
    let nothing = text.trim().is_empty() && comments.is_empty();
    if nothing || comments.iter().any(|c| c.body.trim().is_empty()) {
        return Err(invalid(&t!("pr-write-first")));
    }
    let list: Vec<Value> = comments
        .iter()
        .map(|c| {
            serde_json::json!({
                "path": c.path,
                "line": c.line,
                "side": if c.left { "LEFT" } else { "RIGHT" },
                "body": c.body,
            })
        })
        .collect();
    let mut body = serde_json::json!({"event": "COMMENT", "commit_id": sha, "comments": list});
    if !text.trim().is_empty() {
        body["body"] = text.into();
    }
    let path = format!("repos/{}/pulls/{}/reviews", item.repo, item.number);
    Ok(Cmd {
        args: strings(&[
            "api",
            "-X",
            "POST",
            &path,
            "--input",
            "-",
            "--jq",
            ".html_url",
        ]),
        stdin: Some(body.to_string()),
    })
}

/// A full commit SHA, as GitHub gives `headRefOid`.
pub(super) fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn ready_cmd(item: &ItemRef) -> Result<Cmd, Error> {
    pulls_only(item)?;
    Ok(Cmd {
        args: strings(&["pr", "ready", &item.number.to_string(), "-R", &item.repo]),
        stdin: None,
    })
}

/// Marks a draft pull request ready for review.
pub fn mark_ready(item: &ItemRef) -> Result<(), Error> {
    act(ready_cmd(item)).map(|_| ())
}

/// `head` is the commit the user saw: GitHub refuses the merge when the
/// branch moved since, so a late push is never merged unseen.
fn merge_cmd(item: &ItemRef, method: MergeMethod, head: &str) -> Result<Cmd, Error> {
    pulls_only(item)?;
    if !is_sha(head) {
        return Err(invalid(&t!("pr-merge-no-head")));
    }
    let flag = match method {
        MergeMethod::Squash => "--squash",
        MergeMethod::Merge => "--merge",
        MergeMethod::Rebase => "--rebase",
    };
    Ok(Cmd {
        args: strings(&[
            "pr",
            "merge",
            &item.number.to_string(),
            "-R",
            &item.repo,
            flag,
            "--match-head-commit",
            head,
        ]),
        stdin: None,
    })
}

/// A failed merge, said plainly when the branch moved after the user looked.
fn merge_problem(p: Error, head: &str) -> Error {
    match &p {
        Error::Other(text) if text.to_lowercase().contains("head branch was modified") => {
            Error::Other(t!("pr-merge-moved", commit = short_sha(head)).to_string())
        }
        _ => p,
    }
}

/// A failed `enqueuePullRequest`. GitHub does not document what it says when
/// `expectedHeadOid` is no longer the head, so any refusal that names the head
/// or an oid counts as a branch that moved.
fn queue_problem(p: Error, head: &str) -> Error {
    match &p {
        Error::Other(text)
            if ["head", "oid"]
                .iter()
                .any(|w| text.to_lowercase().contains(w)) =>
        {
            Error::Other(t!("pr-merge-moved", commit = short_sha(head)).to_string())
        }
        _ => merge_problem(p, head),
    }
}

#[allow(dead_code)] // Not offered in the view yet.
fn request_review_cmd(item: &ItemRef, logins: &[String]) -> Result<Cmd, Error> {
    pulls_only(item)?;
    // A person (`login`) or a team (`org/team`).
    let ok = |l: &String| {
        !l.is_empty()
            && l.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
    };
    if logins.is_empty() || !logins.iter().all(ok) {
        return Err(invalid(&t!("pr-name-reviewer")));
    }
    let number = item.number.to_string();
    Ok(Cmd {
        args: strings(&[
            "pr",
            "edit",
            &number,
            "-R",
            &item.repo,
            "--add-reviewer",
            &logins.join(","),
        ]),
        stdin: None,
    })
}

fn state_cmd(item: &ItemRef, verb: &str) -> Cmd {
    Cmd {
        args: strings(&[
            item.family(),
            verb,
            &item.number.to_string(),
            "-R",
            &item.repo,
        ]),
        stdin: None,
    }
}

/// Runs an action unless this Arakun is read-only, and returns what gh printed.
/// The refusal comes before anything else, so a read-only Arakun never starts gh.
pub(super) fn act_with(
    read_only: bool,
    cmd: Result<Cmd, Error>,
    run: impl FnOnce(&Cmd) -> Result<Vec<u8>, Error>,
) -> Result<String, Error> {
    if read_only {
        return Err(Error::Other(READ_ONLY.into()));
    }
    run(&cmd?).map(|out| String::from_utf8_lossy(&out).trim().to_string())
}

fn act(cmd: Result<Cmd, Error>) -> Result<String, Error> {
    act_with(crate::github::read_only(), cmd, |cmd| {
        gh_run(cmd, crate::platform::GIT_REMOTE)
    })
}

/// Comments on the conversation; returns the comment's address.
pub fn comment(item: &ItemRef, body: &str) -> Result<String, Error> {
    act(comment_cmd(item, body))
}

/// Sends a review. An approval may have an empty body, and is bound to
/// `head`, the commit that was read; the other verdicts ignore it.
pub fn review(item: &ItemRef, verdict: Verdict, body: &str, head: &str) -> Result<(), Error> {
    act(review_cmd(item, verdict, body, head)).map(|_| ())
}

/// Sends a review of commit `sha`. An approval may have an empty body.
pub fn review_at(item: &ItemRef, verdict: Verdict, body: &str, sha: &str) -> Result<(), Error> {
    act(review_at_cmd(item, verdict, body, sha)).map(|_| ())
}

/// Answers a thread on the diff (`Thread::id`); returns the answer's address.
pub fn reply(item: &ItemRef, comment_id: u64, body: &str) -> Result<String, Error> {
    act(reply_cmd(item, comment_id, body))
}

/// Resolves a thread on the diff, or opens it again.
pub fn set_thread_resolved(node: &str, resolve: bool) -> Result<(), Error> {
    act(thread_cmd(node, resolve)).map(|_| ())
}

/// Sends the comments written on lines of commit `sha` as one review.
pub fn review_lines(item: &ItemRef, sha: &str, comments: &[LineComment]) -> Result<(), Error> {
    act(line_review_cmd(item, sha, comments)).map(|_| ())
}

/// Posts a review as a comment, never as an approval or a request for
/// changes: what a person sends from Linear. `comments` go on their lines of
/// commit `sha`. GitHub refuses the whole review when one line is not in the
/// diff, so it then goes again as the text alone. Gives how many comments
/// went on their lines.
pub fn post_as_comment(
    item: &ItemRef,
    body: &str,
    sha: &str,
    comments: &[LineComment],
) -> Result<usize, Error> {
    if !comments.is_empty()
        && is_sha(sha)
        && act(comment_review_cmd(item, sha, body, comments)).is_ok()
    {
        return Ok(comments.len());
    }
    if is_sha(sha) {
        review_at(item, Verdict::Comment, body, sha).map(|_| 0)
    } else {
        review(item, Verdict::Comment, body, sha).map(|_| 0)
    }
}

/// Where a merge that GitHub accepted stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeOutcome {
    /// The pull request is in the base branch.
    Merged,
    /// The base branch asks for a merge queue: the pull request waits in it.
    Queued,
    /// The pull request joins the merge queue once its checks pass.
    QueuedWhenChecksPass,
    /// GitHub took the request, but its state could not be read after.
    Sent,
}

/// Reads the state of pull request `$number` and whether it is in the queue.
const MERGE_STATE: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){state,isInMergeQueue,autoMergeRequest{enabledAt}}}}";

/// Reads what decides how pull request `$number` merges: its node id, whether
/// its base uses a merge queue, and its place in a native GitHub stack. The
/// bottom entry says whether the stack's base uses a queue, whatever branch
/// this pull request is based on.
const MERGE_ROUTE: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){id,isMergeQueueEnabled,stackEntry{position,stack{baseRefName,size,entries(first:100){nodes{position,pullRequest{state,isMergeQueueEnabled}}}}}}}}";

/// Adds pull request `$id` to its base's merge queue, only while its head is `$head`.
const ENQUEUE: &str = "mutation($id:ID!,$head:GitObjectID!){enqueuePullRequest(input:{pullRequestId:$id,expectedHeadOid:$head}){mergeQueueEntry{position}}}";

/// A GraphQL query about pull request `item`, answered with `.data.repository.pullRequest`.
fn pull_query_cmd(item: &ItemRef, query: &str) -> Result<Cmd, Error> {
    pulls_only(item)?;
    let Some((owner, name)) = item.repo.split_once('/') else {
        return Err(invalid(&item.repo));
    };
    Ok(Cmd {
        args: strings(&[
            "api",
            "graphql",
            "-f",
            &format!("query={query}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
            "-F",
            &format!("number={}", item.number),
            "--jq",
            ".data.repository.pullRequest",
        ]),
        stdin: None,
    })
}

/// `gh pr merge` exits 0 when it merges, when it adds the pull request to
/// the merge queue and when it only sets it to join the queue later; the
/// pull request's state tells them apart. `gh pr view` has no
/// `isInMergeQueue`, so this asks GraphQL.
fn merge_state_cmd(item: &ItemRef) -> Result<Cmd, Error> {
    pull_query_cmd(item, MERGE_STATE)
}

/// `head` plays the part of `--match-head-commit`: GitHub refuses to queue
/// a pull request whose branch moved after the user looked.
fn enqueue_cmd(id: &str, head: &str) -> Result<Cmd, Error> {
    if !is_sha(head) {
        return Err(invalid(&t!("pr-merge-no-head")));
    }
    Ok(Cmd {
        args: strings(&[
            "api",
            "graphql",
            "-f",
            &format!("query={ENQUEUE}"),
            "-f",
            &format!("id={id}"),
            "-f",
            &format!("head={head}"),
        ]),
        stdin: None,
    })
}

/// Only a pull request GitHub calls merged is merged; one it cannot place
/// is only sent.
fn merge_outcome(state: &str) -> MergeOutcome {
    let Ok(pr) = serde_json::from_str::<Value>(state) else {
        return MergeOutcome::Sent;
    };
    match pr["state"].as_str() {
        Some("MERGED") => MergeOutcome::Merged,
        Some("OPEN") if pr["isInMergeQueue"] == Value::Bool(true) => MergeOutcome::Queued,
        Some("OPEN") if pr["autoMergeRequest"].is_object() => MergeOutcome::QueuedWhenChecksPass,
        _ => MergeOutcome::Sent,
    }
}

/// Where a pull request sits in a native GitHub stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackPlace {
    /// 1 is the pull request on the stack's base branch, 2 the one on top of it.
    pub position: u32,
    pub size: u32,
    /// The pull requests under this one still open, which GitHub merges or
    /// queues with it. Merged ones keep their place in the stack.
    pub below: u32,
    /// The branch the whole stack goes into.
    pub base: String,
}

/// What decides how a merge goes, read just before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeRoute {
    /// The pull request's node id, which the queue mutation takes.
    pub(crate) id: String,
    /// The branch it goes into uses a merge queue.
    pub queue: bool,
    pub stack: Option<StackPlace>,
}

impl MergeRoute {
    /// `gh pr merge` asks for auto-merge on a branch with a merge queue, and
    /// GitHub refuses auto-merge for a stacked pull request; the queue itself
    /// takes stacks, so those go in with `enqueuePullRequest`.
    pub fn enqueues(&self) -> bool {
        self.queue && self.stack.is_some() && !self.id.is_empty()
    }

    /// What the question before the merge told the user: whether it joins
    /// the queue, and the stack's base and pull requests below.
    fn as_asked(&self) -> (bool, Option<(&str, u32)>) {
        let stack = self.stack.as_ref().map(|s| (s.base.as_str(), s.below));
        (self.enqueues(), stack)
    }
}

fn merge_route(answer: &str) -> MergeRoute {
    let Ok(pr) = serde_json::from_str::<Value>(answer) else {
        return MergeRoute::default();
    };
    let num = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    let entry = &pr["stackEntry"];
    let entries = || {
        entry["stack"]["entries"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
    };
    let stack = match (num(&entry["position"]), num(&entry["stack"]["size"])) {
        (Some(position), Some(size)) if position >= 1 => Some(StackPlace {
            position,
            size,
            below: entries()
                .filter(|e| num(&e["position"]).is_some_and(|p| p < position))
                .filter(|e| e["pullRequest"]["state"] == "OPEN")
                .count()
                .try_into()
                .unwrap_or(u32::MAX),
            base: entry["stack"]["baseRefName"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        }),
        _ => None,
    };
    let bottom_queues = entries()
        .find(|e| num(&e["position"]) == Some(1))
        .is_some_and(|e| e["pullRequest"]["isMergeQueueEnabled"] == Value::Bool(true));
    MergeRoute {
        id: pr["id"].as_str().unwrap_or_default().to_string(),
        queue: pr["isMergeQueueEnabled"] == Value::Bool(true) || bottom_queues,
        stack,
    }
}

/// What a merge GitHub accepted did, and the stack it took along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merge {
    pub outcome: MergeOutcome,
    pub stack: Option<StackPlace>,
}

fn merge_with(
    read_only: bool,
    item: &ItemRef,
    method: MergeMethod,
    head: &str,
    asked: Option<&MergeRoute>,
    mut run: impl FnMut(&Cmd) -> Result<Vec<u8>, Error>,
) -> Result<Merge, Error> {
    if read_only {
        return Err(Error::Other(READ_ONLY.into()));
    }
    let merge = merge_cmd(item, method, head)?;
    let plain = MergeRoute::default();
    let route = match (read_route(item, &mut run), asked) {
        // Unread, and nothing else was asked: the merge goes the way it
        // always did, `gh pr merge`.
        (Err(_), None) => plain,
        (Err(_), Some(asked)) if asked.as_asked() == plain.as_asked() => plain,
        (Err(p), Some(_)) => return Err(p),
        (Ok(route), Some(asked)) if route.as_asked() != asked.as_asked() => {
            return Err(invalid(&t!("pr-merge-route-changed")));
        }
        (Ok(route), _) => route,
    };
    if route.enqueues() {
        act_with(false, enqueue_cmd(&route.id, head), &mut run)
            .map_err(|p| queue_problem(p, head))?;
    } else {
        act_with(false, Ok(merge), &mut run).map_err(|p| merge_problem(p, head))?;
    }
    // The merge is done or queued by now: a failed read is not a failed merge.
    let outcome = act_with(false, merge_state_cmd(item), &mut run)
        .map_or(MergeOutcome::Sent, |state| merge_outcome(&state));
    Ok(Merge {
        outcome,
        stack: route.stack,
    })
}

fn read_route(
    item: &ItemRef,
    run: impl FnOnce(&Cmd) -> Result<Vec<u8>, Error>,
) -> Result<MergeRoute, Error> {
    act_with(false, pull_query_cmd(item, MERGE_ROUTE), run).map(|answer| merge_route(&answer))
}

/// Merges only if the head is still `head`, the commit the user saw. Says
/// whether it merged or only joined the merge queue. A stacked pull request
/// on a branch with a merge queue joins the queue, with the ones below it.
/// `asked` is the route the user confirmed: a merge that would now go
/// another way (a stack or a queue that changed since) is refused.
pub fn merge(
    item: &ItemRef,
    method: MergeMethod,
    head: &str,
    asked: Option<&MergeRoute>,
) -> Result<Merge, Error> {
    merge_with(
        crate::github::read_only(),
        item,
        method,
        head,
        asked,
        |cmd| gh_run(cmd, crate::platform::GIT_REMOTE),
    )
}

/// How a merge of `item` would go: whether its branch uses a merge queue and
/// where it sits in a stack. For the question before the merge.
pub fn read_merge_route(item: &ItemRef) -> Result<MergeRoute, Error> {
    read_route(item, |cmd| gh_run(cmd, crate::platform::GIT_REMOTE))
}

/// Asks these people (`login`) or teams (`org/team`) for a review.
#[allow(dead_code)] // Not offered in the view yet.
pub fn request_review(item: &ItemRef, logins: &[String]) -> Result<(), Error> {
    act(request_review_cmd(item, logins)).map(|_| ())
}

pub fn close(item: &ItemRef) -> Result<(), Error> {
    act(Ok(state_cmd(item, "close"))).map(|_| ())
}

pub fn reopen(item: &ItemRef) -> Result<(), Error> {
    act(Ok(state_cmd(item, "reopen"))).map(|_| ())
}

/// The merge methods in a repository's settings, as `gh api repos/{repo}` gives them.
fn merge_methods(repo: &Value) -> Vec<MergeMethod> {
    [
        ("allow_squash_merge", MergeMethod::Squash),
        ("allow_merge_commit", MergeMethod::Merge),
        ("allow_rebase_merge", MergeMethod::Rebase),
    ]
    .into_iter()
    .filter(|(key, _)| repo.get(key).and_then(Value::as_bool).unwrap_or(false))
    .map(|(_, method)| method)
    .collect()
}

/// The ways this repository lets a pull request be merged. GitHub only says
/// so to people who can push; for everyone else the list is empty.
pub fn allowed_merge_methods(repo: &str) -> Result<Vec<MergeMethod>, Error> {
    if !valid_repo(repo) {
        return Err(invalid(&t!("pr-not-repo")));
    }
    let out = crate::github::gh_out(&["api", &format!("repos/{repo}")])?;
    Ok(merge_methods(
        &serde_json::from_slice(&out).map_err(unexpected)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::pr::fixtures::*;

    #[test]
    fn mark_ready_asks_gh_for_the_pull_request_only() {
        let cmd = ready_cmd(&item(ItemKind::Pull)).unwrap();
        assert_eq!(cmd.args.join(" "), "pr ready 41 -R ArakunAI/arakun");
        assert_eq!(cmd.stdin, None);
        assert!(ready_cmd(&item(ItemKind::Issue)).is_err());
    }

    #[test]
    fn actions_build_the_arguments_gh_expects() {
        let (pr, issue) = (item(ItemKind::Pull), item(ItemKind::Issue));
        let args = |cmd: Result<Cmd, Error>| cmd.unwrap().args.join(" ");
        let body = "Looks good; `$(rm -rf ~)` \"quotes\"\nand a second line";

        let cmd = comment_cmd(&pr, body).unwrap();
        assert_eq!(
            cmd.args.join(" "),
            "pr comment 41 -R ArakunAI/arakun --body-file -"
        );
        // The body is stdin, word for word, and in no argument.
        assert_eq!(cmd.stdin.as_deref(), Some(body));
        assert_eq!(
            args(comment_cmd(&issue, "hi")),
            "issue comment 41 -R ArakunAI/arakun --body-file -"
        );

        let cmd = review_cmd(&pr, Verdict::RequestChanges, body, "").unwrap();
        assert_eq!(
            cmd.args.join(" "),
            "pr review 41 -R ArakunAI/arakun --request-changes --body-file -"
        );
        assert_eq!(cmd.stdin.as_deref(), Some(body));
        assert_eq!(
            args(review_cmd(&pr, Verdict::Comment, "note", "")),
            "pr review 41 -R ArakunAI/arakun --comment --body-file -"
        );
        // An approval names the commit it is for.
        let cmd = review_cmd(&pr, Verdict::Approve, "LGTM", SHA).unwrap();
        assert_eq!(
            cmd.args.join(" "),
            format!(
                "api -X POST repos/ArakunAI/arakun/pulls/41/reviews -f event=APPROVE -f commit_id={SHA} -F body=@- --jq .html_url"
            )
        );
        assert_eq!(cmd.stdin.as_deref(), Some("LGTM"));
        let bare = review_cmd(&pr, Verdict::Approve, "  ", SHA).unwrap();
        assert_eq!(
            (bare.args.join(" "), bare.stdin),
            (
                format!(
                    "api -X POST repos/ArakunAI/arakun/pulls/41/reviews -f event=APPROVE -f commit_id={SHA} --jq .html_url"
                ),
                None
            )
        );
        // Without the commit that was read, or with something that isn't one, no approval.
        assert!(review_cmd(&pr, Verdict::Approve, "LGTM", "").is_err());
        assert!(review_cmd(&pr, Verdict::Approve, "LGTM", &SHA[..7]).is_err());
        assert!(review_cmd(&pr, Verdict::Approve, "LGTM", "-f event=COMMENT").is_err());

        let sha = "40a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3";
        let cmd = review_at_cmd(&pr, Verdict::RequestChanges, body, sha).unwrap();
        assert_eq!(
            cmd.args.join(" "),
            format!(
                "api -X POST repos/ArakunAI/arakun/pulls/41/reviews -f event=REQUEST_CHANGES -f commit_id={sha} -F body=@-"
            )
        );
        assert_eq!(cmd.stdin.as_deref(), Some(body));
        let bare = review_at_cmd(&pr, Verdict::Approve, "", sha).unwrap();
        assert_eq!(
            (bare.args.join(" "), bare.stdin),
            (
                format!(
                    "api -X POST repos/ArakunAI/arakun/pulls/41/reviews -f event=APPROVE -f commit_id={sha}"
                ),
                None
            )
        );
        // Only a commit goes into the field, and only a pull request is reviewed.
        assert!(review_at_cmd(&pr, Verdict::Approve, "", "main; rm").is_err());
        assert!(review_at_cmd(&pr, Verdict::Approve, "", "").is_err());
        assert!(review_at_cmd(&issue, Verdict::Approve, "", sha).is_err());
        assert!(review_at_cmd(&pr, Verdict::RequestChanges, " ", sha).is_err());

        let cmd = reply_cmd(&pr, 101, body).unwrap();
        assert_eq!(
            cmd.args.join(" "),
            "api -X POST repos/ArakunAI/arakun/pulls/41/comments/101/replies -F body=@- --jq .html_url"
        );
        assert_eq!(cmd.stdin.as_deref(), Some(body));

        assert_eq!(
            args(merge_cmd(&pr, MergeMethod::Squash, SHA)),
            format!("pr merge 41 -R ArakunAI/arakun --squash --match-head-commit {SHA}")
        );
        assert_eq!(
            args(merge_cmd(&pr, MergeMethod::Merge, SHA)),
            format!("pr merge 41 -R ArakunAI/arakun --merge --match-head-commit {SHA}")
        );
        assert_eq!(
            args(merge_cmd(&pr, MergeMethod::Rebase, SHA)),
            format!("pr merge 41 -R ArakunAI/arakun --rebase --match-head-commit {SHA}")
        );
        // Without the commit the user saw, or with something that isn't one, no merge.
        assert!(merge_cmd(&pr, MergeMethod::Squash, "").is_err());
        assert!(merge_cmd(&pr, MergeMethod::Squash, "--admin").is_err());
        assert!(merge_cmd(&pr, MergeMethod::Squash, &SHA[..7]).is_err());
        let moved = Error::Other(
            "GraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)"
                .into(),
        );
        assert!(
            merge_problem(moved, SHA)
                .text()
                .starts_with("New commits were pushed after 0123456")
        );
        let other = Error::Other("Pull request is not mergeable".into());
        assert_eq!(merge_problem(other.clone(), SHA), other);

        let who = ["ana".to_string(), "ArakunAI/core".to_string()];
        assert_eq!(
            args(request_review_cmd(&pr, &who)),
            "pr edit 41 -R ArakunAI/arakun --add-reviewer ana,ArakunAI/core"
        );

        assert_eq!(
            state_cmd(&pr, "close").args.join(" "),
            "pr close 41 -R ArakunAI/arakun"
        );
        assert_eq!(
            state_cmd(&issue, "reopen").args.join(" "),
            "issue reopen 41 -R ArakunAI/arakun"
        );
        assert_eq!(state_cmd(&issue, "close").stdin, None);

        // Refused before gh: nothing to say, nobody to ask, or not a pull request.
        assert!(comment_cmd(&pr, " \n").is_err());
        assert!(review_cmd(&pr, Verdict::RequestChanges, "", "").is_err());
        assert!(review_cmd(&pr, Verdict::Comment, "", "").is_err());
        assert!(reply_cmd(&pr, 101, "").is_err());
        assert!(request_review_cmd(&pr, &[]).is_err());
        assert!(request_review_cmd(&pr, &["--assignee x".to_string()]).is_err());
        assert!(review_cmd(&issue, Verdict::Approve, "", SHA).is_err());
        assert!(reply_cmd(&issue, 1, "x").is_err());
        assert!(merge_cmd(&issue, MergeMethod::Squash, SHA).is_err());
        assert!(request_review_cmd(&issue, &who).is_err());
    }

    #[test]
    fn threads_resolve_and_lines_take_one_review() {
        let pr = item(ItemKind::Pull);
        let cmd = thread_cmd("PRRT_kwDOabc-_1", true).unwrap();
        assert_eq!(cmd.args[..3], ["api", "graphql", "-f"]);
        assert!(cmd.args[3].contains("resolveReviewThread"), "{cmd:?}");
        assert_eq!(cmd.args[5], "id=PRRT_kwDOabc-_1");
        let open = thread_cmd("PRRT_1", false).unwrap();
        assert!(open.args[3].contains("unresolveReviewThread"), "{open:?}");
        // No id (GitHub didn't say), or one that isn't an id: nothing is sent.
        assert!(thread_cmd("", true).is_err());
        assert!(thread_cmd("PRRT_1 -f query=x", true).is_err());

        let line = |path: &str, line, left, body: &str| LineComment {
            path: path.into(),
            line,
            left,
            body: body.into(),
        };
        let body = "Why `$(rm -rf ~)`?\n\"quoted\"";
        let comments = [
            line("src/a.rs", 12, false, body),
            line("src/b.rs", 3, true, "gone"),
        ];
        let cmd = line_review_cmd(&pr, SHA, &comments).unwrap();
        assert_eq!(
            cmd.args.join(" "),
            "api -X POST repos/ArakunAI/arakun/pulls/41/reviews --input - --jq .html_url"
        );
        // The words travel as JSON on stdin, whatever they look like.
        let sent: Value = serde_json::from_str(cmd.stdin.as_deref().unwrap()).unwrap();
        assert_eq!(
            sent,
            serde_json::json!({"event": "COMMENT", "commit_id": SHA, "comments": [
                {"path": "src/a.rs", "line": 12, "side": "RIGHT", "body": body},
                {"path": "src/b.rs", "line": 3, "side": "LEFT", "body": "gone"},
            ]})
        );
        assert!(line_review_cmd(&pr, SHA, &[]).is_err());
        assert!(line_review_cmd(&pr, "abc", &comments).is_err());
        assert!(line_review_cmd(&pr, SHA, &[line("a", 1, false, " ")]).is_err());
        assert!(line_review_cmd(&item(ItemKind::Issue), SHA, &comments).is_err());
    }

    #[test]
    fn a_comment_review_carries_its_text_and_its_lines() {
        let pr = item(ItemKind::Pull);
        let on_line = LineComment {
            path: "src/a.rs".into(),
            line: 12,
            left: false,
            body: "Hold the lock less.".into(),
        };
        let cmd =
            comment_review_cmd(&pr, SHA, "Looks fine.", std::slice::from_ref(&on_line)).unwrap();
        let sent: Value = serde_json::from_str(cmd.stdin.as_deref().unwrap()).unwrap();
        assert_eq!(
            sent,
            serde_json::json!({"event": "COMMENT", "commit_id": SHA, "body": "Looks fine.",
                "comments": [{"path": "src/a.rs", "line": 12, "side": "RIGHT",
                "body": "Hold the lock less."}]})
        );
        // The text alone is a review too; nothing at all is not.
        assert!(comment_review_cmd(&pr, SHA, "Looks fine.", &[]).is_ok());
        assert!(comment_review_cmd(&pr, SHA, " ", &[]).is_err());
    }

    #[test]
    fn a_read_only_arakun_never_starts_gh() {
        let pr = item(ItemKind::Pull);
        let never = |_: &Cmd| -> Result<Vec<u8>, Error> { panic!("gh was started") };
        let cmds = [
            comment_cmd(&pr, "hi"),
            review_cmd(&pr, Verdict::Approve, "", SHA),
            reply_cmd(&pr, 1, "hi"),
            merge_cmd(&pr, MergeMethod::Squash, SHA),
            request_review_cmd(&pr, &["ana".to_string()]),
            Ok(state_cmd(&pr, "close")),
            Ok(state_cmd(&pr, "reopen")),
            rerun_cmd(&pr, 7),
            thread_cmd("PRRT_1", true),
            line_review_cmd(
                &pr,
                SHA,
                &[LineComment {
                    path: "a.rs".into(),
                    line: 1,
                    left: false,
                    body: "hi".into(),
                }],
            ),
            // Even one that would be refused anyway says it is read-only.
            comment_cmd(&pr, ""),
        ];
        for cmd in cmds {
            let refused = act_with(true, cmd, never).unwrap_err();
            assert!(refused_read_only(&refused), "{refused:?}");
            assert!(refused.text().contains("read-only"), "{refused:?}");
        }

        // Otherwise gh runs with the command, and its answer comes back trimmed.
        let ran = act_with(false, comment_cmd(&pr, "hi"), |cmd| {
            assert_eq!(
                (cmd.args[1].as_str(), cmd.stdin.as_deref()),
                ("comment", Some("hi"))
            );
            Ok(b"https://github.com/ArakunAI/arakun/pull/41#issuecomment-9\n".to_vec())
        });
        assert_eq!(
            ran.as_deref(),
            Ok("https://github.com/ArakunAI/arakun/pull/41#issuecomment-9")
        );
        // A command that can't be built never reaches gh either.
        assert!(!refused_read_only(
            &act_with(false, comment_cmd(&pr, ""), never).unwrap_err()
        ));
        assert!(!refused_read_only(&crate::github::gh_failed(
            b"gh auth login",
            1
        )));
    }

    /// What `gh` was asked, by kind: the route read, the merge, the queue
    /// mutation, the state read.
    fn call(cmd: &Cmd) -> &'static str {
        let query = cmd.args.get(3).map(String::as_str).unwrap_or_default();
        match cmd.args[1].as_str() {
            "merge" => "merge",
            _ if query.contains("enqueuePullRequest") => "enqueue",
            _ if query.contains("stackEntry") => "route",
            _ => "state",
        }
    }

    /// Runs a merge against a gh whose route read answers `route` (or fails)
    /// and whose state read answers `state` (or fails).
    fn merge_on(
        route: Result<&str, ()>,
        state: Result<&str, ()>,
    ) -> (Result<Merge, Error>, Vec<&'static str>) {
        let mut seen = Vec::new();
        let out = merge_with(
            false,
            &item(ItemKind::Pull),
            MergeMethod::Squash,
            SHA,
            None,
            |cmd| {
                let kind = call(cmd);
                seen.push(kind);
                let answer = match kind {
                    "merge" | "enqueue" => Ok(""),
                    "route" => route,
                    _ => state,
                };
                answer
                    .map(|a| format!("{a}\n").into_bytes())
                    .map_err(|()| Error::Other("offline".into()))
            },
        );
        (out, seen)
    }

    /// A pull request alone, on a branch with no merge queue.
    const PLAIN: &str = r#"{"id":"PR_41","isMergeQueueEnabled":false,"stackEntry":null}"#;

    /// Pull request 41 third in a stack of three on `main`, which has a merge queue.
    const STACKED: &str = r#"{"id":"PR_41","isMergeQueueEnabled":false,"stackEntry":{"position":3,"stack":{"baseRefName":"main","size":3,"entries":{"nodes":[
        {"position":1,"pullRequest":{"state":"OPEN","isMergeQueueEnabled":true}},
        {"position":2,"pullRequest":{"state":"OPEN","isMergeQueueEnabled":false}},
        {"position":3,"pullRequest":{"state":"OPEN","isMergeQueueEnabled":false}}]}}}}"#;

    const IN_QUEUE: &str = r#"{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":null}"#;

    fn merge_when(state: Result<&str, ()>) -> (Result<MergeOutcome, Error>, Vec<&'static str>) {
        let (out, seen) = merge_on(Ok(PLAIN), state);
        (out.map(|m| m.outcome), seen)
    }

    #[test]
    fn a_merge_that_only_joined_the_queue_says_so() {
        // gh exits 0 in every case; only the state after tells them apart.
        let (merged, seen) = merge_when(Ok(
            r#"{"state":"MERGED","isInMergeQueue":false,"autoMergeRequest":null}"#,
        ));
        assert_eq!(merged, Ok(MergeOutcome::Merged));
        assert_eq!(seen, ["route", "merge", "state"]);
        assert_eq!(
            merge_when(Ok(r#"{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-18T01:00:00Z"}}"#)).0,
            Ok(MergeOutcome::Queued)
        );
        // Checks still running: GitHub only set it to join the queue.
        assert_eq!(
            merge_when(Ok(r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-18T01:00:00Z"}}"#)).0,
            Ok(MergeOutcome::QueuedWhenChecksPass)
        );
        // A state it cannot place, or none, is never called merged.
        for state in [
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null}"#,
            r#"{"state":"CLOSED","isInMergeQueue":false,"autoMergeRequest":null}"#,
            "null",
            "not json",
        ] {
            assert_eq!(merge_when(Ok(state)).0, Ok(MergeOutcome::Sent), "{state}");
        }
        assert_eq!(merge_when(Err(())).0, Ok(MergeOutcome::Sent));
    }

    #[test]
    fn a_stacked_pull_request_joins_the_merge_queue_without_auto_merge() {
        let (merged, seen) = merge_on(Ok(STACKED), Ok(IN_QUEUE));
        assert_eq!(seen, ["route", "enqueue", "state"]);
        let merged = merged.unwrap();
        assert_eq!(merged.outcome, MergeOutcome::Queued);
        let stack = merged.stack.unwrap();
        assert_eq!((stack.position, stack.size, stack.below), (3, 3, 2));
        assert_eq!(stack.base, "main");
    }

    #[test]
    fn a_merge_without_a_stack_or_a_queue_keeps_gh_pr_merge() {
        // A stack on a branch with no queue: GitHub merges it with `gh pr merge`.
        let no_queue = STACKED.replace("true", "false");
        // A pull request alone on a queue branch: gh's auto-merge works there.
        let alone = PLAIN.replace("false", "true");
        for route in [
            Ok(PLAIN),
            Ok(no_queue.as_str()),
            Ok(alone.as_str()),
            Ok("null"),
            Err(()),
        ] {
            let (merged, seen) = merge_on(route, Ok(IN_QUEUE));
            assert_eq!(seen, ["route", "merge", "state"], "{route:?}");
            assert_eq!(merged.unwrap().outcome, MergeOutcome::Queued);
        }
    }

    #[test]
    fn the_queue_mutation_is_bound_to_the_commit_seen() {
        let cmd = enqueue_cmd("PR_41", SHA).unwrap();
        assert_eq!(cmd.args[..2], ["api", "graphql"]);
        assert!(cmd.args[3].contains("enqueuePullRequest"));
        assert!(cmd.args[3].contains("expectedHeadOid:$head"));
        assert_eq!(cmd.args[5], "id=PR_41");
        assert_eq!(cmd.args[7], format!("head={SHA}"));
        assert_eq!(cmd.stdin, None);
        assert!(enqueue_cmd("PR_41", "").is_err());
        assert!(enqueue_cmd("PR_41", &SHA[..7]).is_err());
    }

    #[test]
    fn the_route_reads_the_stack_and_its_queue() {
        let route = merge_route(STACKED);
        assert!(route.queue && route.enqueues());
        assert_eq!(
            route.stack,
            Some(StackPlace {
                position: 3,
                size: 3,
                below: 2,
                base: "main".into()
            })
        );
        let plain = merge_route(PLAIN);
        assert!(!plain.queue && plain.stack.is_none() && !plain.enqueues());
        // The bottom of the stack decides; an entry above it does not.
        let top_only = STACKED.replacen("true", "false", 1).replace(
            r#"{"position":3,"pullRequest":{"state":"OPEN","isMergeQueueEnabled":false}}"#,
            r#"{"position":3,"pullRequest":{"state":"OPEN","isMergeQueueEnabled":true}}"#,
        );
        assert!(!merge_route(&top_only).queue);
        for answer in ["null", "", "not json", r#"{"stackEntry":{"position":0}}"#] {
            assert_eq!(merge_route(answer), MergeRoute::default(), "{answer}");
        }
        assert!(pull_query_cmd(&item(ItemKind::Issue), MERGE_ROUTE).is_err());
    }

    #[test]
    fn a_queue_refusal_about_the_head_says_the_branch_moved() {
        let moved = Error::Other(t!("pr-merge-moved", commit = short_sha(SHA)).to_string());
        for text in [
            "GraphQL: Expected head oid does not match (enqueuePullRequest)",
            "GraphQL: Head branch was modified. Review and try the merge again. (enqueuePullRequest)",
            "GraphQL: expectedHeadOid is stale",
        ] {
            assert_eq!(
                queue_problem(Error::Other(text.into()), SHA),
                moved,
                "{text}"
            );
        }
        let other = Error::Other(
            "GraphQL: Required status check \"test\" is expected. (enqueuePullRequest)".into(),
        );
        assert_eq!(queue_problem(other.clone(), SHA), other);
        // Through the merge: the queue mutation refused, nothing more is read.
        let mut seen = Vec::new();
        let refused = merge_with(
            false,
            &item(ItemKind::Pull),
            MergeMethod::Squash,
            SHA,
            None,
            |cmd| {
                seen.push(call(cmd));
                match call(cmd) {
                    "route" => Ok(STACKED.as_bytes().to_vec()),
                    _ => Err(Error::Other(
                        "GraphQL: Expected head oid does not match".into(),
                    )),
                }
            },
        );
        assert_eq!(refused, Err(moved));
        assert_eq!(seen, ["route", "enqueue"]);
    }

    #[test]
    fn a_merge_goes_only_the_way_it_was_asked() {
        let pr = item(ItemKind::Pull);
        let run = |route: &'static str| {
            move |cmd: &Cmd| match call(cmd) {
                "route" => Ok(route.as_bytes().to_vec()),
                "state" => Ok(IN_QUEUE.as_bytes().to_vec()),
                _ => Ok(Vec::new()),
            }
        };
        let asked = merge_route(STACKED);
        let same = merge_with(
            false,
            &pr,
            MergeMethod::Squash,
            SHA,
            Some(&asked),
            run(STACKED),
        );
        assert_eq!(same.unwrap().outcome, MergeOutcome::Queued);
        // Asked as a stack in the queue; the queue went away since.
        let changed = merge_with(
            false,
            &pr,
            MergeMethod::Squash,
            SHA,
            Some(&asked),
            run(PLAIN),
        );
        assert_eq!(
            changed,
            Err(Error::Other(t!("pr-merge-route-changed").to_string()))
        );
        // One more pull request below than the user was told.
        let fewer = MergeRoute {
            stack: asked.stack.clone().map(|s| StackPlace { below: 1, ..s }),
            ..asked.clone()
        };
        assert!(
            merge_with(
                false,
                &pr,
                MergeMethod::Squash,
                SHA,
                Some(&fewer),
                run(STACKED)
            )
            .is_err()
        );
        // Asked plain because the read failed then too (a GitHub with no
        // stacks): gh pr merge, as before.
        let mut seen = Vec::new();
        let plain = merge_with(
            false,
            &pr,
            MergeMethod::Squash,
            SHA,
            Some(&MergeRoute::default()),
            |cmd| {
                seen.push(call(cmd));
                match call(cmd) {
                    "route" => Err(Error::Other(
                        "Field 'stackEntry' doesn't exist on type 'PullRequest'".into(),
                    )),
                    "state" => Ok(IN_QUEUE.as_bytes().to_vec()),
                    _ => Ok(Vec::new()),
                }
            },
        );
        assert_eq!(plain.unwrap().outcome, MergeOutcome::Queued);
        assert_eq!(seen, ["route", "merge", "state"]);
        // Asked as a stack in the queue, but the fresh read failed: nothing is sent.
        let mut seen = Vec::new();
        let unread = merge_with(false, &pr, MergeMethod::Squash, SHA, Some(&asked), |cmd| {
            seen.push(call(cmd));
            Err(Error::Other("offline".into()))
        });
        assert_eq!(unread, Err(Error::Other("offline".into())));
        assert_eq!(seen, ["route"]);
    }

    #[test]
    fn a_merged_pull_request_below_is_not_counted() {
        // #2974 at position 2 once #2967 under it was merged.
        let route = merge_route(
            r#"{"id":"PR_2974","isMergeQueueEnabled":true,"stackEntry":{"position":2,"stack":{"baseRefName":"main","size":2,"entries":{"nodes":[
                {"position":1,"pullRequest":{"state":"MERGED","isMergeQueueEnabled":true}},
                {"position":2,"pullRequest":{"state":"OPEN","isMergeQueueEnabled":true}}]}}}}"#,
        );
        let stack = route.stack.unwrap();
        assert_eq!((stack.position, stack.below), (2, 0));
        let middle_merged = STACKED.replacen(
            r#"{"position":2,"pullRequest":{"state":"OPEN""#,
            r#"{"position":2,"pullRequest":{"state":"MERGED""#,
            1,
        );
        assert_eq!(merge_route(&middle_merged).stack.unwrap().below, 1);
    }

    #[test]
    fn a_refused_merge_reads_no_state() {
        let pr = item(ItemKind::Pull);
        let mut seen = Vec::new();
        let refused = merge_with(false, &pr, MergeMethod::Squash, SHA, None, |cmd| {
            seen.push(call(cmd));
            match call(cmd) {
                "route" => Ok(PLAIN.as_bytes().to_vec()),
                _ => Err(Error::Other("Pull request is not mergeable".into())),
            }
        });
        assert_eq!(
            refused,
            Err(Error::Other("Pull request is not mergeable".into()))
        );
        assert_eq!(seen, ["route", "merge"]);
        let read_only = merge_with(true, &pr, MergeMethod::Squash, SHA, None, |_| {
            unreachable!("a read-only Arakun never starts gh")
        });
        assert!(refused_read_only(&read_only.unwrap_err()));
        // Without the commit the user saw, nothing is read or sent.
        let no_head = merge_with(false, &pr, MergeMethod::Squash, "", None, |_| {
            unreachable!("no head, no gh")
        });
        assert!(no_head.is_err());
    }

    #[test]
    fn the_merge_state_is_read_for_pull_requests_only() {
        let cmd = merge_state_cmd(&item(ItemKind::Pull)).unwrap();
        assert_eq!(cmd.args[..2], ["api", "graphql"]);
        assert_eq!(
            cmd.args[4..].join(" "),
            "-f owner=ArakunAI -f name=arakun -F number=41 --jq .data.repository.pullRequest"
        );
        assert!(cmd.args[3].contains("isInMergeQueue"));
        assert!(merge_state_cmd(&item(ItemKind::Issue)).is_err());
    }

    #[test]
    fn merge_methods_follow_the_repository() {
        let repo = serde_json::json!({"allow_squash_merge": true, "allow_merge_commit": false, "allow_rebase_merge": true});
        assert_eq!(
            merge_methods(&repo),
            [MergeMethod::Squash, MergeMethod::Rebase]
        );
        // Without push rights GitHub leaves the settings out.
        assert_eq!(merge_methods(&serde_json::json!({"full_name": "o/r"})), []);
        assert!(allowed_merge_methods("../user").is_err());
    }
}
