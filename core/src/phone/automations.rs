//! This computer's automations as a phone shows them: names, triggers, the
//! switch, and how their runs went. What a step would do stays home: no
//! prompt, command or notice text is in them, not even inside a reason. The
//! one exception here is [`approval`]: who allows an automation reads all of
//! it.
//!
//! A server's notice step is another matter: its text is what the person
//! wrote to be told, so it goes out in the push itself
//! (`push::automation_notice`).
//!
//! Phone → computer: `automations` watches the list, `automation` one
//! history, `automations_close` neither; `automation_on` and `automation_run`
//! act. Computer → phone, only once it asked:
//! - `automations`: the list, each with the run its row speaks of (`last`).
//! - `automation`: the runs of one, newest first; `gone` when it was removed.
//! - `automation_ran`: how Run now went.
//!
//! `mobile/test/automations/wire.json` has the format; the app's tests read
//! it too. `approval.json` beside it is the card's.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};

use serde_json::{Value, json};

use crate::automation::approval::Approval;
use crate::automation::{Cause, Entry, Run, RunState, Step, StepState, Trigger, limits};
use crate::phone::ClientId;
use crate::t;

/// The card a session shows when its agent asks to add, change or remove an
/// automation, or to run one that merges, in the parts the phone draws. It holds the prompts and commands
/// in full, and goes out only inside the open session's permission.
pub fn approval(a: &Approval) -> Value {
    json!({
        "title": a.title(),
        "name": a.automation.name,
        "lines": a.lines().iter().map(|(word, _, text)| json!({ "word": word, "text": text })).collect::<Vec<_>>(),
        "facts": a.facts().iter().map(|(label, value)| json!({ "label": label, "value": value })).collect::<Vec<_>>(),
        "note": a.note(),
    })
}

/// One row of the list.
pub struct Row<'a> {
    pub entry: &'a Entry,
    /// It is on and waits, as this computer can't read GitHub.
    pub needs_github: bool,
    /// The name of its project; None when it has none.
    pub project: Option<&'a str>,
    /// The run to show ([`shown`]), and what phones call its session.
    pub last: Option<(&'a Run, Option<String>)>,
}

/// The run a row speaks of: the one that waits on you, else the one at work,
/// else the newest. A run skipped because an earlier one still goes must not
/// hide that one.
pub fn shown<'a>(runs: impl Iterator<Item = &'a Run> + Clone) -> Option<&'a Run> {
    let of = |state: RunState| runs.clone().find(|r| r.state == state);
    of(RunState::WaitingOnYou)
        .or_else(|| of(RunState::Running))
        .or_else(|| runs.clone().next())
}

/// The session a run started: the last one, when it started several.
pub fn session(run: &Run) -> Option<&str> {
    run.steps.iter().rev().find_map(|s| s.session.as_deref())
}

/// The list, of the computer named `host`.
pub fn list(host: &str, rows: &[Row]) -> String {
    let rows: Vec<Value> = rows.iter().map(|r| row(host, r)).collect();
    json!({ "type": "automations", "list": rows }).to_string()
}

fn row(host: &str, r: &Row) -> Value {
    let a = &r.entry.automation;
    let mut v = json!({
        "id": a.id,
        "name": a.name,
        "trigger": a.trigger.describe(),
        "project": r.project,
        "computer": host,
        "on": a.on,
        // No switch: only you start it.
        "by_hand": a.trigger == Trigger::ByHand,
        // Run now has to know which pull request, which a phone can't pick.
        "needs_pull": a.trigger.wants_pull(),
        "last": r.last.as_ref().map(|(run, session)| run_value(r.entry, run, session.as_deref())),
    });
    if r.entry.memory.off_by_limit && !a.on {
        v["limit"] = limits::MOST_PER_HOUR.into();
    }
    if let Some(number) = a.merges_now() {
        v["merges"] = number.into();
    }
    if r.needs_github {
        v["needs_github"] = true.into();
    }
    if let Some(why) = a.trigger.never_starts().filter(|_| a.on) {
        v["never"] = why.describe().into();
    }
    v
}

/// The runs of `entry`, newest first, each with what phones call its session.
pub fn history(entry: &Entry, runs: &[(&Run, Option<String>)]) -> String {
    let runs: Vec<Value> = runs
        .iter()
        .map(|(run, session)| run_value(entry, run, session.as_deref()))
        .collect();
    json!({ "type": "automation", "id": entry.automation.id, "runs": runs }).to_string()
}

/// The answer about an automation that was removed.
pub fn gone(id: u64) -> String {
    json!({ "type": "automation", "id": id, "runs": [], "gone": true }).to_string()
}

/// How Run now on automation `id` went: the run, or why nothing ran.
pub fn ran(id: u64, run: Result<Option<(&Entry, &Run)>, &str>) -> String {
    let mut v = json!({ "type": "automation_ran", "id": id });
    match run {
        Ok(Some((entry, run))) => v["run"] = run_value(entry, run, None),
        Ok(None) => v["gone"] = true.into(),
        Err(why) => v["error"] = why.into(),
    }
    v.to_string()
}

fn run_value(entry: &Entry, run: &Run, session: Option<&str>) -> Value {
    let (state, why) = match &run.state {
        RunState::Queued => ("queued", None),
        RunState::Running => ("running", None),
        RunState::WaitingOnYou => ("waiting", None),
        RunState::Done => ("done", None),
        RunState::Failed(_) => ("failed", failure(&entry.automation.steps, run)),
        RunState::Skipped(skip) => ("skipped", Some(skip.describe())),
        RunState::Stopped => ("stopped", None),
    };
    let (cause, line) = match &run.cause {
        Cause::Schedule => ("schedule", None),
        Cause::ByHand => ("by_hand", None),
        Cause::Command { .. } => ("command", None),
        Cause::Event { line, .. } => ("event", Some(line.as_str()).filter(|l| !l.is_empty())),
    };
    let mut v = json!({ "id": run.id, "state": state, "at": run.started, "cause": cause });
    for (key, value) in [
        ("why", why.map(Value::from)),
        ("ended", run.ended.map(Value::from)),
        ("event", line.map(Value::from)),
        ("session", session.map(Value::from)),
    ] {
        if let Some(value) = value {
            v[key] = value;
        }
    }
    v
}

/// Why a run failed, as its notice says it, without what its steps say. None
/// for a run that did not fail.
pub fn failure(steps: &[Step], run: &Run) -> Option<String> {
    let RunState::Failed(why) = &run.state else {
        return None;
    };
    let step = run
        .steps
        .iter()
        .enumerate()
        .find_map(|(i, s)| match &s.state {
            StepState::Failed(why) => Some((i + 1, why, s.session.is_some())),
            _ => None,
        });
    let (text, by_agent) = match step {
        Some((number, why, by_agent)) => {
            let why = t!("automations-stopped-at", number = number, why = why.clone());
            (why.to_string(), by_agent)
        }
        None => (why.clone(), false),
    };
    Some(without_steps(text, steps, by_agent))
}

/// `text` without the prompts, commands and texts of `steps`. A command that
/// could not start is quoted in backticks, and the automation may have another
/// one by now. It can hold backticks itself, so all from the first to the last
/// goes; an agent's own error keeps its quotes.
fn without_steps(mut text: String, steps: &[Step], by_agent: bool) -> String {
    for step in steps {
        let said = match step {
            Step::Agent { prompt, .. } => prompt,
            Step::Run { command } => command,
            Step::Notify { text } => text,
            Step::Merge { .. } => continue,
        };
        if !said.trim().is_empty() {
            text = text.replace(said.trim(), "…");
        }
    }
    if by_agent {
        return text;
    }
    match (text.find('`'), text.rfind('`')) {
        (Some(first), Some(last)) if first < last => {
            format!("{}…{}", &text[..first], &text[last + 1..])
        }
        _ => text,
    }
}

/// What notices about automation `id` go by, where a session's go by its id.
pub fn notice_key(id: u64) -> String {
    format!("automation:{id}")
}

/// The automation a [`notice_key`] names.
pub fn of_notice(key: &str) -> Option<u64> {
    key.strip_prefix("automation:")?.parse().ok()
}

/// Whether a run that failed needs a notice of its own on the phone: not when
/// its agent failed, which that session's notice says already.
pub fn needs_notice(run: &Run) -> bool {
    matches!(run.state, RunState::Failed(_))
        && !run
            .steps
            .iter()
            .any(|s| matches!(s.state, StepState::Failed(_)) && s.session.is_some())
}

/// Who watches what, and what each phone got last.
#[derive(Default)]
pub struct Watched {
    list: HashSet<ClientId>,
    /// The automation whose history a phone has open.
    open: HashMap<ClientId, u64>,
    /// Hashes of the list and the history a phone got last.
    sent_list: HashMap<ClientId, u64>,
    sent_history: HashMap<ClientId, u64>,
}

impl Watched {
    /// `client` asks for the list: it gets it even when nothing changed.
    pub fn watch_list(&mut self, client: ClientId) {
        self.list.insert(client);
        self.sent_list.remove(&client);
    }

    /// `client` opened the history of automation `id`, in place of the one
    /// before.
    pub fn watch_history(&mut self, client: ClientId, id: u64) {
        self.open.insert(client, id);
        self.sent_history.remove(&client);
    }

    /// The phones that have the history of automation `id` open.
    pub fn on(&self, id: u64) -> impl Iterator<Item = ClientId> {
        let open = self.open.iter();
        open.filter(move |(_, on)| **on == id)
            .map(|(client, _)| *client)
    }

    pub fn forget(&mut self, client: ClientId) {
        self.list.remove(&client);
        self.open.remove(&client);
        self.sent_list.remove(&client);
        self.sent_history.remove(&client);
    }

    /// What to send now: each phone's list and history, unless it reads the
    /// same as the one it got last.
    pub fn due(
        &mut self,
        list: impl FnOnce() -> String,
        history: impl Fn(u64) -> String,
    ) -> Vec<(ClientId, String)> {
        let mut out = Vec::new();
        if !self.list.is_empty() {
            let frame = list();
            for &client in &self.list {
                if self.sent_list.insert(client, hash(&frame)) != Some(hash(&frame)) {
                    out.push((client, frame.clone()));
                }
            }
        }
        for (&client, &id) in &self.open {
            let frame = history(id);
            if self.sent_history.insert(client, hash(&frame)) != Some(hash(&frame)) {
                out.push((client, frame));
            }
        }
        out
    }
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{Automation, Invalid, Memory, Repeat, Skip, StepRun};
    use crate::phone::{ClientMsg, wire};
    use crate::schedule::Schedule;

    const T0: u64 = 1_800_000_000;
    const PROMPT: &str = "Find why the checks fail and fix it";

    fn entry(id: u64, name: &str, trigger: Trigger) -> Entry {
        Entry {
            automation: Automation {
                id,
                name: name.into(),
                trigger,
                repeat: Repeat::EveryTime,
                steps: vec![
                    Step::Agent {
                        prompt: PROMPT.into(),
                        agent: None,
                        model: None,
                    },
                    Step::Run {
                        command: "deploy --token hunter2".into(),
                    },
                ],
                project: Some("/code/arakun".into()),
                ..Default::default()
            },
            memory: Memory::default(),
        }
    }

    fn event(line: &str) -> Cause {
        Cause::Event {
            key: "pull:ArakunAI/arakun#412:opened".into(),
            line: line.into(),
        }
    }

    fn run(id: u64, state: RunState, cause: Cause) -> Run {
        Run {
            id,
            automation: 7,
            started: T0,
            ended: None,
            cause,
            state,
            steps: vec![StepRun::default(), StepRun::default()],
        }
    }

    fn failed(session: Option<&str>, why: &str) -> Run {
        let mut r = run(5, RunState::Failed(format!("Step 2: {why}")), Cause::ByHand);
        r.steps[1] = StepRun {
            state: StepState::Failed(why.into()),
            session: session.map(String::from),
            ..Default::default()
        };
        r
    }

    /// What the app's tests read: every kind of row and run.
    #[test]
    fn the_messages_are_the_ones_the_app_reads() {
        let checks = Trigger::ChecksFailOnMine {
            repo: "ArakunAI/arakun".into(),
        };
        let fix = entry(7, "Fix failing checks", checks);
        let brief = entry(
            8,
            "Morning brief",
            Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
        );
        let tests = entry(9, "Run the tests", Trigger::ByHand);
        let mut noisy = entry(
            10,
            "Keep up with main",
            Trigger::BranchMoves {
                repo: "ArakunAI/arakun".into(),
                branch: Some("main".into()),
            },
        );
        noisy.automation.on = false;
        noisy.memory.off_by_limit = true;

        let mut ships = entry(
            11,
            "Merge when green",
            Trigger::PrChecksPass {
                repo: "ArakunAI/arakun".into(),
                number: 64,
            },
        );
        ships.automation.steps = vec![Step::Merge {
            method: "squash".into(),
        }];
        let short = entry(
            12,
            "Poll the queue",
            Trigger::Schedule(Schedule::Minutes { count: 1 }),
        );

        let waiting = run(31, RunState::WaitingOnYou, event("#412: checks failed"));
        let mut done = run(30, RunState::Done, Cause::Schedule);
        done.ended = Some(T0 + 1140);
        let mut stopped = failed(None, "exit code 1");
        stopped.id = 29;
        stopped.ended = Some(T0 + 60);
        let skipped = run(
            28,
            RunState::Skipped(Skip::StillRunning),
            event("#411 opened"),
        );
        let queued = run(27, RunState::Queued, Cause::Command { session: None });
        let cut = run(26, RunState::Stopped, Cause::ByHand);
        let going = run(25, RunState::Running, Cause::ByHand);

        let list = list(
            "studio-mac",
            &[
                Row {
                    entry: &fix,
                    needs_github: false,
                    project: Some("arakun"),
                    last: Some((&waiting, Some("1a2b".into()))),
                },
                Row {
                    entry: &brief,
                    needs_github: false,
                    project: Some("arakun"),
                    last: Some((&done, None)),
                },
                Row {
                    entry: &tests,
                    needs_github: false,
                    project: None,
                    last: None,
                },
                Row {
                    entry: &noisy,
                    needs_github: false,
                    project: Some("storefront"),
                    last: Some((&stopped, None)),
                },
                Row {
                    entry: &ships,
                    needs_github: true,
                    project: Some("storefront"),
                    last: None,
                },
                Row {
                    entry: &short,
                    needs_github: false,
                    project: Some("storefront"),
                    last: None,
                },
            ],
        );
        let runs = [&waiting, &done, &stopped, &skipped, &queued, &cut, &going];
        let runs: Vec<_> = runs
            .into_iter()
            .map(|r| (r, (r.id == 31).then(|| "1a2b".to_string())))
            .collect();
        let read = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let says = json!({
            "list": read(&list),
            // From a server up to 0.55, which ran no automations.
            "none_here": json!({ "type": "automations", "list": [], "unsupported": true }),
            "history": read(&history(&fix, &runs)),
            "gone": read(&gone(7)),
            "ran": read(&ran(7, Ok(Some((&fix, &skipped))))),
            "not_ran": read(&ran(7, Err("Automations not saved"))),
        });
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mobile/test/automations/wire.json"
        );
        if std::env::var_os("ARAKUN_BLESS").is_some() {
            let text = serde_json::to_string_pretty(&says).unwrap() + "\n";
            std::fs::write(file, text).unwrap();
        }
        assert_eq!(read(&std::fs::read_to_string(file).unwrap()), says);
        // Whatever the state, nothing of what the steps say goes out.
        let all = says.to_string();
        for secret in [PROMPT, "deploy", "hunter2"] {
            assert!(!all.contains(secret), "{secret} was sent");
        }
    }

    #[test]
    fn the_card_before_a_merge_asks_the_question_itself() {
        use crate::automation::approval::Change;
        let ask = Approval {
            change: Change::RunNow,
            automation: Automation {
                name: "Merge when green".into(),
                trigger: Trigger::PrChecksPass {
                    repo: "o/r".into(),
                    number: 64,
                },
                steps: vec![Step::Merge {
                    method: "squash".into(),
                }],
                ..Automation::default()
            },
            ..crate::automation::approval::for_test()
        };
        let card = approval(&ask);
        assert_eq!(card["title"], "Merge #64 now?");
        assert_eq!(card["name"], "Merge when green");
        let note = card["note"].as_str().unwrap();
        assert!(note.contains("does not wait for the checks of #64"));
    }

    #[test]
    fn the_card_to_allow_one_is_whole_and_only_in_the_open_session() {
        let ask = crate::automation::approval::for_test();
        let mut p = crate::agent::PermissionRequest::for_test(&ask.headline(), None);
        assert_eq!(wire::permission(&p)["automation"], Value::Null);
        assert_eq!(wire::permission_asks(&p)["kind"], "permission");
        p.automation = Some(Box::new(ask));
        let card = wire::permission(&p)["automation"].take();
        assert_eq!(
            card["lines"][1]["text"],
            "Ask Claude Code: Read the log.\nFix the cause and push."
        );
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mobile/test/automations/approval.json"
        );
        if std::env::var_os("ARAKUN_BLESS").is_some() {
            let text = serde_json::to_string_pretty(&card).unwrap() + "\n";
            std::fs::write(file, text).unwrap();
        }
        let saved = std::fs::read_to_string(file).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&saved).unwrap(), card);
        // A list's row can't show it all, so it is no permission to answer there.
        let row = wire::permission_asks(&p);
        assert_eq!(row["kind"], "automation");
        assert_eq!(
            row["text"],
            "Claude Code wants to add an automation: Fix failing checks"
        );
        assert!(!row.to_string().contains("Read the log"));
        assert!(!super::super::notify::permission_body(&p, None).contains("Read the log"));
    }

    #[test]
    fn a_reason_never_repeats_a_command() {
        let steps = entry(7, "x", Trigger::ByHand).automation.steps;
        let why = |r: &Run, steps: &[Step]| failure(steps, r).unwrap();
        let quoted = "could not open a terminal for `deploy --token hunter2`";
        assert_eq!(
            why(&failed(None, quoted), &steps),
            "Stopped at step 2: could not open a terminal for …"
        );
        // The command was edited since: the quotes give it away.
        assert_eq!(
            why(&failed(None, quoted), &[]),
            "Stopped at step 2: could not open a terminal for …"
        );
        // An agent's own words stay: they say what to do.
        assert_eq!(
            why(&failed(Some("1a2b"), "run `claude login`"), &steps),
            "Stopped at step 2: run `claude login`"
        );
        assert_eq!(
            why(&failed(None, "a ` alone"), &steps),
            "Stopped at step 2: a ` alone"
        );
        assert_eq!(
            failure(&steps, &run(1, RunState::Done, Cause::ByHand)),
            None
        );
    }

    #[test]
    fn a_row_says_what_run_now_needs_and_what_keeps_it_from_starting() {
        let repo = || "ArakunAI/arakun".to_string();
        let sent = |e: &Entry, needs_github| {
            let one = Row {
                entry: e,
                needs_github,
                project: None,
                last: None,
            };
            row("studio-mac", &one)
        };
        let of = |trigger| sent(&entry(1, "x", trigger), false);
        let opened = Trigger::PrOpened {
            repo: repo(),
            by_others: true,
        };
        let passes = || Trigger::PrChecksPass {
            repo: repo(),
            number: 64,
        };
        let moves = || Trigger::BranchMoves {
            repo: repo(),
            branch: None,
        };
        // Only one about any pull request can't run from the phone: a branch
        // trigger runs on the branch's head.
        assert_eq!(of(opened)["needs_pull"], true);
        for trigger in [passes(), moves(), Trigger::ByHand] {
            assert_eq!(of(trigger)["needs_pull"], false);
        }
        // It would merge without waiting for the checks, so the phone asks.
        let mut merge = entry(1, "x", passes());
        assert_eq!(sent(&merge, false).get("merges"), None);
        merge.automation.steps.push(Step::Merge {
            method: "squash".into(),
        });
        assert_eq!(sent(&merge, false)["merges"], 64);

        assert_eq!(of(moves()).get("needs_github"), None);
        assert_eq!(sent(&entry(1, "x", moves()), true)["needs_github"], true);
        let mut short = entry(1, "x", Trigger::Schedule(Schedule::Minutes { count: 1 }));
        assert_eq!(sent(&short, false)["never"], Invalid::TooOften.describe());
        short.automation.on = false;
        assert_eq!(sent(&short, false).get("never"), None);
    }

    #[test]
    fn a_row_shows_the_run_that_still_goes() {
        let skipped = run(3, RunState::Skipped(Skip::StillRunning), Cause::Schedule);
        let running = run(2, RunState::Running, Cause::Schedule);
        let waits = run(1, RunState::WaitingOnYou, Cause::Schedule);
        let id = |runs: &[&Run]| shown(runs.iter().copied()).map(|r| r.id);
        assert_eq!(id(&[&skipped, &running, &waits]), Some(1));
        assert_eq!(id(&[&skipped, &running]), Some(2));
        assert_eq!(id(&[&skipped]), Some(3));
        assert_eq!(id(&[]), None);
    }

    #[test]
    fn a_failed_agent_gets_no_second_notice() {
        assert!(needs_notice(&failed(None, "exit code 1")));
        assert!(!needs_notice(&failed(Some("1a2b"), "the agent stopped")));
        // It never got to a step: its environment is gone.
        let gone = run(1, RunState::Failed("gone".into()), Cause::Schedule);
        assert!(needs_notice(&gone));
        // The first step's session finished; the command after it failed.
        let mut second = failed(None, "exit code 1");
        second.steps[0].session = Some("1a2b".into());
        second.steps[0].state = StepState::Done;
        assert!(needs_notice(&second));
        assert_eq!(session(&second), Some("1a2b"));
        for state in [RunState::WaitingOnYou, RunState::Done, RunState::Stopped] {
            assert!(!needs_notice(&run(1, state, Cause::Schedule)));
        }
        assert_eq!(of_notice(&notice_key(7)), Some(7));
        assert_eq!(of_notice("1a2b"), None);
    }

    #[test]
    fn a_phone_asks_and_acts_and_an_older_computer_names_what_it_lacks() {
        let read = |json: &str| serde_json::from_str::<ClientMsg>(json);
        for (json, msg) in [
            (r#"{"type":"automations"}"#, ClientMsg::Automations),
            (
                r#"{"type":"automation","id":7}"#,
                ClientMsg::Automation { id: 7 },
            ),
            (
                r#"{"type":"automations_close"}"#,
                ClientMsg::AutomationsClose,
            ),
            (
                r#"{"type":"automation_on","id":7,"on":false}"#,
                ClientMsg::AutomationOn { id: 7, on: false },
            ),
            (
                r#"{"type":"automation_run","id":7}"#,
                ClientMsg::AutomationRun { id: 7 },
            ),
        ] {
            assert_eq!(read(json).unwrap(), msg);
        }
        // How a computer from before a message answers it, which the app
        // reads (`mobile/src/lib/automations.ts`).
        let why = read(r#"{"type":"not_yet"}"#).unwrap_err().to_string();
        assert!(why.starts_with("unknown variant `not_yet`"), "{why}");
    }

    #[test]
    fn a_phone_gets_only_what_it_watches_and_only_when_it_changed() {
        let mut w = Watched::default();
        let due = |w: &mut Watched, list: &str| {
            let mut out = w.due(|| list.to_string(), |id| format!("history {id}"));
            out.sort();
            out
        };
        // An older phone never asks, so it never hears.
        assert!(due(&mut w, "a").is_empty());
        w.list.insert(1);
        w.list.insert(2);
        w.open.insert(2, 7);
        let at = |client: ClientId, frame: &str| (client, frame.to_string());
        assert_eq!(
            due(&mut w, "a"),
            [at(1, "a"), at(2, "a"), at(2, "history 7")]
        );
        assert!(due(&mut w, "a").is_empty());
        assert_eq!(due(&mut w, "b"), [at(1, "b"), at(2, "b")]);
        w.open.insert(2, 8);
        assert_eq!(due(&mut w, "b"), [at(2, "history 8")]);
        w.forget(2);
        assert_eq!(due(&mut w, "c"), [at(1, "c")]);
        assert!(w.open.is_empty() && w.sent_history.is_empty());
    }

    /// The command had backticks of its own, and the automation has another
    /// one by now, so its text can't be looked up.
    #[test]
    fn a_reason_keeps_nothing_of_a_command_that_changed() {
        let steps = [Step::Run {
            command: "make".into(),
        }];
        for quoted in [
            "could not open a terminal for `deploy --token `cat key` --now`",
            "could not open a terminal for `echo `a` `b``",
            "could not open a terminal for `echo ``",
        ] {
            assert_eq!(
                failure(&steps, &failed(None, quoted)).unwrap(),
                "Stopped at step 2: could not open a terminal for …",
                "{quoted}"
            );
        }
        // The project's setup script, which is no step.
        let setup = "could not open a terminal for `npm i `cat token` x`";
        let run = run(1, RunState::Failed(setup.into()), Cause::ByHand);
        assert_eq!(
            failure(&steps, &run).unwrap(),
            "could not open a terminal for …"
        );
    }
}
