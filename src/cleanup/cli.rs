//! `arakun clean`: what the command asks the window, and how it prints the
//! answer. The window looks and removes (`shell::cleanup::asked`), as only it
//! knows what is on screen and where agents work.

use serde::{Deserialize, Serialize};

use super::report::{Ended, Group, Kind, Outcome, PICK_DAYS, Report, Row};
use super::size;
use crate::control::{Stop, flags_end};

/// Kept rows shown without `--all`.
const KEPT_SHOWN: usize = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// Act on the picked rows, not only list them.
    pub yes: bool,
    pub keep_build_output: bool,
    /// Branches, folder names and paths; empty for everything.
    pub only: Vec<String>,
    /// Print every kept row.
    pub all: bool,
    pub json: bool,
}

/// The words of the request's first two arguments. The sandbox lets only a
/// request that starts with [`LIST`] through (`control::sandbox_allows`).
pub const LIST: &str = "list";
const REMOVE: &str = "remove";
const KEEP: &str = "keep-build-output";

impl Asked {
    pub fn parse(rest: &[String]) -> Result<Asked, Stop> {
        let mut asked = Asked::default();
        for arg in rest {
            match arg.as_str() {
                "--yes" => asked.yes = true,
                "--no-build-output" => asked.keep_build_output = true,
                "--all" => asked.all = true,
                "--json" => asked.json = true,
                // An unset variable in a script, which must not mean all.
                "" => return Err(Stop::Usage),
                word if flags_end(word)? == 0 => asked.only.push(word.into()),
                _ => {}
            }
        }
        Ok(asked)
    }

    /// The request's arguments. How to print the answer stays here.
    pub fn args(&self) -> Vec<String> {
        let action = if self.yes { REMOVE } else { LIST };
        let build_output = if self.keep_build_output { KEEP } else { "" };
        let mut args = vec![action.to_string(), build_output.to_string()];
        args.extend(self.only.iter().cloned());
        args
    }

    /// What the window reads back from [`Self::args`].
    pub fn from_args(args: &[String]) -> Option<Asked> {
        let [action, build_output, only @ ..] = args else {
            return None;
        };
        Some(Asked {
            yes: match action.as_str() {
                LIST => false,
                REMOVE => true,
                _ => return None,
            },
            keep_build_output: match build_output.as_str() {
                "" => false,
                KEEP => true,
                _ => return None,
            },
            only: only.to_vec(),
            ..Asked::default()
        })
    }

    /// The command that does what this one lists.
    fn with_yes(&self) -> String {
        let mut command = String::from("arakun clean --yes");
        if self.keep_build_output {
            command.push_str(" --no-build-output");
        }
        for word in &self.only {
            if word.contains(char::is_whitespace) {
                command.push_str(&format!(" '{word}'"));
            } else {
                command.push_str(&format!(" {word}"));
            }
        }
        command
    }
}

/// The window's answer, and what `--json` prints.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub rows: Report,
    /// Bytes the picked rows give back.
    pub would_free: u64,
    /// With `--yes`: what happened to each picked row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<Outcome>>,
    /// With `--yes`: bytes that came back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freed: Option<u64>,
}

impl Answer {
    pub fn new(rows: Report, results: Option<Vec<Outcome>>) -> Answer {
        Answer {
            would_free: rows.frees(),
            freed: results
                .as_ref()
                .map(|all| all.iter().map(Outcome::freed).sum()),
            rows,
            results,
        }
    }

    /// Something picked is still there, or something named by the person was
    /// kept.
    pub fn failed(&self, asked: &Asked) -> bool {
        let not_done = |o: &Outcome| matches!(o.ended, Ended::NotDone { .. });
        let named_kept = !asked.only.is_empty() && self.rows.group(Group::Kept).next().is_some();
        self.results
            .as_ref()
            .is_some_and(|all| named_kept || all.iter().any(not_done))
    }

    /// What the command prints.
    pub fn text(&self, asked: &Asked) -> String {
        let mut groups: Vec<(&str, Vec<Line>)> = Vec::new();
        let mut not_done = 0;
        if let Some(results) = &self.results {
            let ended = |want: fn(&Outcome) -> bool| {
                let line = |o: &Outcome| match &o.ended {
                    Ended::Done { freed, .. } => Line::new(&o.row, *freed, o.row.reason.clone()),
                    Ended::NotDone { why } => Line::new(&o.row, o.row.frees(), why.clone()),
                };
                results
                    .iter()
                    .filter(|o| want(o))
                    .map(line)
                    .collect::<Vec<_>>()
            };
            fn done(o: &Outcome) -> bool {
                matches!(o.ended, Ended::Done { .. })
            }
            let failed = ended(|o| !done(o));
            not_done = failed.len();
            groups.push((
                "Removed",
                ended(|o| done(o) && o.row.group == Group::Remove),
            ));
            groups.push((
                "Build output freed",
                ended(|o| done(o) && o.row.group == Group::BuildOutput),
            ));
            groups.push(("Not removed", failed));
        } else {
            let listed = |group| self.rows.group(group).map(Line::listed).collect();
            groups.push(("Can be removed", listed(Group::Remove)));
            groups.push(("Build output only", listed(Group::BuildOutput)));
        }
        let mut kept: Vec<Line> = self.rows.group(Group::Kept).map(Line::listed).collect();
        let shown = if asked.all || !asked.only.is_empty() {
            kept.len()
        } else {
            KEPT_SHOWN
        };
        let more = kept.len().saturating_sub(shown);
        kept.truncate(shown);
        groups.push(("Kept", kept));

        let mut out = table(&groups);
        if more > 0 {
            out.push_str(&format!("  …{more} more (--all)\n"));
        }
        if !out.is_empty() {
            out.push('\n');
        }
        let nothing = match &self.results {
            Some(results) => results.is_empty(),
            None => self.rows.picked().next().is_none(),
        };
        out.push_str(&match self.freed {
            _ if nothing => "Nothing to remove.\n".to_string(),
            Some(freed) if not_done > 0 => format!(
                "Freed {}. {not_done} could not be removed.\n",
                size::label(freed)
            ),
            Some(freed) => format!("Freed {}.\n", size::label(freed)),
            None => format!(
                "Would free {}. Nothing was removed: run `{}` to remove it.\n",
                size::label(self.would_free),
                asked.with_yes()
            ),
        });
        out
    }
}

/// One line of the list, before its columns are lined up.
struct Line {
    project: String,
    folder: String,
    branch: String,
    size: String,
    why: String,
}

impl Line {
    fn new(row: &Row, bytes: u64, why: String) -> Line {
        Line {
            project: row.project.clone(),
            folder: row.name(),
            branch: match (&row.branch, row.kind) {
                (Some(branch), _) => branch.clone(),
                (None, Kind::LeftoverFolder) => "(leftover folder)".into(),
                (None, _) => "(no branch)".into(),
            },
            size: size::label(bytes),
            why,
        }
    }

    fn listed(row: &Row) -> Line {
        match row.group {
            Group::Remove | Group::Kept => Line::new(row, row.size, row.reason.clone()),
            Group::BuildOutput => {
                let used = match row.unused_days {
                    Some(days) if days >= PICK_DAYS => format!("Unused for {days} days."),
                    _ if row.picked => "Named here.".into(),
                    _ => format!("Used less than {PICK_DAYS} days ago: name it to free it."),
                };
                Line::new(row, row.build_output, format!("{used} {}", row.reason))
            }
        }
    }
}

/// The groups that have lines, their columns as wide as the widest one.
fn table(groups: &[(&str, Vec<Line>)]) -> String {
    let lines = || groups.iter().flat_map(|(_, lines)| lines);
    let one_project = lines().all(|l| lines().next().is_some_and(|f| f.project == l.project));
    let folder = |l: &Line| {
        if one_project {
            l.folder.clone()
        } else {
            format!("{}/{}", l.project, l.folder)
        }
    };
    let width = |of: &dyn Fn(&Line) -> usize| lines().map(of).max().unwrap_or(0);
    let sizes = width(&|l| l.size.chars().count());
    let folders = width(&|l| folder(l).chars().count());
    let branches = width(&|l| l.branch.chars().count());
    let mut out = String::new();
    for (title, lines) in groups.iter().filter(|(_, lines)| !lines.is_empty()) {
        out.push_str(&format!("{title}\n"));
        for l in lines {
            out.push_str(&format!(
                "  {:>sizes$}  {:<folders$}  {:<branches$}  {}\n",
                l.size,
                folder(l),
                l.branch,
                l.why
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    fn parse(words: &[&str]) -> Result<Asked, Stop> {
        Asked::parse(&strings(words))
    }

    #[test]
    fn flags_and_names_come_in_any_order() {
        assert_eq!(parse(&[]), Ok(Asked::default()));
        assert_eq!(
            parse(&["feat/a", "--yes", "../env-b", "--no-build-output"]),
            Ok(Asked {
                yes: true,
                keep_build_output: true,
                only: strings(&["feat/a", "../env-b"]),
                ..Asked::default()
            })
        );
        let shown = parse(&["--all", "--json"]).unwrap();
        assert!(shown.all && shown.json && !shown.yes);
        assert_eq!(parse(&["feat/a", "--help"]), Err(Stop::Help));
        assert_eq!(parse(&["--force"]), Err(Stop::Flag("--force".into())));
        assert_eq!(parse(&["-y"]), Err(Stop::Flag("-y".into())));
        // An empty word, as from an unset variable, must not mean everything.
        assert_eq!(parse(&["--yes", ""]), Err(Stop::Usage));
    }

    #[test]
    fn the_window_reads_what_was_asked() {
        for asked in [
            Asked::default(),
            parse(&["--yes"]).unwrap(),
            parse(&["--no-build-output", "list", "remove"]).unwrap(),
        ] {
            assert_eq!(Asked::from_args(&asked.args()), Some(asked));
        }
        assert_eq!(parse(&["--all"]).unwrap().args()[0], LIST);
        assert_ne!(parse(&["--yes"]).unwrap().args()[0], LIST);
        assert_eq!(Asked::from_args(&[]), None);
        assert_eq!(Asked::from_args(&strings(&["", ""])), None);
    }

    fn row(group: Group, name: &str, branch: &str, bytes: u64, reason: &str) -> Row {
        Row {
            group,
            kind: Kind::Environment,
            project: "arakun".into(),
            repo: "/code/arakun".into(),
            path: format!("/envs/{name}").into(),
            branch: Some(branch.into()),
            size: bytes,
            build_output: bytes,
            unused_days: Some(5),
            reason: reason.into(),
            picked: group != Group::Kept,
        }
    }

    fn report() -> Report {
        let leftover = Row {
            kind: Kind::LeftoverFolder,
            branch: None,
            unused_days: None,
            ..row(
                Group::Remove,
                "env-otter",
                "",
                900_000_000,
                "Only build output.",
            )
        };
        let lately = Row {
            unused_days: Some(1),
            picked: false,
            ..row(
                Group::BuildOutput,
                "env-yak",
                "feat/b",
                20_000_000,
                "Its pull request is open.",
            )
        };
        let kept = |name, why| row(Group::Kept, name, "x", 1_000_000_000, why);
        Report {
            rows: vec![
                row(
                    Group::Remove,
                    "env-lynx",
                    "fix/needs-you",
                    1_800_000_000,
                    "Pull request merged.",
                ),
                leftover,
                row(
                    Group::BuildOutput,
                    "env-teal",
                    "feat/a",
                    1_700_000_000,
                    "Its pull request is open.",
                ),
                lately,
                kept("env-1", "An agent is working here."),
                kept("env-2", "It is on screen."),
                kept("env-3", "Git has it locked."),
            ],
        }
    }

    fn text(report: Report, results: Option<Vec<Outcome>>, words: &[&str]) -> String {
        Answer::new(report, results).text(&parse(words).unwrap())
    }

    #[test]
    fn it_lists_three_groups_and_how_to_remove() {
        assert_eq!(
            text(report(), None, &[]),
            "\
Can be removed
  1.8 GB  env-lynx   fix/needs-you      Pull request merged.
  900 MB  env-otter  (leftover folder)  Only build output.
Build output only
  1.7 GB  env-teal   feat/a             Unused for 5 days. Its pull request is open.
   20 MB  env-yak    feat/b             Used less than 3 days ago: name it to free it. \
Its pull request is open.
Kept
  1.0 GB  env-1      x                  An agent is working here.
  1.0 GB  env-2      x                  It is on screen.
  …1 more (--all)

Would free 4.4 GB. Nothing was removed: run `arakun clean --yes` to remove it.
"
        );
    }

    #[test]
    fn every_kept_row_shows_with_all_or_when_named() {
        for words in [&["--all"][..], &["x"]] {
            let out = text(report(), None, words);
            assert!(out.contains("env-3"), "{out}");
            assert!(!out.contains("more (--all)"), "{out}");
        }
    }

    #[test]
    fn the_way_to_remove_keeps_what_was_asked() {
        let out = text(
            report(),
            None,
            &["--no-build-output", "feat/a", "/my envs/b"],
        );
        assert!(
            out.contains("run `arakun clean --yes --no-build-output feat/a '/my envs/b'` to"),
            "{out}"
        );
    }

    #[test]
    fn nothing_to_remove_is_said() {
        let only_kept = Report {
            rows: report().rows.split_off(4),
        };
        let out = text(only_kept.clone(), None, &[]);
        assert!(out.starts_with("Kept\n"), "{out}");
        assert!(out.ends_with("\n\nNothing to remove.\n"), "{out}");
        let out = text(only_kept, Some(Vec::new()), &["--yes"]);
        assert!(out.ends_with("\n\nNothing to remove.\n"), "{out}");
        assert_eq!(text(Report::default(), None, &[]), "Nothing to remove.\n");
    }

    #[test]
    fn a_kept_row_fails_the_command_only_when_it_was_named() {
        let r = report();
        let done = Outcome {
            row: r.rows[0].clone(),
            ended: Ended::Done {
                freed: 1,
                branch_deleted: false,
            },
        };
        let kept = Report {
            rows: vec![r.rows[0].clone(), r.rows[4].clone()],
        };
        let gone = Report {
            rows: vec![r.rows[0].clone()],
        };
        let failed = |rows: &Report, results, words: &[&str]| {
            Answer::new(rows.clone(), results).failed(&parse(words).unwrap())
        };
        let ran = || Some(vec![done.clone()]);
        assert!(failed(&kept, ran(), &["--yes", "env-lynx", "env-1"]));
        assert!(!failed(&kept, ran(), &["--yes"]), "nobody named it");
        assert!(!failed(&gone, ran(), &["--yes", "env-lynx"]));
        assert!(!failed(&kept, None, &["env-lynx", "env-1"]), "only a list");
        // The reason is there to read.
        let answer = Answer::new(kept, ran());
        let out = answer.text(&parse(&["--yes", "env-lynx", "env-1"]).unwrap());
        assert!(out.contains("An agent is working here."), "{out}");
    }

    #[test]
    fn folders_of_two_projects_say_which() {
        let mut r = report();
        r.rows[0].project = "web".into();
        let out = text(r, None, &[]);
        assert!(out.contains("web/env-lynx "), "{out}");
        assert!(out.contains("arakun/env-teal "), "{out}");
    }

    #[test]
    fn with_yes_it_says_what_went_and_what_did_not() {
        let r = report();
        let done = |row: &Row, freed| Outcome {
            row: row.clone(),
            ended: Ended::Done {
                freed,
                branch_deleted: false,
            },
        };
        let not = Outcome {
            row: r.rows[1].clone(),
            ended: Ended::NotDone {
                why: "Permission denied".into(),
            },
        };
        let results = vec![
            done(&r.rows[0], 1_800_000_000),
            not,
            done(&r.rows[2], 1_600_000_000),
        ];
        let answer = Answer::new(r, Some(results));
        assert!(answer.failed(&parse(&["--yes"]).unwrap()));
        assert_eq!(answer.freed, Some(3_400_000_000));
        assert_eq!(
            answer.text(&parse(&["--yes"]).unwrap()),
            "\
Removed
  1.8 GB  env-lynx   fix/needs-you      Pull request merged.
Build output freed
  1.6 GB  env-teal   feat/a             Its pull request is open.
Not removed
  900 MB  env-otter  (leftover folder)  Permission denied
Kept
  1.0 GB  env-1      x                  An agent is working here.
  1.0 GB  env-2      x                  It is on screen.
  …1 more (--all)

Freed 3.4 GB. 1 could not be removed.
"
        );
    }
}
