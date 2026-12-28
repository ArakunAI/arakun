//! What a cleanup could do right now, as data: a row for every environment and
//! leftover folder, with what may happen to it and why. The command and the
//! dialog show the same rows; `shell::cleanup::asked` makes them and acts on
//! the picked ones.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::strays::Leftover;
use super::{Seen, Survey, Verdict};
use crate::t;

/// Build output of an environment used more recently is not picked by itself.
pub const PICK_DAYS: u64 = 3;

/// What a cleanup may do with a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Group {
    /// The whole folder can go.
    Remove,
    /// The environment stays, its build output can go.
    BuildOutput,
    Kept,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Environment,
    MainCheckout,
    LeftoverFolder,
}

/// An environment as the window lists it, before git and GitHub are asked.
#[derive(Clone, Debug)]
pub struct Listed {
    pub project: String,
    pub repo: PathBuf,
    pub path: PathBuf,
    /// None when no branch is checked out.
    pub branch: Option<String>,
    pub seen: Seen,
}

/// One environment or leftover folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub group: Group,
    pub kind: Kind,
    pub project: String,
    pub repo: PathBuf,
    pub path: PathBuf,
    pub branch: Option<String>,
    /// Bytes the folder takes on disk.
    pub size: u64,
    /// The part of `size` that is build output.
    pub build_output: u64,
    /// Full days since it was last used; None for a leftover folder.
    pub unused_days: Option<u64>,
    /// Why it can go, or why it stays.
    pub reason: String,
    /// A cleanup acts on it unless the person says otherwise.
    pub picked: bool,
}

impl Row {
    /// `delete_merged` is the setting ([`super::delete_branches`]).
    pub fn environment(env: &Listed, found: &Survey, delete_merged: bool, now: u64) -> Row {
        let unused = now.saturating_sub(env.seen.used) / 86_400;
        let (group, branch_goes) = match &found.verdict {
            Verdict::Goes(why) => (Group::Remove, why.branch_in(delete_merged).is_some()),
            Verdict::Kept(_) if found.build_output > 0 && env.seen.in_use().is_none() => {
                (Group::BuildOutput, false)
            }
            Verdict::Kept(_) => (Group::Kept, false),
        };
        Row {
            group,
            kind: if env.seen.is_checkout {
                Kind::MainCheckout
            } else {
                Kind::Environment
            },
            project: env.project.clone(),
            repo: env.repo.clone(),
            path: env.path.clone(),
            branch: env.branch.clone(),
            size: found.size,
            build_output: found.build_output,
            unused_days: Some(unused),
            reason: found.verdict.text(branch_goes).into(),
            picked: match group {
                Group::Remove => true,
                Group::BuildOutput => unused >= PICK_DAYS,
                Group::Kept => false,
            },
        }
    }

    pub fn leftover(project: &str, repo: &Path, found: &Leftover) -> Row {
        let goes = found.only_build_output;
        Row {
            group: if goes { Group::Remove } else { Group::Kept },
            kind: Kind::LeftoverFolder,
            project: project.into(),
            repo: repo.into(),
            path: found.path.clone(),
            branch: None,
            size: found.size,
            build_output: if goes { found.size } else { 0 },
            unused_days: None,
            reason: if goes {
                t!("cleanup-leftover-build-output").into()
            } else {
                t!("cleanup-leftover-files").into()
            },
            picked: goes,
        }
    }

    /// The name of its folder.
    pub fn name(&self) -> String {
        crate::model::dir_name(&self.path)
    }

    /// Bytes acting on it gives back.
    pub fn frees(&self) -> u64 {
        match self.group {
            Group::Remove => self.size,
            Group::BuildOutput => self.build_output,
            Group::Kept => 0,
        }
    }
}

/// Every row, in the order the surveys came in until [`Report::sort`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Report {
    pub rows: Vec<Row>,
}

impl Report {
    /// Largest first, with the main checkouts last: they never go.
    pub fn sort(&mut self) {
        self.rows
            .sort_by_key(|r| (r.kind == Kind::MainCheckout, Reverse(r.size)));
    }

    pub fn group(&self, group: Group) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(move |r| r.group == group)
    }

    pub fn picked(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| r.picked)
    }

    /// Bytes the picked rows give back.
    pub fn frees(&self) -> u64 {
        self.picked().map(Row::frees).sum()
    }

    /// Leaves build output alone: those environments are only kept.
    pub fn keep_build_output(&mut self) {
        for row in &mut self.rows {
            if row.group == Group::BuildOutput {
                (row.group, row.picked) = (Group::Kept, false);
            }
        }
    }

    /// Picks build output whatever its age: the person named the environment.
    pub fn pick_all(&mut self) {
        for row in &mut self.rows {
            row.picked = row.group != Group::Kept;
        }
    }
}

/// What happened to a picked row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "kebab-case")]
pub enum Ended {
    Done { freed: u64, branch_deleted: bool },
    NotDone { why: String },
}

/// A picked row after the cleanup. `row` has what the check right before it
/// found, which can differ from the row that was picked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    #[serde(flatten)]
    pub row: Row,
    #[serde(flatten)]
    pub ended: Ended,
}

impl Outcome {
    pub fn freed(&self) -> u64 {
        match self.ended {
            Ended::Done { freed, .. } => freed,
            Ended::NotDone { .. } => 0,
        }
    }
}

/// The environments and folders a cleanup is limited to, by branch, folder
/// name or path; without words it is all of them.
#[derive(Clone, Debug, Default)]
pub struct Only {
    words: Vec<String>,
    /// Where a relative path starts.
    cwd: PathBuf,
}

impl Only {
    pub fn new(words: Vec<String>, cwd: PathBuf) -> Only {
        Only { words, cwd }
    }

    pub fn all(&self) -> bool {
        self.words.is_empty()
    }

    pub fn takes(&self, path: &Path, branch: Option<&str>) -> bool {
        self.all() || self.words.iter().any(|w| self.names(w, path, branch))
    }

    fn names(&self, word: &str, path: &Path, branch: Option<&str>) -> bool {
        let same_folder = || {
            let real = |p: &Path| p.canonicalize().ok();
            real(&self.cwd.join(word)).is_some_and(|asked| real(path) == Some(asked))
        };
        branch == Some(word) || crate::model::dir_name(path) == word || same_folder()
    }

    /// The words that name none of `rows`.
    pub fn missing(&self, rows: &[Row]) -> Vec<&str> {
        self.words
            .iter()
            .filter(|w| {
                !rows
                    .iter()
                    .any(|r| self.names(w, &r.path, r.branch.as_deref()))
            })
            .map(String::as_str)
            .collect()
    }
}

/// A folder can be listed twice, such as an environment of one project that is
/// also open as a project of its own. It is then one row, the first, in use
/// when either of them is.
pub fn one_per_folder(listed: Vec<Listed>) -> Vec<Listed> {
    let mut one: Vec<Listed> = Vec::new();
    for env in listed {
        match one.iter_mut().find(|o| o.path == env.path) {
            Some(first) if first.seen.in_use().is_none() => first.seen = env.seen,
            Some(_) => {}
            None => one.push(env),
        }
    }
    one
}

#[cfg(test)]
mod tests {
    use super::super::rules::{Goes, Kept};
    use super::*;

    const DAY: u64 = 86_400;
    const NOW: u64 = 100 * DAY;

    fn seen() -> Seen {
        Seen {
            is_checkout: false,
            visible: false,
            busy: false,
            scheduled: false,
            running: false,
            used: NOW - 5 * DAY,
        }
    }

    fn listed(name: &str, seen: Seen) -> Listed {
        Listed {
            project: "arakun".into(),
            repo: "/code/arakun".into(),
            path: Path::new("/envs").join(name),
            branch: Some(format!("feat/{name}")),
            seen,
        }
    }

    fn survey(verdict: Verdict, size: u64, build_output: u64) -> Survey {
        Survey {
            verdict,
            size,
            build_output,
        }
    }

    fn row(name: &str, seen: Seen, found: Survey) -> Row {
        Row::environment(&listed(name, seen), &found, true, NOW)
    }

    fn kept(why: Kept) -> Verdict {
        Verdict::Kept(why)
    }

    fn merged() -> Verdict {
        Verdict::Goes(Goes::Merged { head: "abc".into() })
    }

    #[test]
    fn an_environment_that_may_go_is_picked_whole() {
        let used_now = Seen {
            used: NOW,
            ..seen()
        };
        let r = row("a", used_now, survey(merged(), 900, 700));
        assert_eq!((r.group, r.kind), (Group::Remove, Kind::Environment));
        assert!(r.picked, "asking is the answer, however recent");
        assert_eq!(r.frees(), 900);
        assert_eq!(r.reason, "Pull request merged. Its branch is deleted too.");
        assert_eq!(r.branch.as_deref(), Some("feat/a"));
        assert_eq!(r.unused_days, Some(0));
        let found = survey(merged(), 900, 700);
        let r = Row::environment(&listed("a", seen()), &found, false, NOW);
        assert_eq!(r.reason, "Pull request merged. Its branch is kept.");
    }

    #[test]
    fn a_kept_environment_offers_its_build_output_when_idle() {
        let open = || survey(kept(Kept::PullRequestOpen), 900, 700);
        let r = row("a", seen(), open());
        assert_eq!(r.group, Group::BuildOutput);
        assert_eq!((r.frees(), r.unused_days), (700, Some(5)));
        assert_eq!(r.reason, "Its pull request is open.");
        assert!(r.picked);

        let used = |ago| Seen {
            used: NOW - ago,
            ..seen()
        };
        assert!(row("a", used(3 * DAY), open()).picked);
        let lately = row("a", used(3 * DAY - 1), open());
        assert_eq!((lately.group, lately.picked), (Group::BuildOutput, false));
        // A clock that moved back does not make it old.
        assert!(!row("a", used(0), open()).picked);
        let ahead = Seen {
            used: NOW + DAY,
            ..seen()
        };
        assert_eq!(row("a", ahead, open()).unused_days, Some(0));

        let r = row("a", seen(), survey(kept(Kept::PullRequestOpen), 900, 0));
        assert_eq!((r.group, r.picked, r.frees()), (Group::Kept, false, 0));
    }

    #[test]
    fn build_output_of_an_environment_in_use_stays() {
        for (s, why) in [
            (
                Seen {
                    is_checkout: true,
                    ..seen()
                },
                Kept::Checkout,
            ),
            (
                Seen {
                    visible: true,
                    ..seen()
                },
                Kept::OnScreen,
            ),
            (
                Seen {
                    busy: true,
                    ..seen()
                },
                Kept::AgentWorking,
            ),
            (
                Seen {
                    scheduled: true,
                    ..seen()
                },
                Kept::Automation,
            ),
            (
                Seen {
                    running: true,
                    ..seen()
                },
                Kept::ProcessRunning,
            ),
        ] {
            let r = row("a", s, survey(kept(why.clone()), 900, 700));
            assert_eq!((r.group, r.picked), (Group::Kept, false), "{why:?}");
            assert_eq!(r.kind == Kind::MainCheckout, s.is_checkout);
        }
    }

    #[test]
    fn only_a_leftover_folder_without_files_can_go() {
        let leftover = |only_build_output| Leftover {
            path: "/envs/env-old".into(),
            size: 500,
            only_build_output,
        };
        let repo = Path::new("/code/arakun");
        let r = Row::leftover("arakun", repo, &leftover(true));
        assert_eq!((r.group, r.kind), (Group::Remove, Kind::LeftoverFolder));
        assert_eq!((r.frees(), r.build_output, r.picked), (500, 500, true));
        assert_eq!((r.branch, r.unused_days), (None, None));
        let r = Row::leftover("arakun", repo, &leftover(false));
        assert_eq!((r.group, r.picked, r.frees()), (Group::Kept, false, 0));
        assert_eq!(r.reason, "A leftover folder with files.");
    }

    fn report() -> Report {
        let checkout = Seen {
            is_checkout: true,
            ..seen()
        };
        let lately = Seen {
            used: NOW - DAY,
            ..seen()
        };
        Report {
            rows: vec![
                row("main", checkout, survey(kept(Kept::Checkout), 9000, 8000)),
                row("small", seen(), survey(merged(), 100, 0)),
                row(
                    "open",
                    seen(),
                    survey(kept(Kept::PullRequestOpen), 900, 700),
                ),
                row("dirty", lately, survey(kept(Kept::Uncommitted(2)), 800, 60)),
                row("big", seen(), survey(merged(), 2000, 1500)),
            ],
        }
    }

    fn names<'a>(rows: impl Iterator<Item = &'a Row>) -> Vec<String> {
        rows.map(Row::name).collect()
    }

    #[test]
    fn the_largest_come_first_and_the_main_checkout_last() {
        let mut r = report();
        r.sort();
        let all = ["big", "open", "dirty", "small", "main"];
        assert_eq!(names(r.rows.iter()), all);
        assert_eq!(names(r.group(Group::Remove)), ["big", "small"]);
    }

    #[test]
    fn it_frees_what_is_picked() {
        let mut r = report();
        assert_eq!(names(r.picked()), ["small", "open", "big"]);
        assert_eq!(r.frees(), 100 + 700 + 2000);
        r.pick_all();
        assert_eq!(names(r.picked()), ["small", "open", "dirty", "big"]);
        r.keep_build_output();
        assert_eq!(r.frees(), 100 + 2000);
        assert_eq!(names(r.group(Group::Kept)), ["main", "open", "dirty"]);
        assert_eq!(r.group(Group::BuildOutput).count(), 0);
    }

    #[test]
    fn words_limit_it_to_a_branch_a_folder_name_or_a_path() {
        let root = std::env::temp_dir().join(format!("arakun-report-{}", std::process::id()));
        let env = root.join("env-a");
        std::fs::create_dir_all(env.join("src")).unwrap();
        let only = |words: &[&str], cwd: &Path| {
            Only::new(words.iter().map(|w| w.to_string()).collect(), cwd.into())
        };
        let takes = |word: &str, cwd: &Path| only(&[word], cwd).takes(&env, Some("feat/a"));
        assert!(Only::default().takes(&env, None));
        assert!(takes("feat/a", &root));
        assert!(takes("env-a", Path::new("/")));
        assert!(takes("./env-a/", &root));
        assert!(takes(".", &env));
        assert!(takes(env.to_str().unwrap(), Path::new("/")));
        // A part of a name, or a folder in or around it, is not it.
        assert!(!takes("feat", &root));
        assert!(!takes("env", &root));
        assert!(!takes(".", &env.join("src")));
        assert!(!takes(".", &root));

        let rows = report().rows;
        let asked = only(&["feat/big", "nope", "small"], &root);
        assert_eq!(asked.missing(&rows), ["nope"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_listed_twice_is_in_use_when_either_is() {
        let busy = Seen {
            busy: true,
            ..seen()
        };
        let own = Listed {
            project: "own".into(),
            seen: Seen {
                is_checkout: true,
                ..seen()
            },
            ..listed("a", seen())
        };
        let one = one_per_folder(vec![listed("a", seen()), listed("b", busy), own]);
        assert_eq!(one.len(), 2);
        assert_eq!(one[0].project, "arakun");
        assert_eq!(one[0].seen.in_use(), Some(Kept::Checkout));
        assert_eq!(one[1].seen.in_use(), Some(Kept::AgentWorking));
    }

    #[test]
    fn an_outcome_reads_as_one_flat_object() {
        let done = Outcome {
            row: row("a", seen(), survey(merged(), 900, 700)),
            ended: Ended::Done {
                freed: 900,
                branch_deleted: true,
            },
        };
        let json = serde_json::to_value(&done).unwrap();
        assert_eq!(json["group"], "remove");
        assert_eq!(json["result"], "done");
        assert_eq!(json["freed"], 900);
        assert_eq!(serde_json::from_value::<Outcome>(json).unwrap(), done);
    }
}
