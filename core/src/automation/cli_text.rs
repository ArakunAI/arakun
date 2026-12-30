//! What `arakun automation` prints: short lines for a terminal, the `--json`
//! shapes, and its exit codes. It stays English, as every command's replies.
//!
//! An automation on a paired server comes with the server's name as its place:
//! its id is then `build-box:7`, here and in what the person types. When two
//! servers have that name, the server's own id stands there: `3fa1b2c4d5e6:7`.

use serde_json::{Value, json};

use super::remote::{Listed, own_id};
use super::{Cause, MadeBy, Place, Repeat, Run, RunState, RunsIn};
use crate::schedule::when;

/// What `run` exits with once a run ended: 0 done, 1 failed or stopped, 2
/// skipped. None while it goes on.
pub fn exit_code(state: &RunState) -> Option<i32> {
    match state {
        RunState::Done => Some(0),
        RunState::Failed(_) | RunState::Stopped => Some(1),
        RunState::Skipped(_) => Some(2),
        RunState::Queued | RunState::Running | RunState::WaitingOnYou => None,
    }
}

/// `failed: Step 2: exit code 1`
pub fn state(state: &RunState) -> String {
    match state {
        RunState::Queued => "in line".into(),
        RunState::Running => "running".into(),
        RunState::WaitingOnYou => "waiting on you".into(),
        RunState::Done => "done".into(),
        RunState::Failed(why) => format!("failed: {why}"),
        RunState::Skipped(why) => format!("skipped: {}", why.describe()),
        RunState::Stopped => "stopped".into(),
    }
}

/// What `run` prints of a run: how it stands, and the session or terminal it
/// started last.
pub fn run(run: &Run) -> String {
    let started = run.steps.iter().rev().find_map(|s| {
        let session = s.session.as_ref().map(|id| format!(" (session {id})"));
        session.or_else(|| s.terminal.as_ref().map(|n| format!(" (terminal {n})")))
    });
    format!(
        "run {}: {}{}",
        own_id(run.id),
        state(&run.state),
        started.unwrap_or_default()
    )
}

/// The one automation `which` names among `found`, or what to say instead.
pub fn only<'a>(which: &str, found: &'a [Listed]) -> Result<&'a Listed, String> {
    match found {
        [one] => Ok(one),
        [] => Err(format!(
            "no automation is called `{which}`; `arakun automation list` shows them"
        )),
        _ => {
            let lines: Vec<String> = found
                .iter()
                .map(|e| format!("  {}  {}  {}", id(e), name(e), project(e)))
                .collect();
            Err(format!(
                "{} automations are called `{which}`; nothing was changed. Use the id of one:\n{}",
                found.len(),
                lines.join("\n")
            ))
        }
    }
}

/// What a person types to mean this one.
pub fn id(l: &Listed) -> String {
    let own = own_id(l.entry.automation.id);
    match &l.entry.automation.place {
        Place::ThisComputer => own.to_string(),
        Place::Server(name) => format!("{}:{own}", l.typed.as_ref().unwrap_or(name)),
    }
}

/// The name of its server, when its id doesn't say it.
fn server_name(l: &Listed) -> Option<&str> {
    match (&l.entry.automation.place, &l.typed) {
        (Place::Server(name), Some(_)) => Some(name),
        _ => None,
    }
}

fn name(l: &Listed) -> &str {
    l.entry.automation.name.trim()
}

fn project(l: &Listed) -> String {
    match &l.entry.automation.project {
        Some(path) => path.display().to_string(),
        None => "no project".into(),
    }
}

/// On, off, and when it runs next.
fn switch(l: &Listed, now: u64) -> String {
    match (l.entry.automation.on, l.next) {
        (false, _) if l.entry.memory.off_by_limit => "off: it ran too often in an hour".into(),
        (false, _) => "off".into(),
        (true, Some(next)) => format!("on, next {}", when(next, now)),
        (true, None) => "on".into(),
    }
}

/// That its server is out of reach, so the rest may have changed since.
fn stale(l: &Listed, now: u64) -> Option<String> {
    let at = l.stale?;
    Some(format!("can't be reached, as it stood {}", when(at, now)))
}

fn last(run: &Run, now: u64) -> String {
    format!("last {}: {}", when(run.started, now), state(&run.state))
}

/// One line for each: its id, name, trigger, switch and last run. `elsewhere`
/// is how many other projects have; None lists those of every project, each
/// with its own.
pub fn list(rows: &[(Listed, Option<&Run>)], elsewhere: Option<usize>, now: u64) -> String {
    let mut lines: Vec<String> = rows
        .iter()
        .map(|(e, run)| {
            let mut parts = vec![
                name(e).to_string(),
                e.entry.automation.trigger.describe(),
                switch(e, now),
            ];
            parts.extend(run.map(|r| last(r, now)));
            parts.extend(server_name(e).map(|name| format!("runs on {name}")));
            parts.extend(stale(e, now));
            parts.extend(elsewhere.is_none().then(|| project(e)));
            format!("{}  {}", id(e), parts.join(" · "))
        })
        .collect();
    if lines.is_empty() {
        lines.push("no automations here".into());
    }
    if let Some(more) = elsewhere.filter(|n| *n > 0) {
        lines.push(format!(
            "({more} more in other projects: arakun automation list --project <dir>)"
        ));
    }
    lines.join("\n")
}

/// Everything about one, its prompts and commands in full.
pub fn show(e: &Listed, last_run: Option<&Run>, now: u64) -> String {
    let a = &e.entry.automation;
    let mut lines = vec![format!("{}  {}", id(e), name(e))];
    let mut line = |label: &str, text: String| lines.push(format!("{label:<8} {text}"));
    line("when", a.trigger.describe());
    for (i, step) in a.steps.iter().enumerate() {
        line(if i == 0 { "do" } else { "then" }, step.describe());
    }
    line("runs in", runs_in(&a.runs_in));
    let on = match (&a.place, &e.typed) {
        (Place::ThisComputer, _) => "this computer".to_string(),
        (Place::Server(name), None) => name.clone(),
        (Place::Server(name), Some(id)) => format!("{name} ({id})"),
    };
    let on = std::iter::once(on).chain(stale(e, now));
    line("runs on", on.collect::<Vec<_>>().join(" · "));
    line("project", project(e));
    if a.repeat == Repeat::Once {
        line("repeats", "once".into());
    }
    line("is", switch(e, now));
    if let MadeBy::Session(id) = &a.made_by {
        line("made by", format!("session {id}"));
    }
    if let Some(run) = last_run {
        line(
            "last",
            format!("{}: {}", when(run.started, now), state(&run.state)),
        );
    }
    lines.join("\n")
}

fn runs_in(place: &RunsIn) -> String {
    match place {
        RunsIn::Main => "the main checkout".into(),
        RunsIn::Environment(path) => path.display().to_string(),
        RunsIn::NewEachTime => "a new environment each time".into(),
        RunsIn::PullRequest => "the pull request's environment".into(),
    }
}

/// One line for each run, newest first.
pub fn history(runs: &[&Run], now: u64) -> String {
    if runs.is_empty() {
        return "it has not run yet".into();
    }
    let lines: Vec<String> = runs
        .iter()
        .map(|r| {
            let mut parts = vec![when(r.started, now), cause(&r.cause), state(&r.state)];
            let ran = !matches!(r.state, RunState::Skipped(_));
            if let Some(ended) = r.ended.filter(|_| ran) {
                parts.push(took(ended.saturating_sub(r.started)));
            }
            format!("{}  {}", own_id(r.id), parts.join(" · "))
        })
        .collect();
    lines.join("\n")
}

fn cause(c: &Cause) -> String {
    match c {
        Cause::Schedule => "schedule".into(),
        Cause::ByHand => "by hand".into(),
        Cause::Command { session: None } => "a command".into(),
        Cause::Command { session: Some(id) } => format!("session {id}"),
        Cause::Event { line, .. } => line.clone(),
    }
}

/// `42s`, `4m 12s` or `1h 5m`.
fn took(secs: u64) -> String {
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// An automation for `--json`: as it is saved, with its trigger as a
/// sentence, its next time and its last run beside it.
pub fn entry_json(e: &Listed, last_run: Option<&Run>) -> Value {
    let mut v = json!(e.entry.automation);
    if e.entry.automation.place != Place::ThisComputer {
        // Its number alone would mean one of this computer.
        v["id"] = json!(id(e));
    }
    v["when"] = json!(e.entry.automation.trigger.describe());
    v["next"] = json!(e.next);
    v["stale_since"] = json!(e.stale);
    v["last_run"] = json!(last_run.map(run_json));
    v
}

/// What `list --json` prints.
pub fn list_json(rows: &[(Listed, Option<&Run>)]) -> Value {
    rows.iter().map(|(e, run)| entry_json(e, *run)).collect()
}

/// What `history --json` prints.
pub fn history_json(runs: &[&Run]) -> Value {
    runs.iter().map(|r| run_json(r)).collect()
}

/// A run for `--json`: as it is saved, with its state in the words `run`
/// prints and what `run --wait` exits with.
pub fn run_json(r: &Run) -> Value {
    let mut v = json!(r);
    v["says"] = json!(state(&r.state));
    v["exit"] = json!(exit_code(&r.state));
    v
}

/// The line after a change was saved: `added 12  Tests · By hand · on`.
pub fn saved(verb: &str, e: &Listed, now: u64) -> String {
    format!(
        "{verb} {}  {} · {} · {}",
        id(e),
        name(e),
        e.entry.automation.trigger.describe(),
        switch(e, now)
    )
}

#[cfg(test)]
mod tests {
    use super::super::remote::id_here;
    use super::super::{Automation, Entry, Memory, Skip, Step, StepRun, StepState, Trigger};
    use super::*;
    use crate::json_shape::Shape;
    use crate::schedule::Schedule;

    const NOW: u64 = 1_798_400_000;

    fn entry(id: u64, project: &str) -> Listed {
        let entry = Entry {
            automation: Automation {
                id,
                name: "Morning brief".into(),
                trigger: Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
                steps: vec![
                    Step::Agent {
                        prompt: "What waits on me?\nBe short.".into(),
                        agent: None,
                        model: None,
                    },
                    Step::Run {
                        command: "make report".into(),
                    },
                ],
                project: Some(project.into()),
                made: NOW,
                ..Default::default()
            },
            memory: Memory::made(NOW),
        };
        Listed {
            next: entry.next(),
            entry,
            ..Default::default()
        }
    }

    /// Number 7 of the server the person calls build-box.
    fn on_server() -> Listed {
        let mut e = entry(id_here(0, 7).unwrap(), "/p");
        e.entry.automation.place = Place::Server("build-box".into());
        e
    }

    fn ran(state: RunState) -> Run {
        let mut run = Run::new(31, &entry(7, "/p").entry.automation, Cause::Schedule, NOW);
        run.state = state;
        run.ended = Some(NOW + 252);
        run
    }

    #[test]
    fn a_run_exits_with_how_it_ended() {
        for (state, code) in [
            (RunState::Done, Some(0)),
            (RunState::Failed("Step 1: exit code 1".into()), Some(1)),
            (RunState::Stopped, Some(1)),
            (RunState::Skipped(Skip::StillRunning), Some(2)),
            (RunState::Queued, None),
            (RunState::Running, None),
            (RunState::WaitingOnYou, None),
        ] {
            assert_eq!(exit_code(&state), code, "{state:?}");
        }
    }

    #[test]
    fn a_run_says_how_it_stands_and_what_it_started() {
        let mut r = ran(RunState::Failed("Step 2: exit code 1".into()));
        assert_eq!(run(&r), "run 31: failed: Step 2: exit code 1");
        r.steps[0] = StepRun {
            state: StepState::Done,
            session: Some("1a2b".into()),
            ..Default::default()
        };
        assert!(run(&r).ends_with("(session 1a2b)"));
        r.steps[1].terminal = Some("3".into());
        assert!(run(&r).ends_with("(terminal 3)"));
    }

    #[test]
    fn a_name_two_have_lists_both_and_picks_none() {
        let (a, b) = (entry(3, "/code/a"), entry(9, "/code/b"));
        let one = [a.clone()];
        assert_eq!(only("Morning brief", &one), Ok(&a));
        let two = only("Morning brief", &[a, b, on_server()]).unwrap_err();
        assert!(two.contains("\n  build-box:7  Morning brief  /p"), "{two}");
        assert!(two.contains("nothing was changed"));
        assert!(two.contains("\n  3  Morning brief  /code/a"));
        assert!(two.contains("\n  9  Morning brief  /code/b"));
        assert!(only("Nope", &[]).unwrap_err().contains("`Nope`"));
    }

    #[test]
    fn the_list_has_a_line_for_each_and_counts_the_rest() {
        let (e, r) = (entry(7, "/p"), ran(RunState::Done));
        let text = list(&[(e.clone(), Some(&r))], Some(2), NOW);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("7  Morning brief · Weekdays at 09:00 · on, next "));
        assert!(lines[0].ends_with(": done"));
        assert!(!lines[0].contains("What waits on me"), "no prompt");
        assert!(lines[1].contains("2 more in other projects"));
        assert_eq!(list(&[], Some(0), NOW), "no automations here");
        assert!(list(&[(e.clone(), None)], None, NOW).ends_with(" · /p"));
        let mut off = e.clone();
        off.entry.automation.on = false;
        assert!(list(&[(off, None)], Some(0), NOW).ends_with(" · off"));
    }

    #[test]
    fn one_on_a_server_says_where_it_is_and_follows_its_clock() {
        let e = Listed {
            next: Some(NOW),
            ..on_server()
        };
        let text = list(&[(e.clone(), None)], Some(0), NOW);
        let next = when(NOW, NOW);
        assert!(text.starts_with("build-box:7  Morning brief"), "{text}");
        assert!(text.ends_with(&format!("on, next {next}")), "{text}");
        assert!(show(&e, None, NOW).contains("\nruns on  build-box\n"));
        assert!(show(&entry(7, "/p"), None, NOW).contains("\nruns on  this computer\n"));
        let v = entry_json(&e, None);
        assert_eq!((&v["id"], &v["next"]), (&json!("build-box:7"), &json!(NOW)));
        assert_eq!(v["place"]["server"], "build-box");
        let mut r = ran(RunState::Done);
        r.id = id_here(0, 31).unwrap();
        assert_eq!(run(&r), "run 31: done");
        assert!(history(&[&r], NOW).starts_with("31  "));
        let away = Listed {
            stale: Some(NOW),
            ..on_server()
        };
        let says = format!("can't be reached, as it stood {next}");
        assert!(list(&[(away.clone(), None)], Some(0), NOW).ends_with(&format!(" · {says}")));
        assert!(show(&away, None, NOW).contains(&format!("\nruns on  build-box · {says}\n")));
        assert_eq!(entry_json(&away, None)["stale_since"], NOW);
        assert_eq!(v["stale_since"], Value::Null);
        // The command asks by it how the run goes on.
        assert_eq!(run_json(&r)["id"], json!(r.id));
    }

    #[test]
    fn one_on_a_server_whose_name_another_has_goes_by_the_servers_id() {
        let mut e = on_server();
        e.typed = Some("c3".into());
        let text = list(&[(e.clone(), None)], Some(0), NOW);
        assert!(text.starts_with("c3:7  Morning brief · "), "{text}");
        assert!(text.ends_with(" · runs on build-box"), "{text}");
        assert!(show(&e, None, NOW).starts_with("c3:7  Morning brief\n"));
        assert!(show(&e, None, NOW).contains("\nruns on  build-box (c3)\n"));
        assert_eq!(entry_json(&e, None)["id"], "c3:7");
        assert!(saved("changed", &e, NOW).starts_with("changed c3:7  "));
        let two = only("Morning brief", &[e, on_server()]).unwrap_err();
        assert!(two.contains("\n  c3:7  Morning brief  /p"), "{two}");
    }

    #[test]
    fn show_has_every_step_in_full() {
        let text = show(&entry(7, "/p"), None, NOW);
        assert!(text.starts_with("7  Morning brief\nwhen     Weekdays at 09:00\n"));
        assert!(text.contains("\ndo       Ask an agent: What waits on me?\nBe short.\n"));
        assert!(text.contains("\nthen     Run `make report`\n"));
        assert!(text.contains("\nruns in  the main checkout\n"));
        assert!(!text.contains("made by"));
        let mut e = entry(7, "/p");
        e.entry.automation.made_by = MadeBy::Session("1a2b".into());
        assert!(show(&e, None, NOW).contains("made by  session 1a2b"));
    }

    #[test]
    fn history_says_when_why_how_and_how_long() {
        let done = ran(RunState::Done);
        let skipped = ran(RunState::Skipped(Skip::ArakunClosed));
        let text = history(&[&done, &skipped], NOW);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].ends_with(" · schedule · done · 4m 12s"), "{text}");
        assert!(
            lines[1].ends_with(" · schedule · skipped: Arakun was closed"),
            "{text}"
        );
        assert_eq!(history(&[], NOW), "it has not run yet");
        assert_eq!((took(42), took(3900)), ("42s".into(), "1h 5m".into()));
    }

    #[test]
    fn json_is_the_saved_shape_with_a_little_more() {
        let (e, r) = (entry(7, "/p"), ran(RunState::Done));
        let v = entry_json(&e, Some(&r));
        assert_eq!(v["id"], 7);
        assert_eq!(v["trigger"]["type"], "schedule");
        assert_eq!(v["when"], "Weekdays at 09:00");
        assert!(v["next"].as_u64().unwrap() > NOW);
        assert_eq!(v["last_run"]["state"], "done");
        assert_eq!(v["last_run"]["says"], "done");
        assert_eq!(v["last_run"]["exit"], 0);
        assert_eq!(entry_json(&e, None)["last_run"], Value::Null);
        let read: Run = serde_json::from_value(run_json(&r)).unwrap();
        assert_eq!(read, r, "the window's answer reads back as the run");
    }

    /// Every state a run can have, and every cause.
    fn runs() -> Vec<Run> {
        let states = [
            RunState::Queued,
            RunState::Running,
            RunState::WaitingOnYou,
            RunState::Done,
            RunState::Failed("Step 1: exit code 1".into()),
            RunState::Stopped,
            RunState::Skipped(Skip::ArakunClosed),
            RunState::Skipped(Skip::StillRunning),
            RunState::Skipped(Skip::UsageNearLimit),
            RunState::Skipped(Skip::EnvironmentGone),
            RunState::Skipped(Skip::StrangersFork(Some(64))),
            RunState::Skipped(Skip::StrangersFork(None)),
            RunState::Skipped(Skip::Unchecked(Some("offline".into()))),
            RunState::Skipped(Skip::Unchecked(None)),
            RunState::Skipped(Skip::Other("no agent".into())),
        ];
        let causes = [
            Cause::Schedule,
            Cause::ByHand,
            Cause::Command { session: None },
            Cause::Command {
                session: Some("1a2b".into()),
            },
            Cause::Event {
                key: "pull:o/r#64:opened".into(),
                line: "#64 opened".into(),
            },
        ];
        let steps = [
            StepState::NotStarted,
            StepState::Running,
            StepState::WaitingOnYou,
            StepState::Done,
            StepState::Failed("exit code 1".into()),
            StepState::Stopped,
        ];
        let mut runs: Vec<Run> = states.into_iter().map(ran).collect();
        for (run, cause) in runs.iter_mut().zip(causes) {
            run.cause = cause;
        }
        runs[0].ended = None;
        runs[0].steps = steps
            .into_iter()
            .map(|state| StepRun {
                state,
                ..Default::default()
            })
            .collect();
        runs[0].steps.push(StepRun {
            state: StepState::Done,
            session: Some("1a2b".into()),
            handed_over: vec!["9f8e".into()],
            terminal: Some("3".into()),
            exit_code: Some(0),
        });
        runs
    }

    #[test]
    fn json_shape_of_an_automation() {
        use super::super::{IfMissed, IfRunning, TellMe};
        use crate::schedule::Days;

        let schedules = [
            Schedule::Manual,
            Schedule::Hourly { minute: 5 },
            Schedule::Daily { hour: 9, minute: 0 },
            Schedule::Weekdays { hour: 9, minute: 0 },
            Schedule::Weekly {
                day: 1,
                hour: 9,
                minute: 0,
            },
            Schedule::Minutes { count: 30 },
            Schedule::Hours { count: 2 },
            Schedule::Days {
                days: Days::ALL,
                hour: 9,
                minute: 0,
            },
            Schedule::Monthly {
                day: 1,
                hour: 9,
                minute: 0,
            },
        ];
        let repo = || "o/r".to_string();
        let triggers = [
            Trigger::ByHand,
            Trigger::At { at: NOW },
            Trigger::PrChecksPass {
                repo: repo(),
                number: 64,
            },
            Trigger::PrMerged {
                repo: repo(),
                number: 64,
            },
            Trigger::SessionDone {
                id: "1a2b".into(),
                title: "Fix it".into(),
            },
            Trigger::CiFailed {
                branch: "main".into(),
                project: Some("/p".into()),
            },
            Trigger::CiFailed {
                branch: "main".into(),
                project: None,
            },
            Trigger::PrOpened {
                repo: repo(),
                by_others: true,
            },
            Trigger::ChecksFailOnMine { repo: repo() },
            Trigger::BranchMoves {
                repo: repo(),
                branch: Some("main".into()),
            },
            Trigger::BranchMoves {
                repo: repo(),
                branch: None,
            },
        ];
        let mut rows: Vec<Listed> = schedules
            .into_iter()
            .map(Trigger::Schedule)
            .chain(triggers)
            .map(|trigger| {
                let mut e = entry(7, "/p");
                e.entry.automation.trigger = trigger;
                e
            })
            .collect();
        let vary = |e: &mut Listed, change: &dyn Fn(&mut Automation)| {
            change(&mut e.entry.automation);
        };
        vary(&mut rows[0], &|a| {
            a.repeat = Repeat::Once;
            a.runs_in = RunsIn::Environment("/p/env".into());
            a.if_running = IfRunning::Wait;
            a.if_missed = IfMissed::RunOnce;
            a.tell_me = TellMe::Always;
            a.ends = Some(NOW);
            a.made_by = MadeBy::Session("1a2b".into());
            a.steps = vec![
                Step::Agent {
                    prompt: "Look".into(),
                    agent: Some("claude".into()),
                    model: Some("opus".into()),
                },
                Step::Notify { text: "Hi".into() },
                Step::Merge {
                    method: "squash".into(),
                },
            ];
        });
        vary(&mut rows[1], &|a| {
            a.runs_in = RunsIn::NewEachTime;
            a.tell_me = TellMe::Never;
            a.project = None;
        });
        vary(&mut rows[2], &|a| a.runs_in = RunsIn::PullRequest);
        rows.push(Listed {
            next: None,
            stale: Some(NOW),
            ..on_server()
        });

        let runs = runs();
        let last = |i: usize| runs.get(i);
        let shown = rows.iter().enumerate().map(|(i, e)| entry_json(e, last(i)));
        let shown: Vec<Value> = shown.collect();
        Shape::new("arakun automation show --json", shown.clone())
            .words(&[
                "if_missed",
                "if_running",
                "last_run.cause.type",
                "last_run.state",
                "last_run.state.skipped",
                "last_run.steps[].state",
                "made_by",
                "place",
                "repeat",
                "runs_in",
                "steps[].type",
                "tell_me",
                "trigger.days[]",
                "trigger.every",
                "trigger.type",
            ])
            .check();
        // The page says `list` prints a list of what `show` does, and `history` one of
        // the `last_run` in it.
        let rows: Vec<_> = rows.into_iter().zip((0..).map(last)).collect();
        assert_eq!(list_json(&rows), Value::Array(shown));
        let each = runs.iter().map(run_json);
        assert_eq!(
            history_json(&runs.iter().collect::<Vec<_>>()),
            each.collect::<Value>()
        );
    }
}
