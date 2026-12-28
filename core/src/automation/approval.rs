//! What a person reads before a session may add, change or remove an
//! automation, or run one that merges at once: the card in the session, and the
//! text of the same request on the phone. An automation runs commands and
//! starts agents later with nobody watching, so everything it would do is
//! written out in full.

use gpui::SharedString;

use super::{Automation, Cause, Repeat, RunsIn, Step, Trigger};
use crate::t;

/// What the session asks to do with the automation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Add,
    Edit,
    TurnOn,
    TurnOff,
    Remove,
    /// Run one that merges, without waiting for the checks ([`asks_first`]).
    RunNow,
}

/// One request, as the person sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    /// Who asks, as shown: `Claude Code`.
    pub agent: String,
    pub change: Change,
    /// As it would be saved; for a removal, as it is.
    pub automation: Automation,
    /// What it is called now, when the change gives it another name.
    pub was_called: Option<String>,
    /// The project and the environment it runs in; empty when no step needs one.
    pub runs_in: String,
    /// The permission level its agent starts with, when that is known now.
    pub permissions: Option<String>,
}

/// A line of the WHEN / DO / THEN box: the word, an icon and the text.
pub type Line = (SharedString, &'static str, String);

/// What `a` does, for `ui::rule_box`: when, and each step in full.
pub fn lines(a: &Automation) -> Vec<Line> {
    lines_with(a, unmarked)
}

/// A step for a box: its own chip sets the command apart, and plain text
/// needs the marks.
fn unmarked(step: &Step) -> String {
    match step {
        Step::Run { command } => {
            let marked = format!("`{command}`");
            step.describe().replacen(&marked, command, 1)
        }
        _ => step.describe(),
    }
}

fn lines_with(a: &Automation, say: impl Fn(&Step) -> String) -> Vec<Line> {
    let start = (
        t!("palette-card-when"),
        a.trigger.icon(),
        when_text(&a.trigger),
    );
    let mut lines = steps_with(a, say);
    lines.insert(0, start);
    lines
}

fn steps_with(a: &Automation, say: impl Fn(&Step) -> String) -> Vec<Line> {
    let steps = a.steps.iter().enumerate().map(|(i, step)| {
        let word = if i == 0 {
            t!("palette-card-do")
        } else {
            t!("palette-card-then")
        };
        (word, step.icon(), say(step))
    });
    steps.collect()
}

impl Approval {
    /// The pull request a run merges at once.
    fn merges(&self) -> u64 {
        self.automation.merges_now().unwrap_or_default()
    }

    /// `Claude Code wants to add an automation`, or `Merge #64 now?`
    pub fn title(&self) -> SharedString {
        match self.change {
            Change::RunNow => t!("automations-merge-ask", number = self.merges()),
            _ => self.wants(),
        }
    }

    /// Who wants what.
    fn wants(&self) -> SharedString {
        let agent = self.agent.as_str();
        match self.change {
            Change::Add => t!("automations-ask-add", agent = agent),
            Change::Edit => t!("automations-ask-edit", agent = agent),
            Change::TurnOn => t!("automations-ask-turn-on", agent = agent),
            Change::TurnOff => t!("automations-ask-turn-off", agent = agent),
            Change::Remove => t!("automations-ask-remove", agent = agent),
            Change::RunNow => t!(
                "automations-ask-merge",
                agent = agent,
                number = self.merges()
            ),
        }
    }

    pub fn lines(&self) -> Vec<Line> {
        self.lines_with(unmarked)
    }

    /// Without what it waits for, when it runs without that.
    fn lines_with(&self, say: impl Fn(&Step) -> String) -> Vec<Line> {
        match self.change {
            Change::RunNow => steps_with(&self.automation, say),
            _ => lines_with(&self.automation, say),
        }
    }

    /// Where, with what permissions and how often: a label and a value each.
    pub fn facts(&self) -> Vec<(SharedString, String)> {
        let mut facts = Vec::new();
        if let Some(name) = &self.was_called {
            facts.push((t!("automations-ask-was-called"), name.clone()));
        }
        if !self.runs_in.is_empty() {
            facts.push((t!("automations-ask-runs-in"), self.runs_in.clone()));
        }
        if let Some(level) = &self.permissions {
            facts.push((t!("menu-setup-permissions"), level.clone()));
        }
        if self.automation.trigger != Trigger::ByHand && self.change != Change::RunNow {
            let often = match self.automation.repeat {
                Repeat::Once => t!("automations-ask-once"),
                Repeat::EveryTime => t!("automations-ask-every-time"),
            };
            facts.push((t!("automations-ask-repeats"), often.to_string()));
        }
        facts
    }

    /// What allowing it means from then on.
    pub fn note(&self) -> Option<SharedString> {
        let a = &self.automation;
        match self.change {
            Change::Remove => Some(t!("automations-ask-note-remove")),
            Change::TurnOff => None,
            Change::RunNow => Some(t!(
                "automations-ask-note-merge",
                agent = self.agent.as_str(),
                number = self.merges()
            )),
            _ if !a.on => Some(t!("automations-ask-note-off")),
            _ if a.trigger == Trigger::ByHand => None,
            _ => Some(t!("automations-ask-note")),
        }
    }

    /// The request in one line, for a list or a notice.
    pub fn headline(&self) -> String {
        format!("{}: {}", self.wants(), self.automation.name)
    }

    /// The whole request as text, for a device that draws no card of its own.
    pub fn text(&self) -> String {
        let mut text = self.headline();
        for (word, _, what) in self.lines_with(Step::describe) {
            text.push_str(&format!("\n{word} {what}"));
        }
        for (label, value) in self.facts() {
            text.push_str(&format!("\n{label}: {value}"));
        }
        if let Some(note) = self.note() {
            text.push_str(&format!("\n{note}"));
        }
        text
    }
}

/// The session whose person has to allow a run of `a` for `cause` first: it
/// merges at once, without waiting for the checks.
pub fn asks_first<'a>(a: &Automation, cause: &'a Cause) -> Option<&'a str> {
    match cause {
        Cause::Command { session } if a.merges_now().is_some() => session.as_deref(),
        _ => None,
    }
}

/// Where it runs: `arakun · main checkout`. `environment` names the one a
/// named environment's folder is.
pub fn runs_in(place: &RunsIn, project: &str, environment: Option<&str>) -> String {
    let env = match place {
        RunsIn::Main => t!("automations-ask-in-main").to_string(),
        RunsIn::Environment(path) => {
            environment.map_or_else(|| path.display().to_string(), str::to_string)
        }
        RunsIn::NewEachTime => t!("automations-ask-in-new").to_string(),
        RunsIn::PullRequest => t!("automations-ask-in-pull").to_string(),
    };
    format!("{project} · {env}")
}

/// The trigger after the word WHEN, which it doesn't repeat.
fn when_text(trigger: &Trigger) -> String {
    match trigger {
        Trigger::PrChecksPass { number, .. } => {
            t!("palette-rule-trigger-checks-pass", number = *number)
        }
        Trigger::PrMerged { number, .. } => t!("palette-rule-trigger-merged", number = *number),
        Trigger::SessionDone { title, .. } => {
            t!("palette-rule-trigger-session", title = title.as_str())
        }
        Trigger::CiFailed { branch, .. } => {
            t!("palette-rule-trigger-ci-failed", branch = branch.as_str())
        }
        Trigger::PrOpened {
            by_others: true, ..
        } => t!("automations-ask-when-opened-by-others"),
        Trigger::PrOpened { .. } => t!("automations-ask-when-opened"),
        Trigger::ChecksFailOnMine { .. } => t!("automations-ask-when-checks-fail"),
        Trigger::BranchMoves {
            branch: Some(branch),
            ..
        } => t!("automations-ask-when-branch", branch = branch.as_str()),
        Trigger::BranchMoves { .. } => t!("automations-ask-when-default-branch"),
        Trigger::ByHand | Trigger::Schedule(_) | Trigger::At { .. } => return trigger.describe(),
    }
    .to_string()
}

/// A request for the tests of the surfaces that show one.
#[cfg(test)]
pub(crate) fn for_test() -> Approval {
    Approval {
        agent: "Claude Code".into(),
        change: Change::Add,
        was_called: None,
        automation: Automation {
            name: "Fix failing checks".into(),
            trigger: Trigger::ChecksFailOnMine {
                repo: "ArakunAI/arakun".into(),
            },
            steps: vec![
                super::Step::Agent {
                    prompt: "Read the log.\nFix the cause and push.".into(),
                    agent: Some("claude".into()),
                    model: None,
                },
                super::Step::Run {
                    command: "make check".into(),
                },
            ],
            project: Some("/code/arakun".into()),
            runs_in: RunsIn::PullRequest,
            ..Default::default()
        },
        runs_in: runs_in(&RunsIn::PullRequest, "arakun", None),
        permissions: Some("Accept edits".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::for_test as fix;
    use super::*;

    #[test]
    fn the_text_says_what_when_and_where_in_full() {
        assert_eq!(
            fix().text(),
            "Claude Code wants to add an automation: Fix failing checks\n\
             WHEN Checks fail on a pull request of yours\n\
             DO Ask Claude Code: Read the log.\nFix the cause and push.\n\
             THEN Run `make check`\n\
             Runs in: arakun · the pull request's environment\n\
             Permissions: Accept edits\n\
             Repeats: Every time, until you turn it off\n\
             It starts by itself from then on. You find it in Automations."
        );
    }

    #[test]
    fn a_command_in_the_box_has_no_code_marks() {
        let steps: Vec<_> = fix().lines().into_iter().map(|line| line.2).collect();
        assert_eq!(steps[2], "Run make check");
    }

    #[test]
    fn a_trigger_after_when_does_not_say_when_again() {
        let repo = || "a/b".to_string();
        let merged = Trigger::PrMerged {
            repo: repo(),
            number: 64,
        };
        let moves = |branch: Option<&str>| Trigger::BranchMoves {
            repo: repo(),
            branch: branch.map(Into::into),
        };
        for trigger in [
            merged,
            moves(Some("next")),
            moves(None),
            fix().automation.trigger,
        ] {
            let said = when_text(&trigger);
            assert!(!said.starts_with("When"), "{said}");
        }
        assert_eq!(when_text(&Trigger::ByHand), "By hand");
    }

    fn merges() -> Automation {
        Automation {
            name: "Merge when green".into(),
            trigger: Trigger::PrChecksPass {
                repo: "ArakunAI/arakun".into(),
                number: 64,
            },
            repeat: Repeat::Once,
            steps: vec![Step::Merge {
                method: "squash".into(),
            }],
            project: Some("/code/arakun".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_session_asks_before_a_run_that_merges() {
        let session = Cause::Command {
            session: Some("1a2b".into()),
        };
        assert_eq!(asks_first(&merges(), &session), Some("1a2b"));
        // Nothing to merge, nothing to ask.
        assert_eq!(asks_first(&fix().automation, &session), None);
        // A person's own run stays as it is, and so does one whose checks
        // passed.
        let event = Cause::Event {
            key: "pull:arakunai/arakun#64:checks-pass".into(),
            line: String::new(),
        };
        for cause in [Cause::Command { session: None }, Cause::ByHand, event] {
            assert_eq!(asks_first(&merges(), &cause), None, "{cause:?}");
        }
    }

    #[test]
    fn the_card_before_a_merge_says_what_it_does_not_wait_for() {
        let ask = Approval {
            change: Change::RunNow,
            automation: merges(),
            runs_in: String::new(),
            permissions: None,
            ..fix()
        };
        assert_eq!(ask.title(), "Merge #64 now?");
        // Its trigger is not what starts it now.
        let lines: Vec<_> = ask.lines().into_iter().map(|l| l.0).collect();
        assert_eq!(lines, ["DO"]);
        assert_eq!(
            ask.text(),
            "Claude Code wants to merge #64 now: Merge when green\n\
             DO Squash and merge\n\
             Claude Code wants to run this automation. It does not wait for the checks of #64."
        );
    }

    #[test]
    fn a_new_name_says_the_old_one() {
        let mut ask = fix();
        ask.change = Change::Edit;
        ask.was_called = Some("Morning brief".into());
        assert!(ask.text().contains("\nWas called: Morning brief\n"));
        assert_eq!(
            ask.headline(),
            "Claude Code wants to change an automation: Fix failing checks"
        );
    }

    #[test]
    fn the_note_fits_what_is_asked() {
        let note = |change, on, trigger: Trigger| {
            let mut ask = fix();
            (ask.change, ask.automation.on, ask.automation.trigger) = (change, on, trigger);
            ask.note().map(|n| n.to_string())
        };
        let event = fix().automation.trigger;
        let starts = note(Change::Add, true, event.clone()).unwrap();
        assert!(starts.starts_with("It starts by itself"));
        assert_eq!(note(Change::Edit, true, event.clone()), Some(starts));
        let off = note(Change::Add, false, event.clone()).unwrap();
        assert!(off.contains("off"), "{off}");
        assert_eq!(note(Change::Add, true, Trigger::ByHand), None);
        assert_eq!(note(Change::TurnOff, false, event.clone()), None);
        let gone = note(Change::Remove, true, event).unwrap();
        assert!(gone.contains("history"), "{gone}");
    }

    #[test]
    fn an_automation_run_by_hand_says_nothing_of_how_often() {
        let mut ask = fix();
        ask.automation.trigger = Trigger::ByHand;
        ask.permissions = None;
        assert_eq!(ask.facts().len(), 1);
        ask.runs_in = String::new();
        assert!(ask.facts().is_empty());
        assert_eq!(ask.lines()[0].2, "By hand");
    }
}
