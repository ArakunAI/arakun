//! `arakun bot automation …` and `arakun bot watch-pr`: how a bot sets up
//! what it does later. They change `automations.json`; the open Arakun reads
//! it every few seconds and starts what is asked for.

use std::path::Path;

use super::automation::{Automation, Automations, Run, RunsIn, State, Why};
use super::cli::{Args, Fail, error, usage};
use super::cron::Cron;
use super::event::{Kind, Trigger, parse_subject};
use super::record::Bot;
use super::store;
use crate::schedule::{self, Schedule};

/// How long `watch-pr` waits before it wakes the bot anyway.
const WATCH_SECS: u64 = 2 * 60 * 60;
/// The furthest a deadline may be.
const BY_MAX: u64 = 366 * 24 * 60 * 60;

pub(super) fn run(
    root: &Path,
    bot: &Bot,
    words: &[&str],
    a: &Args,
    now: u64,
) -> Result<String, Fail> {
    let file = store::automations(root, &bot.id);
    // Finds the automation `who` and runs `f` on it under the file's lock.
    let edit = |who: &str,
                f: &mut dyn FnMut(&mut Automations, u32) -> Result<String, Fail>|
     -> Result<String, Fail> {
        file.edit(|all| {
            let out = match all.find(who).map(|x| x.id) {
                Some(id) => f(all, id),
                None => Err(error(format!("there is no automation {who}"))),
            };
            (out.is_ok(), out)
        })
        .map_err(|e| error(format!("could not save the automations: {e}")))?
    };
    match words {
        ["trigger-options"] => Ok(trigger_options()),
        ["create"] => {
            let mut new = Automation::new(
                a.get("--name").unwrap_or(""),
                a.get("--prompt").unwrap_or(""),
                now,
            );
            fill(&mut new, a, bot.linear().is_some(), now)?;
            add(root, bot, new, now)
        }
        ["list" | "ls"] => {
            let all = file.load();
            if all.list.is_empty() {
                return Ok("no automations yet: arakun bot automation create".into());
            }
            let mut rows: Vec<String> = all.list.iter().map(|x| row(x, bot, now)).collect();
            if all.list.iter().any(|x| !x.on.is_empty())
                && let Some(p) = store::github(root).load().problem
            {
                rows.push(format!("GitHub could not be read the last time: {p}"));
            }
            Ok(rows.join("\n"))
        }
        ["show", who] => {
            let all = file.load();
            let x = all
                .find(who)
                .ok_or_else(|| error(format!("there is no automation {who}")))?;
            Ok(detail(x, &all, bot, now))
        }
        ["update", who] => {
            let mut wrong = None;
            edit(who, &mut |all, id| {
                all.update(id, now, |x| {
                    if let Some(name) = a.get("--name") {
                        x.name = name.trim().to_string();
                    }
                    if let Some(prompt) = a.get("--prompt") {
                        x.prompt = prompt.trim().to_string();
                    }
                    wrong = fill(x, a, bot.linear().is_some(), now).err();
                })
                .map_err(error)?;
                if let Some(e) = wrong.take() {
                    return Err(e);
                }
                Ok(all.get(id).map(|x| row(x, bot, now)).unwrap_or_default())
            })
        }
        [word @ ("on" | "off"), who] => edit(who, &mut |all, id| {
            all.update(id, now, |x| x.enabled = *word == "on")
                .map_err(error)?;
            Ok(String::new())
        }),
        ["delete", who] => edit(who, &mut |all, id| {
            all.remove(id);
            Ok(String::new())
        }),
        ["run", who] => {
            if !bot.active {
                return Err(error(format!("{} is paused; turn it on first", bot.name)));
            }
            edit(who, &mut |all, id| {
                all.update(id, now, |x| x.run_now = true).map_err(error)?;
                Ok("it starts in a few seconds, if Arakun is open".into())
            })
        }
        ["runs"] => Ok(runs(&file.load(), None, now)),
        ["runs", who] => {
            let all = file.load();
            // One that is gone, as a wait is after its run, keeps its number.
            let id = all
                .find(who)
                .map(|x| x.id)
                .or_else(|| who.trim_start_matches('#').parse().ok())
                .ok_or_else(|| error(format!("there is no automation {who}")))?;
            Ok(runs(&all, Some(id), now))
        }
        ["cancel", run] => {
            let id: u32 = run
                .parse()
                .map_err(|_| usage(format!("{run} is not a run number")))?;
            file.edit(|all| {
                let found = all
                    .runs
                    .iter_mut()
                    .find(|r| r.id == id && r.state == State::Running);
                match found {
                    Some(r) => {
                        r.cancel = true;
                        (true, Ok(String::new()))
                    }
                    None => (false, Err(error(format!("run {id} is not going on")))),
                }
            })
            .map_err(|e| error(format!("could not save the automations: {e}")))?
        }
        [] => Err(usage("automation needs a command")),
        [w, ..] => Err(usage(format!("unknown automation command {w}"))),
    }
}

/// `arakun bot watch-pr <owner/repo#n>`: a wait on the first thing that
/// happens to one pull request, or its deadline.
pub(super) fn watch_pr(
    root: &Path,
    bot: &Bot,
    pr: &str,
    a: &Args,
    now: u64,
) -> Result<String, Fail> {
    let (repo, number) = parse_subject(pr).ok_or_else(|| {
        usage(format!(
            "{pr} is not a pull request: owner/repo#41 or its link"
        ))
    })?;
    let subject = format!("{repo}#{number}");
    let fresh = format!(
        "read {subject} fresh with gh (state, mergeable, checks, unresolved review threads)"
    );
    let prompt = match a.get("--prompt") {
        Some(p) => format!("{p}\n\nWhatever woke you, {fresh} before you act."),
        None => format!("Pull request {subject}: {fresh}, then say what it needs next."),
    };
    let name = a
        .get("--name")
        .map_or_else(|| format!("Watch {subject}"), String::from);
    let mut new = Automation::new(&name, &prompt, now);
    new.on = [
        Kind::CiFinished,
        Kind::CiFailed,
        Kind::PrConflicted,
        Kind::PrMerged,
        Kind::PrClosed,
        Kind::Review,
        Kind::ReviewComment,
        Kind::Comment,
    ]
    .map(|k| Trigger {
        subject: Some(subject.clone()),
        ..Trigger::new(k)
    })
    .to_vec();
    new.once = true;
    new.by = Some(match a.get("--by") {
        Some(by) => time(by, now)?,
        None => now + WATCH_SECS,
    });
    if let Some(w) = a.get("--runs-in") {
        new.runs_in = runs_in(w)?;
    }
    add(root, bot, new, now)
}

fn add(root: &Path, bot: &Bot, new: Automation, now: u64) -> Result<String, Fail> {
    store::automations(root, &bot.id)
        .edit(|all| {
            let out = all.add(new, now).map_err(error).map(|id| {
                let x = all.get(id).map(|x| row(x, bot, now)).unwrap_or_default();
                format!("{x}\nIt runs only while Arakun is open on this computer.")
            });
            (out.is_ok(), out)
        })
        .map_err(|e| error(format!("could not save the automations: {e}")))?
}

/// Puts what the flags say into `x`, leaving the rest. `linear`: whether the
/// bot is connected to it.
fn fill(x: &mut Automation, a: &Args, linear: bool, now: u64) -> Result<(), Fail> {
    if a.has("--no-schedule") {
        x.schedule = None;
    }
    if let Some(cron) = cron(a)? {
        x.schedule = Some(cron);
    }
    if a.has("--no-events") {
        x.on.clear();
    }
    let on = a.all_of("--on");
    if !on.is_empty() {
        x.on = on
            .iter()
            .map(|r| Trigger::parse(r).map_err(usage))
            .collect::<Result<_, _>>()?;
        if !linear && x.on.iter().any(|t| t.event.is_linear()) {
            return Err(error(
                "Linear is not connected to this bot, so its events would never come: the person connects it first",
            ));
        }
    }
    if a.has("--no-precheck") {
        x.precheck = None;
    }
    if let Some(c) = a.get("--precheck") {
        x.precheck = Some(c.trim().to_string()).filter(|c| !c.is_empty());
    }
    if let Some(w) = a.get("--runs-in") {
        x.runs_in = runs_in(w)?;
    }
    x.once |= a.has("--once");
    if let Some(by) = a.get("--by") {
        x.by = Some(time(by, now)?);
    }
    if a.has("--off") {
        x.enabled = false;
    }
    Ok(())
}

fn runs_in(w: &str) -> Result<RunsIn, Fail> {
    match w {
        "home" => Ok(RunsIn::Home),
        "new" => Ok(RunsIn::New),
        _ => Err(usage(format!("--runs-in is home or new, not {w}"))),
    }
}

/// The schedule of `--cron`, or of `--every` with `--at`.
fn cron(a: &Args) -> Result<Option<Cron>, Fail> {
    if let Some(line) = a.get("--cron") {
        if a.get("--every").is_some() {
            return Err(usage("use --cron or --every, not both"));
        }
        return Cron::parse(line).map(Some).map_err(usage);
    }
    let at = a.get("--at");
    let Some(every) = a.get("--every") else {
        return match at {
            Some(_) => Err(usage("--at goes with --every")),
            None => Ok(None),
        };
    };
    let every = every.to_lowercase();
    if every == "hour" {
        let minute = match at {
            Some(m) => m
                .trim_start_matches(':')
                .parse()
                .ok()
                .filter(|m| *m < 60)
                .ok_or_else(|| usage(format!("every hour, --at is a minute (:15), not {m}")))?,
            None => 0,
        };
        return Ok(Cron::from_schedule(Schedule::Hourly { minute }));
    }
    let at = at.ok_or_else(|| usage(format!("every {every} needs --at <HH:MM>")))?;
    let (hour, minute) = schedule::parse_time(at)
        .ok_or_else(|| usage(format!("{at} is not a time (HH:MM, 24 hours)")))?;
    let schedule = match every.as_str() {
        "day" => Schedule::Daily { hour, minute },
        "weekday" => Schedule::Weekdays { hour, minute },
        name => {
            let day = schedule::WEEKDAYS
                .iter()
                .position(|d| {
                    d.eq_ignore_ascii_case(name)
                        || (name.len() == 3 && d.to_lowercase().starts_with(name))
                })
                .ok_or_else(|| {
                    usage(format!(
                        "--every is hour, day, weekday or a day's name, not {name}"
                    ))
                })?;
            Schedule::Weekly {
                day: day as u8,
                hour,
                minute,
            }
        }
    };
    Ok(Cron::from_schedule(schedule))
}

/// A time to come: `45m`, `1h30m`, `2d`, `17:00` (the next one),
/// `2026-12-24 09:00` in local time, or an ISO time with its zone.
fn time(s: &str, now: u64) -> Result<u64, Fail> {
    let bad = || {
        usage(format!(
            "{s} is not a time: 45m, 2h, 3d, 17:00, \"2026-12-24 09:00\" or an ISO time"
        ))
    };
    let s = s.trim();
    let at = if let Some(secs) = length(s) {
        now + secs
    } else if let Some((hour, minute)) = schedule::parse_time(s) {
        Cron::from_schedule(Schedule::Daily { hour, minute })
            .and_then(|c| c.next_after(now))
            .ok_or_else(bad)?
    } else if let Some(t) = local(s) {
        t
    } else {
        crate::when::parse_iso(s).ok_or_else(bad)?
    };
    if at > now + BY_MAX {
        return Err(usage("a deadline is at most a year away"));
    }
    Ok(at)
}

/// Seconds in `1h30m`: numbers with `d`, `h` or `m`, at least a minute.
fn length(s: &str) -> Option<u64> {
    let (mut total, mut n) = (0u64, None::<u64>);
    for c in s.chars() {
        if let Some(d) = c.to_digit(10) {
            n = Some(n.unwrap_or(0).checked_mul(10)?.checked_add(d.into())?);
            continue;
        }
        let unit = match c.to_ascii_lowercase() {
            'd' => 24 * 60 * 60,
            'h' => 60 * 60,
            'm' => 60,
            _ => return None,
        };
        total = total.checked_add(n.take()?.checked_mul(unit)?)?;
    }
    (n.is_none() && total > 0 && total <= BY_MAX * 2).then_some(total)
}

/// `2026-12-24 09:00`, with a space or a `T`, in local time.
fn local(s: &str) -> Option<u64> {
    let (day, time) = s.split_once([' ', 'T'])?;
    // Seconds may be written; a zone may not, that is `parse_iso`'s.
    let time = match time.len() {
        8 => time.get(..5)?,
        _ => time,
    };
    let (hour, minute) = schedule::parse_time(time)?;
    let mut parts = day.split('-').map(|p| p.parse::<i32>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let at = crate::platform::from_local(y, m - 1, d, hour.into(), minute.into())?;
    // 31 February rolls over into March; it was not meant.
    (crate::platform::local_time(at)?.day == d).then_some(at)
}

/// A schedule in the command's own English, as `create` takes it.
fn every(s: Schedule) -> String {
    match s {
        Schedule::Manual => "by hand".into(),
        Schedule::Hourly { minute } => format!("every hour at :{minute:02}"),
        Schedule::Daily { hour, minute } => format!("every day at {hour:02}:{minute:02}"),
        Schedule::Weekdays { hour, minute } => {
            format!("every weekday at {hour:02}:{minute:02}")
        }
        Schedule::Weekly { day, hour, minute } => format!(
            "every {} at {hour:02}:{minute:02}",
            schedule::WEEKDAYS[usize::from(day) % 7]
        ),
        // `Cron::schedule` names none of the others.
        other => other.describe(),
    }
}

fn when_words(x: &Automation) -> String {
    let mut parts = Vec::new();
    if let Some(s) = &x.schedule {
        parts.push(match s.schedule() {
            Some(usual) => format!("{} ({})", every(usual), s.text()),
            None => format!("cron {}", s.text()),
        });
    }
    if x.on.len() > 2 {
        parts.push(format!("on {} events", x.on.len()));
    } else {
        parts.extend(x.on.iter().map(|t| format!("on {}", t.describe())));
    }
    if x.once {
        parts.insert(0, "once".into());
    }
    parts.join(" · ")
}

fn row(x: &Automation, bot: &Bot, now: u64) -> String {
    let mut line = format!("{}  {}  {}", x.id, x.name, when_words(x));
    if !bot.active {
        line += "  (the bot is paused)";
    } else if !x.enabled {
        line += "  (off)";
    } else if let Some(at) = x.next_run(now) {
        line += &format!("  next {}", schedule::when(at, now));
    }
    line
}

fn detail(x: &Automation, all: &Automations, bot: &Bot, now: u64) -> String {
    let mut out = vec![row(x, bot, now)];
    if x.on.len() > 2 {
        out.extend(x.on.iter().map(|t| format!("on: {}", t.describe())));
    }
    out.push(format!(
        "runs in: {}",
        match x.runs_in {
            RunsIn::Home => "home (its Home Chat)",
            RunsIn::New => "new (a new chat each time)",
        }
    ));
    if let Some(c) = &x.precheck {
        out.push(format!("precheck: {c}"));
    }
    out.push(format!("prompt: {}", x.prompt));
    let last: Vec<String> = all
        .runs
        .iter()
        .rev()
        .filter(|r| r.automation == x.id)
        .take(5)
        .map(|r| format!("  {}", run_row(r, now)))
        .collect();
    if !last.is_empty() {
        out.push("last runs:".into());
        out.extend(last);
    }
    out.join("\n")
}

fn run_row(r: &Run, now: u64) -> String {
    let why = match r.why {
        Why::Schedule => "schedule",
        Why::Event => r.about.as_deref().unwrap_or("event"),
        Why::Deadline => "deadline",
        Why::Hand => "run now",
    };
    let mut line = format!(
        "{}  {}  {}  {why}",
        r.id,
        schedule::when(r.started, now),
        r.state.word()
    );
    if let Some(why) = &r.reason {
        line += &format!("  {}", why.says());
    }
    line
}

fn runs(all: &Automations, of: Option<u32>, now: u64) -> String {
    let rows: Vec<String> = all
        .runs
        .iter()
        .rev()
        .filter(|r| of.is_none_or(|id| r.automation == id))
        .take(30)
        .map(|r| match of {
            Some(_) => run_row(r, now),
            None => format!("{}  ({})", run_row(r, now), r.name),
        })
        .collect();
    if rows.is_empty() {
        "no runs yet".into()
    } else {
        rows.join("\n")
    }
}

fn trigger_options() -> String {
    let mut out = vec!["events (--on \"<event> [filter=value]…\"):".to_string()];
    for k in Kind::ALL {
        out.push(format!("  {:<24} {}", k.name(), k.says()));
    }
    out.push(
        "filters:
  in=<owner/repo,…>        only these repositories; on linear, teams by key (ARK)
  subject=<owner/repo#n>   one pull request or issue; on linear, ARK-41
  text=\"<words>\"           its title or text has them
  label=<label>            it has this label
  author=<login,…>         only pull requests and issues they opened; author=me is the
                           person's own, and on linear also what is assigned to them
  from=<login,…>           only what they do; from=me on pr_opened is the person's own
What the person writes, pushes or opens starts nothing, since you work on GitHub and in Linear
as them; merges, closes, conflicts, checks and assignments always count. A pull request from a
fork whose author can't write to the repository starts nothing until it is merged, unless
subject= or author= names it: do that only when the person asked for that one. The linear
events need Linear connected to you."
            .into(),
    );
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::super::cli;
    use super::*;
    use std::path::PathBuf;

    /// 2026-12-23 10:07, local time.
    fn now() -> u64 {
        crate::platform::from_local(2026, 11, 23, 10, 7).unwrap()
    }

    fn pip(name: &str) -> PathBuf {
        let t = crate::stored::tests::scratch(&format!("bots-automation-cli-{name}"));
        store::create(t.as_path(), "Pip", "", 1).unwrap();
        t
    }

    fn go(root: &Path, args: &[&str]) -> Result<String, Fail> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        cli::run(&args, root, Some("pip"), now())
    }

    fn create(root: &Path, name: &str, rest: &[&str]) -> Result<String, Fail> {
        let mut args = vec!["automation", "create", "--name", name, "--prompt", "do it"];
        args.extend(rest);
        go(root, &args)
    }

    #[test]
    fn each_way_to_say_when() {
        let t = pip("when");
        let r = t.as_path();
        for (i, (flags, line)) in [
            (vec!["--every", "hour"], "0 * * * *"),
            (vec!["--every", "hour", "--at", ":15"], "15 * * * *"),
            (vec!["--every", "day", "--at", "9:30"], "30 9 * * *"),
            (vec!["--every", "weekday", "--at", "09:00"], "0 9 * * 1-5"),
            (vec!["--every", "Friday", "--at", "17:00"], "0 17 * * 5"),
            (vec!["--every", "fri", "--at", "17:00"], "0 17 * * 5"),
            (vec!["--cron", "*/20 9-17 * * *"], "*/20 9-17 * * *"),
        ]
        .into_iter()
        .enumerate()
        {
            create(r, &format!("a{i}"), &flags).unwrap();
            let all = store::automations(r, "pip").load();
            let cron = all.list[i].schedule.as_ref().unwrap();
            assert_eq!(cron.text(), line);
        }
        for flags in [
            &["--every", "day"][..],
            &["--every", "someday", "--at", "9:00"],
            &["--every", "day", "--at", "25:00"],
            &["--every", "hour", "--at", "61"],
            &["--at", "9:00"],
            &["--every", "day", "--at", "9:00", "--cron", "* * * * *"],
            &["--cron", "nope"],
            &["--on", "github.party"],
            &["--every", "hour", "--runs-in", "space"],
            &["--once", "--by", "someday"],
            &["--once", "--by", "2d", "--every", "hour"],
            &[],
        ] {
            assert!(create(r, "bad", flags).is_err(), "{flags:?}");
        }
        assert_eq!(store::automations(r, "pip").load().list.len(), 7);
    }

    #[test]
    fn times_to_come_are_read() {
        let n = now();
        let at = |d, h, m| crate::platform::from_local(2026, 11, d, h, m).unwrap();
        assert_eq!(time("45m", n), Ok(n + 45 * 60));
        assert_eq!(time("1h30m", n), Ok(n + 90 * 60));
        assert_eq!(time("3d", n), Ok(n + 3 * 86_400));
        assert_eq!(time("17:00", n), Ok(at(23, 17, 0)));
        assert_eq!(time("09:00", n), Ok(at(24, 9, 0)));
        assert_eq!(time("2026-12-25 08:30", n), Ok(at(25, 8, 30)));
        assert_eq!(time("2026-12-25T08:30", n), Ok(at(25, 8, 30)));
        assert_eq!(time("2026-12-25T08:30:00", n), Ok(at(25, 8, 30)));
        assert_eq!(time("2026-12-25T08:30:00Z", n), Ok(1_798_187_400));
        for s in [
            "",
            "h",
            "5",
            "0m",
            "5x",
            "2026-13-01 09:00",
            "2026-02-31 09:00",
            "2y",
        ] {
            assert!(time(s, n).is_err(), "{s}");
        }
        assert!(time("400d", n).is_err());
    }

    #[test]
    fn a_bot_keeps_its_automations_from_the_command_line() {
        let t = pip("keeps");
        let r = t.as_path();
        let made = create(r, "Queue", &["--every", "weekday", "--at", "09:00"]).unwrap();
        assert!(
            made.starts_with("1  Queue  every weekday at 09:00 (0 9 * * 1-5)"),
            "{made}"
        );
        assert!(made.contains("next tomorrow 09:00"), "{made}");
        assert!(made.contains("only while Arakun is open"));
        go(
            r,
            &[
                "automation",
                "update",
                "queue",
                "--on",
                "ci_failed in=a/b",
                "--no-schedule",
            ],
        )
        .unwrap();
        let list = go(r, &["automation", "list"]).unwrap();
        assert_eq!(list, "1  Queue  on github.ci_failed in=a/b");
        go(r, &["automation", "off", "1"]).unwrap();
        assert!(go(r, &["automation", "ls"]).unwrap().ends_with("(off)"));
        go(r, &["automation", "on", "1"]).unwrap();
        assert!(
            go(r, &["automation", "run", "1"])
                .unwrap()
                .contains("few seconds")
        );
        assert!(store::automations(r, "pip").load().list[0].run_now);
        assert_eq!(go(r, &["automation", "runs"]), Ok("no runs yet".into()));
        go(r, &["automation", "delete", "1"]).unwrap();
        assert!(go(r, &["automation", "show", "1"]).is_err());
    }

    #[test]
    fn a_wrong_update_changes_nothing() {
        let t = pip("wrong");
        let r = t.as_path();
        create(r, "Queue", &["--every", "hour"]).unwrap();
        let before = store::automations(r, "pip").load();
        for flags in [
            &["--name", "New", "--on", "github.party"][..],
            &["--name", "New", "--no-schedule"],
            &["--prompt", " "],
        ] {
            let mut args = vec!["automation", "update", "1"];
            args.extend(flags);
            assert!(go(r, &args).is_err(), "{flags:?}");
            assert_eq!(store::automations(r, "pip").load(), before);
        }
    }

    #[test]
    fn watching_a_pull_request_is_a_wait() {
        let t = pip("watch");
        let r = t.as_path();
        go(r, &["watch-pr", "https://github.com/a/b/pull/7"]).unwrap();
        go(
            r,
            &["watch-pr", "a/b#8", "--by", "1d", "--prompt", "Fix it"],
        )
        .unwrap();
        let all = store::automations(r, "pip").load();
        let (first, second) = (&all.list[0], &all.list[1]);
        assert!(first.once && first.by == Some(now() + WATCH_SECS));
        assert!(
            first
                .on
                .iter()
                .all(|t| t.subject.as_deref() == Some("a/b#7"))
        );
        assert_eq!(first.name, "Watch a/b#7");
        assert_eq!(second.by, Some(now() + 86_400));
        assert!(second.prompt.starts_with("Fix it\n"));
        assert!(second.prompt.contains("read a/b#8 fresh"));
        assert!(go(r, &["watch-pr", "7"]).is_err());
        assert!(
            go(r, &["watch-pr", "a/b#7"]).is_err(),
            "it is watched already"
        );
    }

    #[test]
    fn a_run_shows_in_the_history_and_can_be_canceled() {
        let t = pip("history");
        let r = t.as_path();
        create(r, "Queue", &["--every", "hour"]).unwrap();
        go(r, &["automation", "run", "1"]).unwrap();
        store::automations(r, "pip")
            .edit(|all| {
                all.take(&super::super::automation::Moment {
                    now: now(),
                    day_start: 0,
                    active: true,
                    limit: None,
                    home_busy: false,
                    plan_nearly_used: false,
                });
                (true, ())
            })
            .unwrap();
        assert_eq!(
            go(r, &["automation", "runs"]).unwrap(),
            "1  today 10:07  running  run now  (Queue)"
        );
        go(r, &["automation", "cancel", "1"]).unwrap();
        assert!(store::automations(r, "pip").load().runs[0].cancel);
        assert!(go(r, &["automation", "cancel", "9"]).is_err());
        assert!(
            go(r, &["automation", "show", "1"])
                .unwrap()
                .contains("last runs:")
        );
    }

    #[test]
    fn only_the_person_changes_the_limit() {
        let t = pip("limit");
        let r = t.as_path();
        let person = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            cli::run(&args, r, None, now())
        };
        assert!(go(r, &["limit", "500"]).is_err());
        person(&["limit", "5", "--bot", "pip"]).unwrap();
        assert_eq!(store::record(r, "pip").load().max_runs_a_day, Some(5));
        person(&["limit", "none", "--bot", "pip"]).unwrap();
        assert_eq!(store::record(r, "pip").load().max_runs_a_day, None);
        assert!(person(&["limit", "lots", "--bot", "pip"]).is_err());
    }

    #[test]
    fn every_event_is_offered() {
        let s = trigger_options();
        for k in Kind::ALL {
            assert!(s.contains(&format!("{} ", k.name())), "{}", k.name());
        }
    }
}
