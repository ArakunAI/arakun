//! `arakun vcs`: the history of an environment and going back in it, for a
//! person at a terminal and an agent in its shell. It runs in the folder it
//! is called from and needs no window.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::checkpoint::{self, Kind as Cp, Meta};
use super::history::{self, Entry, Kind};
use super::restore::{self, Done};

// l10n: CLI help and replies of `arakun vcs`, read in a terminal and by agents.
const USAGE: &str = "usage: arakun vcs log [-n N] [--json]      the history, newest first
       arakun vcs show <n> [--json]         one entry and the files it changed
       arakun vcs diff <n> [<m>]            what entry n changed, or what changed
                                            from after n to after m
       arakun vcs checkpoint <name…>        keep the files as they are now, by name
       arakun vcs checkpoints [--json]      the checkpoints kept
       arakun vcs restore <n> [<path>…]     files back as they were after entry n
       arakun vcs restore --checkpoint <n> [<path>…]
                                            files back as checkpoint n has them
       arakun vcs undo [<n>]                take back the newest entry, or entry n:
                                            its files, and the branch if it moved.
                                            In an agent's open turn, with no n:
                                            back to where that turn started
every command takes --env <name> for another environment of this repository";

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    crate::platform::output_within(&mut cmd, None, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
}

/// The checkout of the environment `name` in the repository `cwd` is in.
fn environment(cwd: &Path, name: &str) -> Result<PathBuf, String> {
    let listed = git(cwd, &["worktree", "list", "--porcelain"])
        .ok_or_else(|| "not in a git repository".to_string())?;
    let mut names = Vec::new();
    for path in listed.lines().filter_map(|l| l.strip_prefix("worktree ")) {
        let path = PathBuf::from(path);
        match checkpoint::environment_of(&path) {
            Some(found) if found == name => return Ok(path),
            Some(found) => names.push(found),
            None => {}
        }
    }
    Err(format!(
        "no environment `{name}` here; there are: {}",
        names.join(", ")
    ))
}

fn short(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Turn => "turn",
        Kind::Git => "git",
        Kind::Edit => "edit",
        Kind::Restore => "restore",
        Kind::Undo => "undo",
        Kind::Sync => "sync",
        Kind::Land => "land",
        Kind::Named => "named",
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// One line of `arakun vcs log`.
fn line(e: &Entry, now: u64) -> String {
    let mut parts = vec![format!("{:>4}", e.n), format!("{:<7}", kind_word(e.kind))];
    let who = match (&e.who.agent, e.who.turn) {
        (Some(agent), Some(turn)) => format!("{agent} turn {turn}"),
        (Some(agent), None) => agent.clone(),
        _ => match e.kind {
            Kind::Git | Kind::Edit => "outside a turn".to_string(),
            _ => String::new(),
        },
    };
    if !who.is_empty() {
        parts.push(who);
    }
    if let Some(n) = e.undoes {
        parts.push(format!("of entry {n}"));
    }
    parts.push(plural(e.files as usize, "file"));
    if !e.commits.is_empty() {
        parts.push(plural(e.commits.len(), "commit"));
    }
    if e.after.branch != e.before.branch {
        let name = |b: &Option<String>| b.clone().unwrap_or_else(|| "detached".into());
        parts.push(format!(
            "{} -> {}",
            name(&e.before.branch),
            name(&e.after.branch)
        ));
    } else if e.after.head != e.before.head && e.commits.is_empty() {
        parts.push(format!(
            "branch back to {}",
            short(e.after.head.as_deref().unwrap_or("nothing"))
        ));
    }
    if e.shared {
        parts.push("shared".to_string());
    }
    let age = now.saturating_sub(e.at);
    parts.push(match age {
        0..60 => "just now".to_string(),
        60..3600 => format!("{}m ago", age / 60),
        3600..86_400 => format!("{}h ago", age / 3600),
        _ => format!("{}d ago", age / 86_400),
    });
    parts.join("  ")
}

fn number(arg: Option<&String>, what: &str) -> Result<u64, String> {
    let arg = arg.ok_or_else(|| format!("usage: {what}"))?;
    arg.parse()
        .map_err(|_| format!("`{arg}` is not a number; see arakun vcs log"))
}

/// What was put back, in words.
fn report(done: &Done, verb: &str) -> String {
    let mut out = Vec::new();
    let plan = &done.plan;
    if plan.is_empty() && done.entry.is_none() && done.kept.is_none() {
        out.push("nothing to put back: the files are already so".to_string());
    } else {
        let mut first = format!(
            "{verb}: {} written, {} deleted",
            plural(plan.write.len(), "file"),
            plural(plan.delete.len(), "file")
        );
        if let Some(entry) = &done.entry {
            first.push_str(&format!(
                "; this is entry {}, `arakun vcs undo {}` takes it back",
                entry.n, entry.n
            ));
        }
        out.push(first);
    }
    if let Some(n) = done.kept {
        out.push(format!(
            "the files as they were are checkpoint {n}: \
             `arakun vcs restore --checkpoint {n}` brings them back"
        ));
    }
    if !done.skipped.is_empty() {
        out.push(format!(
            "left alone, a later entry changed them too: {}",
            done.skipped.join(", ")
        ));
    }
    if !plan.left_out.is_empty() {
        out.push(format!(
            "left alone, too big for a checkpoint: {}",
            plan.left_out.join(", ")
        ));
    }
    if done.pushed {
        out.push(
            "the branch moved back here, but a remote still has the commits; nothing was pushed"
                .to_string(),
        );
    }
    out.join("\n")
}

fn done_json(done: &Done) -> serde_json::Value {
    json!({
        "entry": done.entry,
        "written": done.plan.write,
        "deleted": done.plan.delete,
        "left_out": done.plan.left_out,
        "skipped": done.skipped,
        "pushed": done.pushed,
        "checkpoint": done.kept,
    })
}

/// Runs `arakun vcs <args>` in `cwd`. `me` is the session the caller runs in
/// (`ARAKUN_SESSION`), when an agent calls.
pub fn run(args: &[String], cwd: &Path, me: Option<&str>, now: u64) -> Result<String, String> {
    let mut json = false;
    let mut env = None;
    let mut limit = 30usize;
    let mut by_checkpoint = false;
    let mut rest: Vec<&String> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--checkpoint" => by_checkpoint = true,
            "--env" => env = Some(it.next().ok_or("usage: --env <name>")?),
            "-n" => {
                limit = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("usage: arakun vcs log [-n N]")?;
            }
            _ => rest.push(arg),
        }
    }
    let dir = match env {
        Some(name) => environment(cwd, name)?,
        None => cwd.to_path_buf(),
    };
    let dir = dir.as_path();
    let top = checkpoint::top_of(dir).ok_or("not in a git repository")?;
    let refused = |r: restore::Refused| r.to_string();
    let finish = |done: Done, verb: &str| {
        if json {
            done_json(&done).to_string()
        } else {
            report(&done, verb)
        }
    };
    let paths =
        |from: usize| -> Vec<String> { rest.iter().skip(from).map(|p| p.to_string()).collect() };
    match rest.first().map(|s| s.as_str()) {
        Some("log") => {
            history::catch_up(&top);
            let entries = history::read(&top, limit);
            if json {
                return Ok(json!(entries).to_string());
            }
            if entries.is_empty() {
                return Ok(
                    "no history yet: nothing changed here since Arakun began to look".into(),
                );
            }
            Ok(entries
                .iter()
                .map(|e| line(e, now))
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Some("show") => {
            let n = number(rest.get(1).copied(), "arakun vcs show <n>")?;
            let entry =
                history::entry(&top, n).ok_or_else(|| format!("the history has no entry {n}"))?;
            let files = match (&entry.before.checkpoint, &entry.after.checkpoint) {
                (Some(a), Some(b)) => {
                    git(&top, &["diff", "--name-status", "--no-renames", a, b]).unwrap_or_default()
                }
                _ => String::new(),
            };
            if json {
                let files: Vec<&str> = files.lines().collect();
                return Ok(json!({"entry": entry, "files": files}).to_string());
            }
            let mut out = vec![line(&entry, now)];
            if let Some(session) = &entry.who.session {
                out.push(format!("session {session}"));
            }
            if let Some(model) = &entry.who.model {
                out.push(format!("model {model}"));
            }
            for commit in &entry.commits {
                let subject = git(&top, &["show", "-s", "--format=%s", commit]).unwrap_or_default();
                out.push(format!("commit {} {}", short(commit), subject.trim()));
            }
            out.push(files.trim_end().to_string());
            Ok(out.join("\n"))
        }
        Some("diff") => {
            let n = number(rest.get(1).copied(), "arakun vcs diff <n> [<m>]")?;
            let entry =
                history::entry(&top, n).ok_or_else(|| format!("the history has no entry {n}"))?;
            let (from, to) = match rest.get(2) {
                Some(m) => {
                    let m = number(Some(m), "arakun vcs diff <n> [<m>]")?;
                    let other = history::entry(&top, m)
                        .ok_or_else(|| format!("the history has no entry {m}"))?;
                    (entry.after.checkpoint, other.after.checkpoint)
                }
                None => (entry.before.checkpoint, entry.after.checkpoint),
            };
            let (Some(from), Some(to)) = (from, to) else {
                return Err(restore::Refused::NoCheckpoint.to_string());
            };
            git(
                &top,
                &["diff", "--no-ext-diff", "--no-textconv", &from, &to],
            )
            .ok_or_else(|| restore::Refused::NoCheckpoint.to_string())
        }
        Some("checkpoint") => {
            let name = paths(1).join(" ");
            if name.trim().is_empty() {
                return Err("usage: arakun vcs checkpoint <name…>".into());
            }
            let cp = checkpoint::take(
                &top,
                &Meta {
                    kind: Cp::Named,
                    session: me.map(str::to_string),
                    turn: None,
                    name: Some(name.clone()),
                },
            )
            .ok_or("git could not write the checkpoint")?;
            if json {
                return Ok(json!({"checkpoint": cp.n, "commit": cp.commit}).to_string());
            }
            Ok(format!(
                "checkpoint {} `{name}`: `arakun vcs restore --checkpoint {}` brings these files back",
                cp.n, cp.n
            ))
        }
        Some("checkpoints") => {
            let all = checkpoint::list(&top);
            if json {
                let rows: Vec<_> = all
                    .iter()
                    .map(|c| {
                        json!({"n": c.n, "commit": c.commit, "at": c.at,
                               "kind": c.kind.map(Cp::as_str), "name": c.name})
                    })
                    .collect();
                return Ok(json!(rows).to_string());
            }
            Ok(all
                .iter()
                .rev()
                .take(limit)
                .map(|c| {
                    format!(
                        "{:>4}  {:<14}  {}  {}",
                        c.n,
                        c.kind.map_or("", Cp::as_str),
                        short(&c.commit),
                        c.name.as_deref().unwrap_or("")
                    )
                    .trim_end()
                    .to_string()
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Some("restore") => {
            let usage = "arakun vcs restore [--checkpoint] <n> [<path>…]";
            let n = number(rest.get(1).copied(), usage)?;
            let done = if by_checkpoint {
                restore::restore_checkpoint(&top, n, &paths(2), me)
            } else {
                restore::restore(&top, n, &paths(2), me)
            }
            .map_err(refused)?;
            Ok(finish(done, "restored"))
        }
        Some("undo") => {
            let done = match (rest.get(1), me) {
                (Some(n), _) => restore::undo(&top, number(Some(n), "arakun vcs undo [<n>]")?, me),
                (None, Some(me)) if restore::in_own_turn(&top, me) => restore::undo_turn(&top, me),
                (None, _) => {
                    // Checked before the newest entry is looked up, which
                    // would otherwise read as "nothing to undo".
                    if history::open_except(&top, me) > 0 {
                        return Err(restore::Refused::TurnOpen.to_string());
                    }
                    let n = restore::newest(&top).ok_or("the history is empty: nothing to undo")?;
                    restore::undo(&top, n, me)
                }
            }
            .map_err(refused)?;
            Ok(finish(done, "undone"))
        }
        _ => Err(USAGE.to_string()),
    }
}

/// `arakun vcs`, from the command line: prints, and gives the exit code.
pub fn main(args: &[String], cwd: &Path) -> i32 {
    let me = std::env::var(crate::agent::SESSION_VAR)
        .ok()
        .filter(|s| !s.is_empty());
    match run(args, cwd, me.as_deref(), crate::model::unix_now()) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{}", out.trim_end());
            }
            0
        }
        Err(e) if e.starts_with("usage") => {
            eprintln!("{e}");
            2
        }
        Err(e) => {
            eprintln!("arakun vcs: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::take;
    use crate::vcs::checkpoint::tests::Repo;
    use crate::vcs::history::{Who, open_turn, record_turn};

    fn vcs(repo: &Repo, me: Option<&str>, args: &[&str]) -> Result<String, String> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        run(&args, &repo.0, me, crate::model::unix_now())
    }

    fn who(session: &str) -> Who {
        Who {
            session: Some(session.into()),
            turn: Some(1),
            agent: Some("claude".into()),
            model: None,
        }
    }

    /// A turn of `session` that runs `work` between its two checkpoints.
    fn turn(repo: &Repo, session: &str, work: impl FnOnce()) -> u64 {
        let start = take(&repo.0, &Meta::turn(Cp::TurnStart, Some(session.into()), 1)).unwrap();
        work();
        let end = take(&repo.0, &Meta::turn(Cp::TurnEnd, Some(session.into()), 1)).unwrap();
        record_turn(&repo.0, &start, &end, who(session), false)
            .unwrap()
            .n
    }

    fn read(repo: &Repo, path: &str) -> Option<String> {
        std::fs::read_to_string(repo.0.join(path)).ok()
    }

    #[test]
    fn undo_puts_back_what_a_turn_edited_made_and_deleted() {
        let repo = Repo::new("c-undo");
        repo.write("gone.txt", "g\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "more"]);
        std::fs::create_dir(repo.0.join("target")).unwrap();
        repo.write("target/built", "b\n");
        let n = turn(&repo, "s1", || {
            repo.write("kept.txt", "changed\n");
            std::fs::remove_file(repo.0.join("gone.txt")).unwrap();
            std::fs::create_dir_all(repo.0.join("src/deep")).unwrap();
            repo.write("src/deep/new.txt", "n\n");
            repo.write("target/built", "rebuilt\n");
        });
        let log = vcs(&repo, None, &["log"]).unwrap();
        assert!(log.contains("turn     claude turn 1  3 files"), "{log}");
        let shown = vcs(&repo, None, &["show", &n.to_string()]).unwrap();
        assert!(
            shown.contains("D\tgone.txt") && shown.contains("A\tsrc/deep/new.txt"),
            "{shown}"
        );
        assert!(
            vcs(&repo, None, &["diff", "1"])
                .unwrap()
                .contains("+changed")
        );

        let said = vcs(&repo, None, &["undo"]).unwrap();
        assert!(
            said.starts_with("undone: 2 files written, 1 file deleted"),
            "{said}"
        );
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("a\nb\n"));
        assert_eq!(read(&repo, "gone.txt").as_deref(), Some("g\n"));
        // The new file goes with the folders it left empty; an ignored file stays.
        assert!(!repo.0.join("src").exists());
        assert_eq!(read(&repo, "target/built").as_deref(), Some("rebuilt\n"));
        // Undo is an entry, and undoing it brings the turn's work back.
        let said = vcs(&repo, None, &["undo"]).unwrap();
        assert!(said.contains("this is entry 3"), "{said}");
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("changed\n"));
        assert!(!repo.0.join("gone.txt").exists());
        assert_eq!(read(&repo, "src/deep/new.txt").as_deref(), Some("n\n"));
        let log = vcs(&repo, None, &["log", "-n", "2"]).unwrap();
        assert!(
            log.contains("undo     of entry 2") && log.contains("undo     of entry 1"),
            "{log}"
        );
    }

    #[test]
    fn undo_moves_the_branch_back_and_brings_reset_commits_back() {
        let repo = Repo::new("c-branch");
        let base = repo.git(&["rev-parse", "HEAD"]);
        let committed = turn(&repo, "s1", || {
            repo.write("kept.txt", "work\n");
            repo.git(&["commit", "-qam", "work"]);
        });
        let work = repo.git(&["rev-parse", "HEAD"]);
        let reset = turn(&repo, "s1", || {
            repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
        });
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), base);
        // The older entry cannot go first: the branch is not where it left it.
        let refused = vcs(&repo, None, &["undo", &committed.to_string()]).unwrap_err();
        assert!(refused.contains(&format!("in entry {reset}")), "{refused}");
        // Undo of the reset: the commit is on the branch again, files and all.
        vcs(&repo, None, &["undo", &reset.to_string()]).unwrap();
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), work);
        assert_eq!(repo.git(&["symbolic-ref", "--short", "HEAD"]), "main");
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("work\n"));
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
        // And undo of that undo is the reset again.
        vcs(&repo, None, &["undo"]).unwrap();
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), base);
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("a\nb\n"));
    }

    #[test]
    fn undo_of_an_older_entry_leaves_files_a_later_one_changed() {
        let repo = Repo::new("c-older");
        let first = turn(&repo, "s1", || {
            repo.write("kept.txt", "one\n");
            repo.write("mine.txt", "m\n");
        });
        // A person edits one of the files afterwards.
        repo.write("kept.txt", "one\nand mine\n");
        let said = vcs(&repo, None, &["undo", &first.to_string()]).unwrap();
        assert!(
            said.contains("left alone, a later entry changed them too: kept.txt"),
            "{said}"
        );
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("one\nand mine\n"));
        assert!(!repo.0.join("mine.txt").exists());
    }

    #[test]
    fn restore_brings_back_named_files_and_named_checkpoints() {
        let repo = Repo::new("c-restore");
        let n = turn(&repo, "s1", || {
            repo.write("kept.txt", "good\n");
            repo.write("other.txt", "good\n");
        });
        let said = vcs(&repo, None, &["checkpoint", "before", "the", "mess"]).unwrap();
        assert!(said.starts_with("checkpoint 3 `before the mess`"), "{said}");
        repo.write("kept.txt", "bad\n");
        repo.write("other.txt", "bad\n");
        repo.write("extra.txt", "x\n");
        vcs(&repo, None, &["restore", &n.to_string(), "kept.txt"]).unwrap();
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("good\n"));
        assert_eq!(read(&repo, "other.txt").as_deref(), Some("bad\n"));
        let said = vcs(&repo, None, &["restore", "--checkpoint", "3"]).unwrap();
        assert!(
            said.starts_with("restored: 1 file written, 1 file deleted"),
            "{said}"
        );
        assert_eq!(read(&repo, "other.txt").as_deref(), Some("good\n"));
        assert!(!repo.0.join("extra.txt").exists());
        assert!(
            vcs(&repo, None, &["checkpoints"])
                .unwrap()
                .contains("before the mess")
        );
        // Already so: nothing to do, and no entry for it.
        let said = vcs(&repo, None, &["restore", "--checkpoint", "3"]).unwrap();
        assert!(said.starts_with("nothing to put back"), "{said}");
        assert!(
            vcs(&repo, None, &["restore", "99"])
                .unwrap_err()
                .contains("no entry 99")
        );
        assert!(
            vcs(&repo, None, &["nope"])
                .unwrap_err()
                .starts_with("usage")
        );
    }

    #[test]
    fn an_agent_takes_back_its_own_turn_and_not_another_sessions() {
        let repo = Repo::new("c-own");
        let top = checkpoint::top_of(&repo.0).unwrap();
        turn(&repo, "s0", || repo.write("kept.txt", "earlier\n"));
        // Nothing changed since the last turn, so this is the checkpoint that
        // turn ended on: the open turn itself says where it started.
        let start = take(&repo.0, &Meta::turn(Cp::TurnStart, Some("s1".into()), 1)).unwrap();
        let open = open_turn(&top, Some("s1"), Some(&start));
        repo.write("kept.txt", "oops\n");
        repo.write("junk.txt", "j\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "oops"]);
        // Another session, and a person, wait for the turn.
        for other in [Some("s2"), None] {
            let refused = vcs(&repo, other, &["undo"]).unwrap_err();
            assert!(
                refused.contains("another session's turn is open"),
                "{refused}"
            );
        }
        let said = vcs(&repo, Some("s1"), &["undo"]).unwrap();
        assert!(said.contains("are checkpoint"), "{said}");
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("earlier\n"));
        assert!(!repo.0.join("junk.txt").exists());
        assert_eq!(repo.git(&["log", "--format=%s", "-1"]), "init");
        // No entry while the turn is open: its own entry will tell.
        assert_eq!(history::read(&repo.0, 10).len(), 1);
        drop(open);
        assert_eq!(history::open_except(&top, None), 0);
    }

    #[test]
    fn a_rewind_takes_back_a_sessions_turns_from_one_on() {
        let repo = Repo::new("c-rewind");
        let numbered = |session: &str, n: u32, work: &dyn Fn()| {
            let start = take(&repo.0, &Meta::turn(Cp::TurnStart, Some(session.into()), n)).unwrap();
            work();
            let end = take(&repo.0, &Meta::turn(Cp::TurnEnd, Some(session.into()), n)).unwrap();
            let who = Who {
                turn: Some(n),
                ..who(session)
            };
            record_turn(&repo.0, &start, &end, who, false);
        };
        numbered("s1", 1, &|| repo.write("one.txt", "1\n"));
        numbered("s1", 2, &|| {
            repo.write("kept.txt", "second\n");
            std::fs::write(repo.0.join("bin.dat"), [0u8, 1, 2]).unwrap();
        });
        numbered("s2", 1, &|| repo.write("theirs.txt", "t\n"));
        numbered("s1", 3, &|| repo.write("kept.txt", "third\n"));
        // Before turn 2 of s1: what turns 2 and 3 changed, not turn 1's file
        // and not the other session's.
        let (top, plan) = restore::plan_since_turn(&repo.0, "s1", 2).unwrap();
        assert_eq!(plan.write, ["kept.txt"]);
        assert_eq!(plan.delete, ["bin.dat"]);
        restore::put_back_recorded(&top, &plan).unwrap();
        assert_eq!(read(&repo, "kept.txt").as_deref(), Some("a\nb\n"));
        assert_eq!(read(&repo, "one.txt").as_deref(), Some("1\n"));
        assert_eq!(read(&repo, "theirs.txt").as_deref(), Some("t\n"));
        assert_eq!(history::read(&repo.0, 1)[0].kind, Kind::Restore);
        // A turn the history does not know.
        assert!(restore::plan_since_turn(&repo.0, "s1", 9).is_none());
        assert!(restore::plan_since_turn(&repo.0, "nobody", 1).is_none());
    }

    #[test]
    fn another_environment_is_reached_by_name() {
        let repo = Repo::new("c-env");
        let other = repo.worktree("lilac");
        let start = take(&other, &Meta::turn(Cp::TurnStart, None, 1)).unwrap();
        std::fs::write(other.join("w.txt"), "w\n").unwrap();
        let end = take(&other, &Meta::turn(Cp::TurnEnd, None, 1)).unwrap();
        record_turn(&other, &start, &end, who("s1"), false).unwrap();
        assert!(
            vcs(&repo, None, &["log"])
                .unwrap()
                .starts_with("no history yet")
        );
        let log = vcs(&repo, None, &["log", "--env", "lilac", "--json"]).unwrap();
        let entries: Vec<Entry> = serde_json::from_str(&log).unwrap();
        assert_eq!(entries.len(), 1);
        vcs(&repo, None, &["undo", "--env", "lilac"]).unwrap();
        assert!(!other.join("w.txt").exists());
        let refused = vcs(&repo, None, &["log", "--env", "nope"]).unwrap_err();
        assert!(refused.contains("there are: main, lilac"), "{refused}");
    }
}
