//! What a bot or its worker tried to do and Arakun held until the person says
//! yes: the exact push or command, kept in the item that asks for it. On a
//! yes Arakun does that and nothing else, so what was read is what happens.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::autonomy::Act;
use super::service::Account;
use crate::t;

/// The longest detail kept: enough for a comment or a pull request's text.
pub(super) const DETAIL_MAX: usize = 20_000;
/// The commits listed under a push.
const COMMITS_SHOWN: usize = 10;
/// How long one may take once approved.
const LIMIT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub acts: Vec<Act>,
    pub what: What,
    /// What the person needs to decide: the commits, or the words to post.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The pull requests a push goes to, as `owner/repo#41`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pulls: Vec<String>,
    /// The Arakun session that tried it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The bot of a group that tried it, by name: its leader's queue asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    pub todo: Todo,
}

/// What it is, for the question.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum What {
    Push {
        branch: String,
        commits: u32,
        /// GitHub does not have the branch yet.
        new: bool,
    },
    /// Replaces what GitHub has on the branch.
    ForcePush {
        branch: String,
    },
    PushDefault {
        branch: String,
        commits: u32,
    },
    /// Several at once, a tag, or another ref.
    PushRefs {
        refs: String,
    },
    DeleteBranch {
        branch: String,
    },
    Merge {
        pull: String,
    },
    Approve {
        pull: String,
    },
    Review {
        pull: String,
    },
    Comment {
        on: String,
    },
    OpenPull {
        title: String,
    },
    OpenIssue {
        title: String,
    },
    Command {
        line: String,
    },
    /// A tool of a service, by the name people know the service by.
    Tool {
        service: String,
        tool: String,
        /// The service says it may delete or overwrite.
        #[serde(default)]
        deletes: bool,
    },
}

/// What Arakun does on a yes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Todo {
    Push {
        /// The repository's own folder, which outlives a worker's worktree.
        git_dir: PathBuf,
        remote: String,
        url: String,
        refs: Vec<Ref>,
        #[serde(default)]
        atomic: bool,
    },
    Run {
        program: Program,
        args: Vec<String>,
        cwd: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stdin: Option<String>,
    },
    /// One call of a service's tool (`remote.rs`, `mcp.rs`).
    Tool {
        service: String,
        account: Account,
        tool: String,
        args: serde_json::Value,
        /// When the person signed in to it, for one of Arakun's: after another
        /// sign-in it may be another account.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signed_in: Option<u64>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Program {
    Gh,
    Arakun,
}

/// One ref of a push, by commit: a branch that moves on after the question
/// does not change what the person said yes to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ref {
    /// None deletes it.
    pub from: Option<String>,
    pub to: String,
    /// What GitHub had when it was asked; None: nothing.
    pub old: Option<String>,
    #[serde(default)]
    pub force: bool,
}

impl Ref {
    pub fn branch(&self) -> Option<&str> {
        self.to.strip_prefix("refs/heads/")
    }

    fn spec(&self) -> String {
        format!("{}:{}", self.from.as_deref().unwrap_or(""), self.to)
    }
}

/// A command as it would be typed.
pub fn line(program: &str, args: &[String]) -> String {
    let quoted = |a: &String| {
        let plain = |c: char| c.is_alphanumeric() || "-_./:=@#,+{}[]".contains(c);
        if !a.is_empty() && a.chars().all(plain) {
            a.clone()
        } else {
            format!("'{}'", a.replace('\'', "'\\''"))
        }
    };
    std::iter::once(program.to_string())
        .chain(args.iter().map(quoted))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Held {
    pub fn new(acts: Vec<Act>, what: What, todo: Todo) -> Held {
        Held {
            acts,
            what,
            detail: String::new(),
            pulls: Vec::new(),
            session: None,
            member: None,
            todo,
        }
    }

    /// The question the person reads.
    pub fn text(&self) -> String {
        let what = self.asks();
        match &self.member {
            Some(bot) => t!("bots-held-member", bot = bot.as_str(), what = what).to_string(),
            None => what,
        }
    }

    /// What it asks for, without who.
    pub fn asks(&self) -> String {
        let named = |s: &str| match s {
            "" => t!("bots-held-this-pull").to_string(),
            s => s.to_string(),
        };
        match &self.what {
            What::Push {
                branch,
                commits: _,
                new: true,
            } => t!("bots-held-push-new", branch = branch.as_str()),
            What::Push {
                branch, commits, ..
            } => t!("bots-held-push", count = *commits, branch = branch.as_str()),
            What::ForcePush { branch } => t!("bots-held-force", branch = branch.as_str()),
            What::PushDefault { branch, commits } => t!(
                "bots-held-push-default",
                count = *commits,
                branch = branch.as_str()
            ),
            What::PushRefs { refs } => t!("bots-held-push-refs", refs = refs.as_str()),
            What::DeleteBranch { branch } => t!("bots-held-delete", branch = branch.as_str()),
            What::Merge { pull } => t!("bots-held-merge", pull = named(pull)),
            What::Approve { pull } => t!("bots-held-approve", pull = named(pull)),
            What::Review { pull } => t!("bots-held-review", pull = named(pull)),
            What::Comment { on } => t!("bots-held-comment", on = named(on)),
            What::OpenPull { title } => t!("bots-held-open-pull", title = title.as_str()),
            What::OpenIssue { title } => t!("bots-held-open-issue", title = title.as_str()),
            What::Command { line } => {
                let short: String = line.chars().take(120).collect();
                t!("bots-held-run", line = short)
            }
            What::Tool { service, tool, .. } => t!(
                "bots-held-tool",
                tool = tool.as_str(),
                service = service.as_str()
            ),
        }
        .to_string()
    }

    /// The pull requests it is about, as `owner/repo#41`, or `#41` when the
    /// command named no repository.
    pub fn about(&self) -> Vec<&str> {
        let named = match &self.what {
            What::Merge { pull } | What::Approve { pull } | What::Review { pull } => Some(pull),
            What::Comment { on } => Some(on),
            _ => None,
        };
        named
            .filter(|n| n.contains('#'))
            .into_iter()
            .chain(&self.pulls)
            .map(String::as_str)
            .collect()
    }

    /// What the button that says yes reads.
    pub fn yes(&self) -> String {
        match &self.what {
            What::Push { .. }
            | What::ForcePush { .. }
            | What::PushDefault { .. }
            | What::PushRefs { .. } => t!("bots-held-yes-push"),
            What::DeleteBranch { .. } => t!("bots-held-yes-delete"),
            What::Merge { .. } => t!("bots-held-yes-merge"),
            What::Approve { .. } => t!("bots-held-yes-approve"),
            What::Review { .. } | What::Comment { .. } => t!("bots-held-yes-post"),
            What::OpenPull { .. } | What::OpenIssue { .. } => t!("bots-held-yes-open"),
            What::Command { .. } | What::Tool { .. } => t!("bots-held-yes-run"),
        }
        .to_string()
    }

    /// The exact command, shown under the question; a push says its commits
    /// instead.
    pub fn command(&self) -> Option<String> {
        match &self.todo {
            Todo::Push { .. } | Todo::Tool { .. } => None,
            Todo::Run { program, args, .. } => Some(line(
                match program {
                    Program::Gh => "gh",
                    Program::Arakun => "arakun",
                },
                args,
            )),
        }
    }

    pub fn with_detail(mut self, detail: &str) -> Held {
        let detail = detail.trim();
        self.detail = detail.chars().take(DETAIL_MAX).collect();
        if detail.chars().count() > DETAIL_MAX {
            self.detail.push('…');
        }
        self
    }

    /// Whether `other` asks for the same thing again: the same command, or a
    /// push to the same place, which then replaces this one.
    pub fn is_again(&self, other: &Held) -> bool {
        match (&self.todo, &other.todo) {
            (
                Todo::Push { url, refs, .. },
                Todo::Push {
                    url: u2, refs: r2, ..
                },
            ) => {
                let to = |r: &[Ref]| r.iter().map(|r| r.to.clone()).collect::<Vec<_>>();
                url == u2 && to(refs) == to(r2)
            }
            (Todo::Run { .. }, Todo::Run { .. }) => self.todo == other.todo,
            (
                Todo::Tool {
                    service,
                    account,
                    tool,
                    args,
                    ..
                },
                Todo::Tool {
                    service: s2,
                    account: a2,
                    tool: t2,
                    args: args2,
                    ..
                },
            ) => (service, account, tool, args) == (s2, a2, t2, args2),
            _ => false,
        }
    }

    /// Does it, after the person's yes: what it printed, or why it failed.
    /// Blocking.
    pub fn run(&self) -> Result<String, String> {
        match &self.todo {
            Todo::Push {
                git_dir,
                remote,
                url,
                refs,
                atomic,
            } => {
                let out = push(git_dir, url, refs, *atomic).map_err(|e| e.to_string())?;
                if !out.status.success() {
                    return Err(why(&out));
                }
                track(git_dir, remote, url, refs);
                Ok(said(&out))
            }
            Todo::Run {
                program,
                args,
                cwd,
                stdin,
            } => {
                let path = match program {
                    Program::Gh => crate::agent::which("gh")
                        .ok_or_else(|| t!("bots-held-no-gh").to_string())?,
                    Program::Arakun => std::env::current_exe().map_err(|e| e.to_string())?,
                };
                let mut cmd = crate::platform::command(path);
                cmd.args(args)
                    .env("PATH", crate::agent::child_path_env())
                    .env("GH_PROMPT_DISABLED", "1")
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .env_remove(super::gate::HELD_VAR);
                // A worker's folder may be gone by now; `-R` still works.
                if cwd.is_dir() {
                    cmd.current_dir(cwd);
                }
                let input = stdin.as_ref().map(String::as_bytes);
                let out = crate::platform::output_within(&mut cmd, input, LIMIT)
                    .map_err(|e| e.to_string())?;
                match out.status.success() {
                    true => Ok(said(&out)),
                    false => Err(why(&out)),
                }
            }
            Todo::Tool {
                service,
                account,
                tool,
                args,
                signed_in,
            } => match account {
                Account::Arakun => {
                    let root = super::store::root();
                    let said = super::remote::call(&root, service, *signed_in, tool, args)?;
                    super::mcp::read_answer(&said)
                }
                _ => super::mcp::call(service, *account, tool, args),
            },
        }
    }
}

/// Why a command failed: what it said, or how it ended when it said nothing.
fn why(out: &std::process::Output) -> String {
    match said(out) {
        s if s.is_empty() => t!("bots-held-silent", how = out.status.to_string()).to_string(),
        s => s,
    }
}

/// What a command printed, the end of it when it is long.
fn said(out: &std::process::Output) -> String {
    let both = [&out.stdout, &out.stderr].map(|b| String::from_utf8_lossy(b).trim().to_string());
    let text = both
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let skip = text.chars().count().saturating_sub(1500);
    text.chars().skip(skip).collect()
}

/// `git` on the repository in `git_dir`, without what holds a bot's pushes.
pub(super) fn git(git_dir: &Path) -> Command {
    let mut cmd = crate::platform::command("git");
    // Git sets these for its helper; a repository named by --git-dir must
    // not take another's index or work tree from them.
    for v in [
        "GIT_CONFIG_PARAMETERS",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
    ] {
        cmd.env_remove(v);
    }
    cmd.arg("--git-dir").arg(git_dir);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

/// The output of `git <args>` when it worked.
pub(super) fn git_says(git_dir: &Path, args: &[&str]) -> Option<String> {
    let out =
        crate::platform::output_within(git(git_dir).args(args), None, Duration::from_secs(60))
            .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Pushes `refs` to `url` as they were read: what replaces or deletes does so
/// only while GitHub still has what it had then.
pub(super) fn push(
    git_dir: &Path,
    url: &str,
    refs: &[Ref],
    atomic: bool,
) -> std::io::Result<std::process::Output> {
    let mut cmd = git(git_dir);
    // The hooks ran when the agent pushed: this is the same push going on.
    cmd.args(["push", "--porcelain", "--no-verify"]);
    if atomic {
        cmd.arg("--atomic");
    }
    for r in refs.iter().filter(|r| r.force || r.from.is_none()) {
        cmd.arg(format!(
            "--force-with-lease={}:{}",
            r.to,
            r.old.as_deref().unwrap_or("")
        ));
    }
    cmd.arg(url).args(refs.iter().map(Ref::spec));
    crate::platform::output_within(&mut cmd, None, LIMIT)
}

/// Notes the pushed branches as the remote's, as a push by its name does.
fn track(git_dir: &Path, remote: &str, url: &str, refs: &[Ref]) {
    if remote == url {
        return;
    }
    for r in refs {
        let (Some(branch), Some(from)) = (r.branch(), &r.from) else {
            continue;
        };
        let to = format!("refs/remotes/{remote}/{branch}");
        let _ = git_says(git_dir, &["update-ref", &to, from]);
    }
}

/// What `refs` are, for the question, with the commits they carry.
/// The pull requests `refs` go to: those whose last commit, in what GitHub
/// `has`, is the one a ref replaces.
pub(super) fn pulls_of(url: &str, refs: &[Ref], has: &BTreeMap<String, String>) -> Vec<String> {
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = path.rsplit(['/', ':']);
    let (Some(name), Some(owner)) = (parts.next(), parts.next()) else {
        return Vec::new();
    };
    has.iter()
        .filter(|(_, sha)| refs.iter().any(|r| r.old.as_ref() == Some(sha)))
        .filter_map(|(at, _)| at.strip_prefix("refs/pull/")?.strip_suffix("/head"))
        .map(|n| format!("{owner}/{name}#{n}"))
        .collect()
}

pub(super) fn describe_push(
    git_dir: &Path,
    refs: &[Ref],
    default: &str,
) -> (Vec<Act>, What, String) {
    let mut acts = Vec::new();
    for r in refs {
        let act = match (r.branch(), &r.from) {
            // The default branch gone is worse than any merge.
            (Some(b), None) if b != default => Act::Delete,
            (Some(b), Some(_)) if b != default => Act::Push,
            _ => Act::Merge,
        };
        if !acts.contains(&act) {
            acts.push(act);
        }
    }
    let [r] = refs else {
        let names = refs
            .iter()
            .map(|r| {
                let name = r.branch().unwrap_or(&r.to);
                match r.from {
                    Some(_) => name.to_string(),
                    None => format!("-{name}"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        return (acts, What::PushRefs { refs: names }, String::new());
    };
    let Some(branch) = r.branch().map(String::from) else {
        let refs = r.to.clone();
        return (acts, What::PushRefs { refs }, String::new());
    };
    let Some(from) = &r.from else {
        return (acts, What::DeleteBranch { branch }, String::new());
    };
    // Since what GitHub has, or for a new branch since any branch it has.
    let known = r.old.as_deref().filter(|old| {
        git_says(git_dir, &["cat-file", "-e", &format!("{old}^{{commit}}")]).is_some()
    });
    let mut range = vec![from.as_str()];
    let not = known.map(|old| format!("^{old}"));
    match &not {
        Some(not) => range.push(not),
        None => range.extend(["--not", "--remotes"]),
    }
    let commits = git_says(git_dir, &[&["rev-list", "--count"], &range[..]].concat())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let count = format!("-{COMMITS_SHOWN}");
    let mut detail = git_says(
        git_dir,
        &[&["log", "--format=%h %s", count.as_str()], &range[..]].concat(),
    )
    .unwrap_or_default();
    let base = match known {
        Some(old) => Some(old.to_string()),
        None => git_says(
            git_dir,
            &[
                "merge-base",
                from,
                &format!("refs/remotes/origin/{default}"),
            ],
        ),
    };
    if let Some(stat) = base.and_then(|b| git_says(git_dir, &["diff", "--shortstat", &b, from]))
        && !stat.is_empty()
    {
        detail = format!("{stat}\n{detail}");
    }
    let what = if branch == default {
        What::PushDefault { branch, commits }
    } else if r.force && r.old.is_some() {
        What::ForcePush { branch }
    } else {
        What::Push {
            branch,
            commits,
            new: r.old.is_none(),
        }
    };
    (acts, what, detail)
}

/// What the Home Chat is told once the person answered what `n` held;
/// `ended`, when the item was only the question and is closed.
pub fn settled_prompt(
    n: u32,
    held: &Held,
    done: Option<&Result<String, String>>,
    ended: bool,
) -> String {
    let what = held.command().unwrap_or_else(|| held.asks());
    let what = match &held.member {
        Some(bot) => format!("{what} (from {bot}, of your group)"),
        None => what,
    };
    let quoted = |s: &str| match s.trim() {
        "" => String::new(),
        s => format!(
            "\nIt printed:\n{}",
            s.lines()
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    };
    match done {
        None => format!(
            "Item #{n}: I said no to this, so Arakun did not do it: {what}\nDon't try it again unless I ask. Say what you will do instead, if anything."
        ),
        Some(Ok(out)) => {
            // What git prints for a push that worked says nothing more, and
            // `gh api` answers with pages of JSON.
            let out = match &held.todo {
                Todo::Push { .. } => String::new(),
                Todo::Run { args, .. } if args.first().is_some_and(|a| a == "api") => String::new(),
                Todo::Run { .. } | Todo::Tool { .. } => quoted(out),
            };
            let next = if ended {
                "That item is closed; carry on with the work it was for."
            } else {
                "The item is back to working; carry on with it."
            };
            format!("Item #{n}: I said yes and Arakun did it: {what}{out}\n{next}")
        }
        Some(Err(why)) => format!(
            "Item #{n}: I said yes, but it failed when Arakun did it: {what}{}\nThe item is back to working; find out why.",
            quoted(why)
        ),
    }
}
