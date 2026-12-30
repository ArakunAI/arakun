//! `arakun vcs`: the history of an environment and going back in it, for a
//! person at a terminal and an agent in its shell. It runs in the folder it
//! is called from and needs no window.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::authorship::{self, Writer};
use super::checkpoint::{self, Kind as Cp, Meta};
use super::forecast;
use super::history::{self, Entry, Kind};
use super::land::{self, How, Outcome};
use super::restore::{self, Done};

// l10n: CLI help and replies of `arakun vcs`, read in a terminal and by agents.
pub(crate) const USAGE: &str =
    "usage: arakun vcs log [-n N] [--json]      the history, newest first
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
       arakun vcs blame <file> [--json]     who wrote each line of a file: an
                                            agent's session, a person, or not
                                            recorded
       arakun vcs stats [<range>] [--json]  how many added lines agents and people
                                            wrote: in the last commit, or in the
                                            commits of a git range (main..HEAD)
       arakun vcs share [on|off] [--json]   whether this repository's authorship
                                            notes go to the remote with a push and
                                            come back with a fetch; off at first
       arakun vcs conflicts [--json]        the files that would conflict if this
                                            environment were merged now with its
                                            base branch, and with each other
                                            environment (uncommitted work counts;
                                            nothing is merged or changed)
       arakun vcs sync [--merge] [--start] [--onto <branch>] [--json]
                                            bring this environment's branch onto
                                            its base branch as git has it now (no
                                            fetch): a rebase, or a merge with
                                            --merge. One history entry; uncommitted
                                            changes stay. A sync that would conflict
                                            changes nothing and names the files;
                                            --start leaves the conflict in the files
                                            to resolve
       arakun vcs land <environment>… [--json]
                                            merge the branches of other environments
                                            (or branches, by name) into this one, a
                                            merge commit each, those without
                                            conflicts first. Stops at the first
                                            conflict and leaves it in the files.
                                            What they have not committed is not
                                            landed. One history entry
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
pub(super) fn environment(cwd: &Path, name: &str) -> Result<PathBuf, String> {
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

/// A checkpoint in `checkpoints --json`.
fn checkpoint_json(c: &checkpoint::Listed) -> serde_json::Value {
    json!({"n": c.n, "commit": c.commit, "at": c.at,
           "kind": c.kind.map(Cp::as_str), "name": c.name})
}

/// A line of a file in `blame --json`.
fn line_json(l: &authorship::Line) -> serde_json::Value {
    let (kind, agent, person) = match &l.writer {
        Writer::Agent(a) => ("agent", Some(a), None),
        Writer::Person(p) => ("person", None, Some(p)),
        Writer::NotRecorded => ("not_recorded", None, None),
        Writer::NotCommitted => ("not_committed", None, None),
    };
    json!({"line": l.n, "commit": l.commit, "writer": kind,
           "agent": agent, "person": person, "text": l.text})
}

fn undo_hint(out: &Outcome) -> String {
    match out.entry {
        Some(n) => format!("; this is entry {n}, `arakun vcs undo {n}` takes it back"),
        None => String::new(),
    }
}

/// What `arakun vcs sync` says.
fn synced(out: &Outcome) -> String {
    let base = out.with.first().map(String::as_str).unwrap_or_default();
    let files = out.conflicts.join("\n  ");
    if out.up_to_date {
        return format!("already on {base}: nothing to sync");
    }
    if let Some(prompt) = out.prompt.as_ref().filter(|_| out.started) {
        return format!("{prompt}{}", undo_hint(out));
    }
    if let Some(prompt) = &out.prompt {
        return format!("synced onto {base}{}\n{prompt}", undo_hint(out));
    }
    if !out.conflicts.is_empty() {
        return format!(
            "nothing changed: a sync onto {base} would conflict in {}\n  {files}\n\
             `arakun vcs sync --start` leaves the conflict in the files to resolve",
            plural(out.conflicts.len(), "file")
        );
    }
    format!("synced onto {base}{}", undo_hint(out))
}

/// What `arakun vcs land` says.
fn landed(out: &Outcome) -> String {
    let mut said = Vec::new();
    if out.up_to_date {
        said.push("nothing to land: this branch has their commits already".to_string());
    }
    if !out.with.is_empty() {
        said.push(format!("landed {}{}", out.with.join(", "), undo_hint(out)));
    }
    if let Some(prompt) = &out.prompt {
        said.push(prompt.clone());
    }
    if !out.not_landed.is_empty() {
        said.push(format!("not landed yet: {}", out.not_landed.join(", ")));
    }
    if !out.uncommitted.is_empty() {
        said.push(format!(
            "not landed, as it is not committed there: changes in {}",
            out.uncommitted.join(", ")
        ));
    }
    if !out.with.is_empty() && !out.started {
        said.push("`arakun check` runs the project's check on the result".to_string());
    }
    said.join("\n")
}

/// Runs `arakun vcs <args>` in `cwd`. `me` is the session the caller runs in
/// (`ARAKUN_SESSION`), when an agent calls.
pub fn run(args: &[String], cwd: &Path, me: Option<&str>, now: u64) -> Result<String, String> {
    let mut json = false;
    let mut env = None;
    let mut limit = 30usize;
    let mut by_checkpoint = false;
    let (mut merge, mut start, mut onto) = (false, false, None);
    let mut rest: Vec<&String> = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--checkpoint" => by_checkpoint = true,
            "--merge" => merge = true,
            "--start" => start = true,
            "--onto" => onto = Some(it.next().ok_or("usage: --onto <branch>")?),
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
            // With checkpoints off, reading the history must not make one.
            if crate::settings::checkpoints() {
                history::catch_up(&top);
            }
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
                let rows: Vec<_> = all.iter().map(checkpoint_json).collect();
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
        Some("share") => {
            let share = match rest.get(1).map(|s| s.as_str()) {
                None => super::share::on(&top),
                Some(word @ ("on" | "off")) => {
                    let on = word == "on";
                    if !super::share::set(&top, on) {
                        return Err("git could not write the repository's config".into());
                    }
                    on
                }
                Some(_) => return Err("usage: arakun vcs share [on|off]".into()),
            };
            if json {
                return Ok(json!({"share": share}).to_string());
            }
            Ok(match share {
                true => "authorship notes (refs/notes/ai) go to the remote with a push \
                         and come back with a fetch"
                    .into(),
                false => "authorship notes stay in this repository on this computer; \
                          `arakun vcs share on` shares them"
                    .into(),
            })
        }
        Some("conflicts") => {
            let all = forecast::now(&top).map_err(|off| off.to_string())?;
            if json {
                let rows: Vec<_> = all
                    .iter()
                    .map(|f| {
                        json!({"with": f.with, "base": f.base, "branch": f.branch,
                               "files": f.files})
                    })
                    .collect();
                return Ok(json!(rows).to_string());
            }
            if all.is_empty() {
                return Ok("nothing to compare with: no base branch and no other \
                           environment with checkpoints"
                    .into());
            }
            let mut out = Vec::new();
            for f in &all {
                let name = match &f.branch {
                    Some(branch) if *branch != f.with => format!("{} ({branch})", f.with),
                    _ => f.with.clone(),
                };
                if f.files.is_empty() {
                    out.push(format!("{name}: no conflicts"));
                } else {
                    out.push(format!(
                        "{name}: {} would conflict",
                        plural(f.files.len(), "file")
                    ));
                    out.extend(f.files.iter().map(|file| format!("  {file}")));
                }
            }
            Ok(out.join("\n"))
        }
        Some("blame") => {
            let path = rest.get(1).ok_or("usage: arakun vcs blame <file>")?;
            let lines = authorship::blame_file(dir, path)
                .ok_or_else(|| format!("git has no file `{path}` here"))?;
            let name = |w: &Writer| match w {
                Writer::Agent(agent) => format!("{} {}", agent.tool, short(&agent.id)),
                Writer::Person(_) => "person".to_string(),
                Writer::NotRecorded => "not recorded".to_string(),
                Writer::NotCommitted => "not committed".to_string(),
            };
            if json {
                let rows: Vec<_> = lines.iter().map(line_json).collect();
                return Ok(json!(rows).to_string());
            }
            let width = lines.iter().map(|l| name(&l.writer).len()).max();
            let width = width.unwrap_or(0);
            Ok(lines
                .iter()
                .map(|l| format!("{:<width$}  {:>4}  {}", name(&l.writer), l.n, l.text))
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Some("stats") => {
            let range = match paths(1) {
                none if none.is_empty() => vec!["-1".to_string(), "HEAD".to_string()],
                range => range,
            };
            let stats = authorship::stats(dir, &range)
                .ok_or("git could not read those commits; see git rev-list for ranges")?;
            if json {
                let agents: Vec<_> = stats
                    .agents
                    .iter()
                    .map(|(tool, model, n)| json!({"tool": tool, "model": model, "lines": n}))
                    .collect();
                return Ok(json!({"commits": stats.commits, "added": stats.added,
                    "agents": agents, "person": stats.person,
                    "not_recorded": stats.not_recorded})
                .to_string());
            }
            let mut rows: Vec<(String, u64)> = stats
                .agents
                .iter()
                .map(|(tool, model, n)| {
                    let name = if model.is_empty() {
                        tool.clone()
                    } else {
                        format!("{tool} ({model})")
                    };
                    (name, *n)
                })
                .collect();
            rows.push(("person".to_string(), stats.person));
            rows.push(("not recorded".to_string(), stats.not_recorded));
            rows.retain(|(_, n)| *n > 0);
            let width = rows.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
            let mut out = vec![format!(
                "{}, {} added",
                plural(stats.commits, "commit"),
                plural(stats.added as usize, "line")
            )];
            for (name, n) in rows {
                let share = (n * 100 + stats.added / 2) / stats.added.max(1);
                out.push(format!("  {name:<width$}  {n:>6}  {share:>3}%"));
            }
            Ok(out.join("\n"))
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
        Some("sync") if rest.len() == 1 => {
            let how = if merge { How::Merge } else { How::Rebase };
            let onto = onto.map(String::as_str);
            let done = land::sync(&top, onto, how, start, me).map_err(refused)?;
            Ok(match json {
                true => json!(done).to_string(),
                false => synced(&done),
            })
        }
        Some("land") if rest.len() > 1 => {
            let done = land::land(&top, &paths(1), me).map_err(refused)?;
            Ok(match json {
                true => json!(done).to_string(),
                false => landed(&done),
            })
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
    use crate::json_shape::Shape;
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
    #[test]
    fn blame_and_stats_say_who_wrote_the_lines() {
        let repo = Repo::new("cli-blame");
        turn(&repo, "session-one", || {
            repo.write("f.txt", "by the agent\n");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-qm", "one line"]);
        });
        std::fs::write(repo.0.join("f.txt"), "by the agent\nnot yet\n").unwrap();
        assert_eq!(
            vcs(&repo, None, &["blame", "f.txt"]).unwrap(),
            "claude session-  \x20  1  by the agent\nnot committed    \x20  2  not yet"
        );
        let json = vcs(&repo, None, &["blame", "f.txt", "--json"]).unwrap();
        let rows: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(rows[0]["writer"], "agent");
        assert_eq!(rows[0]["agent"]["id"], "session-one");
        assert_eq!(rows[1]["writer"], "not_committed");
        assert_eq!(
            vcs(&repo, None, &["stats"]).unwrap(),
            "1 commit, 1 line added\n  claude       1  100%"
        );
        let all = vcs(&repo, None, &["stats", "HEAD", "--json"]).unwrap();
        let all: serde_json::Value = serde_json::from_str(&all).unwrap();
        assert_eq!(
            (all["commits"].as_u64(), all["not_recorded"].as_u64()),
            (Some(2), Some(3))
        );
        assert!(vcs(&repo, None, &["blame", "none.txt"]).is_err());
    }
    #[test]
    fn conflicts_lists_the_files_per_environment() {
        let repo = Repo::new("cli-conflicts");
        let other = repo.worktree("other");
        std::fs::write(other.join("kept.txt"), "theirs\nb\n").unwrap();
        vcs(&repo, None, &["--env", "other", "checkpoint", "theirs"]).unwrap();
        assert_eq!(
            vcs(&repo, None, &["conflicts"]).unwrap(),
            "main: no conflicts\nother: no conflicts"
        );
        repo.write("kept.txt", "mine\nb\n");
        assert_eq!(
            vcs(&repo, None, &["conflicts"]).unwrap(),
            "main: no conflicts\nother: 1 file would conflict\n  kept.txt"
        );
        let json = vcs(&repo, None, &["conflicts", "--json"]).unwrap();
        let rows: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(rows[1]["with"], "other");
        assert_eq!(rows[1]["files"][0], "kept.txt");
    }
    #[test]
    fn sync_and_land_say_what_they_did() {
        let repo = Repo::new("cli-land");
        let work = repo.worktree("work");
        repo.write("new.txt", "from main\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "base moves"]);
        std::fs::write(work.join("mine.txt"), "mine\n").unwrap();
        Repo::git_in(&work, &["add", "-A"]);
        Repo::git_in(&work, &["commit", "-qm", "my work"]);
        let said = vcs(&repo, None, &["--env", "work", "sync", "--onto", "main"]).unwrap();
        assert!(
            said.starts_with("synced onto main; this is entry "),
            "{said}"
        );
        assert_eq!(
            vcs(&repo, None, &["--env", "work", "sync", "--onto", "main"]).unwrap(),
            "already on main: nothing to sync"
        );
        let said = vcs(&repo, None, &["land", "work"]).unwrap();
        assert!(said.starts_with("landed work; this is entry "), "{said}");
        assert!(said.contains("arakun check"));
        let json = vcs(&repo, None, &["land", "work", "--json"]).unwrap();
        let again: Outcome = serde_json::from_str(&json).unwrap();
        assert!(again.up_to_date);
        assert!(vcs(&repo, None, &["land"]).is_err());
        assert!(vcs(&repo, None, &["sync", "extra"]).is_err());
    }
    #[test]
    fn share_turns_sharing_on_and_off() {
        let repo = Repo::new("cli-share");
        assert!(
            vcs(&repo, None, &["share"])
                .unwrap()
                .contains("stay in this repository")
        );
        assert!(
            vcs(&repo, None, &["share", "on"])
                .unwrap()
                .contains("go to the remote")
        );
        assert_eq!(
            vcs(&repo, None, &["share", "--json"]).unwrap(),
            r#"{"share":true}"#
        );
        assert_eq!(
            repo.git(&["config", "--get", "arakun.shareAuthorship"]),
            "true"
        );
        vcs(&repo, None, &["share", "off"]).unwrap();
        assert_eq!(
            vcs(&repo, None, &["share", "--json"]).unwrap(),
            r#"{"share":false}"#
        );
        assert!(vcs(&repo, None, &["share", "maybe"]).is_err());
    }

    /// An entry with every field, of each kind; the first has only what all have.
    fn entries() -> Vec<Entry> {
        let state = |full: bool| history::State {
            head: full.then(|| "c0ffee".into()),
            branch: full.then(|| "main".into()),
            checkpoint: full.then(|| "f00d".into()),
        };
        let kinds = [
            Kind::Turn,
            Kind::Git,
            Kind::Edit,
            Kind::Restore,
            Kind::Undo,
            Kind::Sync,
            Kind::Land,
            Kind::Named,
        ];
        let entry = |(i, kind)| {
            let full = i > 0;
            Entry {
                n: 1,
                at: 1,
                kind,
                who: Who {
                    session: full.then(|| "1a2b".into()),
                    turn: full.then_some(1),
                    agent: full.then(|| "claude".into()),
                    model: full.then(|| "opus".into()),
                },
                before: state(full),
                after: state(full),
                commits: Vec::from_iter(full.then(|| "c0ffee".into())),
                files: 1,
                shared: full,
                name: full.then(|| "before the mess".into()),
                undoes: full.then_some(1),
            }
        };
        kinds.into_iter().enumerate().map(entry).collect()
    }

    #[test]
    fn json_shape_of_the_history() {
        let repo = Repo::new("cli-shape-history");
        let n = turn(&repo, "s1", || repo.write("kept.txt", "changed\n"));
        let json = |args: &[&str]| -> serde_json::Value {
            let args = [args, &["--json"]].concat();
            serde_json::from_str(&vcs(&repo, None, &args).unwrap()).unwrap()
        };
        let shown = json(&["show", &n.to_string()]);
        // The page says `log` prints a list of the `entry` in `show`.
        assert_eq!(json(&["log"])[0], shown["entry"]);
        let every = entries().into_iter().map(|e| {
            let mut one = shown.clone();
            one["entry"] = json!(e);
            one
        });
        Shape::new("arakun vcs show --json", every.chain([shown.clone()]))
            .words(&["entry.kind"])
            .check();

        let made = json(&["checkpoint", "before the mess"]);
        Shape::new("arakun vcs checkpoint --json", [made]).check();
        let mut one = checkpoint::list(&repo.0).remove(0);
        let mut listed = json(&["checkpoints"]);
        let kinds = [
            None,
            Some(Cp::TurnStart),
            Some(Cp::TurnEnd),
            Some(Cp::Named),
            Some(Cp::BeforeRestore),
            Some(Cp::Seen),
        ];
        for kind in kinds {
            one.kind = kind;
            listed.as_array_mut().unwrap().push(checkpoint_json(&one));
        }
        Shape::new("arakun vcs checkpoints --json", [listed])
            .words(&["[].kind"])
            .check();
        Shape::new("arakun vcs share --json", [json(&["share"])]).check();

        // The page says `restore` prints what `undo` does.
        let restored = json(&["restore", &n.to_string()]);
        let undone = json(&["undo", &n.to_string()]);
        let all = |done: &serde_json::Value| {
            let keys = done.as_object().unwrap().keys();
            keys.cloned().collect::<Vec<_>>()
        };
        assert_eq!(all(&restored), all(&undone));
        let mut done = Done {
            entry: None,
            plan: restore::Plan {
                target: "f00d".into(),
                write: vec!["a.txt".into()],
                delete: vec!["b.txt".into()],
                left_out: vec!["big.bin".into()],
            },
            skipped: vec!["c.txt".into()],
            pushed: true,
            kept: Some(4),
        };
        let mut samples = vec![undone, done_json(&done)];
        for entry in entries() {
            done.entry = Some(entry);
            samples.push(done_json(&done));
        }
        Shape::new("arakun vcs undo --json", samples)
            .words(&["entry.kind"])
            .check();
    }

    #[test]
    fn json_shape_of_who_wrote_the_lines() {
        let repo = Repo::new("cli-shape-blame");
        turn(&repo, "session-one", || {
            repo.write("kept.txt", "a\nby the agent\n");
            repo.git(&["commit", "-qam", "one line"]);
        });
        repo.write("kept.txt", "a\nby the agent\nnot yet\n");
        let json = |args: &[&str]| -> serde_json::Value {
            let args = [args, &["--json"]].concat();
            serde_json::from_str(&vcs(&repo, None, &args).unwrap()).unwrap()
        };
        let person = line_json(&authorship::Line {
            n: 1,
            commit: None,
            writer: Writer::Person("Kim".into()),
            text: "by a person".into(),
        });
        let blamed = [json(&["blame", "kept.txt"]), json!([person])];
        Shape::new("arakun vcs blame --json", blamed)
            .words(&["[].writer"])
            .check();
        Shape::new("arakun vcs stats --json", [json(&["stats", "HEAD"])]).check();
    }

    #[test]
    fn json_shape_of_conflicts_sync_and_land() {
        let repo = Repo::new("cli-shape-land");
        let other = repo.worktree("other");
        std::fs::write(other.join("kept.txt"), "theirs\nb\n").unwrap();
        vcs(&repo, None, &["--env", "other", "checkpoint", "theirs"]).unwrap();
        repo.write("kept.txt", "mine\nb\n");
        let json = |args: &[&str]| -> serde_json::Value {
            let args = [args, &["--json"]].concat();
            serde_json::from_str(&vcs(&repo, None, &args).unwrap()).unwrap()
        };
        Shape::new("arakun vcs conflicts --json", [json(&["conflicts"])]).check();

        repo.git(&["commit", "-qam", "mine"]);

        // The page says `land` prints what `sync` does.
        let all = json!(Outcome {
            with: vec!["main".into()],
            entry: Some(3),
            up_to_date: false,
            conflicts: vec!["kept.txt".into()],
            started: true,
            stopped_at: Some("other".into()),
            not_landed: vec!["third".into()],
            uncommitted: vec!["fourth".into()],
            kept: Some(4),
            prompt: Some("Resolve it".into()),
        });
        let landed = json(&["land", "other"]);
        let synced = json(&["--env", "other", "sync", "--onto", "main"]);
        Shape::new("arakun vcs sync --json", [all, landed, synced]).check();
    }
}
