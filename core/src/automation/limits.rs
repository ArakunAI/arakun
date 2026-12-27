//! What stands between an automation that fires and its run: the limits that
//! keep a mistake small. The sessions at once follow the Linear tab's rules
//! (`linear::runs`), counted separately.

use super::memory::Memory;
use super::run::{Cause, Skip};
use super::step::Step;
use super::{Automation, IfRunning};
use crate::agent::AgentKind;
use crate::t;

/// Agents of automations at work at once on a computer, unless the person
/// chose another number. More runs wait in line.
pub const DEFAULT_AT_ONCE: usize = 3;
/// The most a person may choose.
pub const MOST_AT_ONCE: usize = 20;
/// Events an automation runs for in an hour; one more turns it off.
pub const MOST_PER_HOUR: usize = 6;
/// Claude's 5-hour limit counts as nearly used from this percent, as for
/// `arakun agent start --after`.
pub const NEARLY_USED_PCT: u64 = 90;

const HOUR: u64 = 3600;

/// A run that has not ended, as the limits see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Live {
    /// The automation's id.
    pub automation: u64,
    pub stage: Stage,
    /// Whether an agent of it is at work or still to come.
    pub agent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    InLine,
    Running,
    /// It still runs, but takes no place: an answer may take days.
    WaitingOnYou,
}

impl Live {
    /// A run of `a` that waits in line.
    pub fn in_line(a: &Automation) -> Self {
        Self {
            automation: a.id,
            stage: Stage::InLine,
            agent: has_agent(a),
        }
    }

    fn takes_place(&self) -> bool {
        self.agent && self.stage == Stage::Running
    }
}

/// What becomes of an automation that fires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admit {
    Start,
    /// Record it as [`RunState::Queued`](super::RunState) and start it when
    /// [`next_in_line`] picks it.
    Queue,
    Skip(Skip),
    /// It ran too often: it is off now. Tell the person with [`turned_off`].
    TurnedOff,
}

fn has_agent(a: &Automation) -> bool {
    a.steps.iter().any(|s| matches!(s, Step::Agent { .. }))
}

/// Whether the plan of `agent` is nearly used, from how full Claude's 5-hour
/// window is (`PlanUsage::five_hour_at`).
pub fn nearly_used(agent: AgentKind, five_hour: Option<u64>) -> bool {
    agent == AgentKind::Claude && five_hour.is_some_and(|pct| pct >= NEARLY_USED_PCT)
}

/// Whether a run of `a` for `cause` is left out because the plan its agent
/// uses is `nearly_used`. One a person asked for is not.
pub fn usage_skips(a: &Automation, cause: &Cause, nearly_used: bool) -> bool {
    nearly_used && has_agent(a) && matches!(cause, Cause::Schedule | Cause::Event { .. })
}

/// Applies the limits to `a`, which fires for `cause`. `live` holds every
/// run of this computer's automations that has not ended, and `at_once` is
/// the person's number.
///
/// It may turn `a` off, and counts the run in `memory`: save both before the
/// run starts, as after a check.
pub fn admit(
    a: &mut Automation,
    memory: &mut Memory,
    cause: &Cause,
    live: &[Live],
    at_once: usize,
    nearly_used: bool,
    now: u64,
) -> Admit {
    let own = |in_line: bool| {
        live.iter()
            .any(|l| l.automation == a.id && (l.stage == Stage::InLine) == in_line)
    };
    let goes = own(false);
    if own(true) || (goes && a.if_running == IfRunning::Skip) {
        return Admit::Skip(Skip::StillRunning);
    }
    if usage_skips(a, cause, nearly_used) {
        return Admit::Skip(Skip::UsageNearLimit);
    }
    // Only events can loop: a schedule comes as often as the person chose.
    if matches!(cause, Cause::Event { .. }) {
        memory.recent.retain(|at| now.saturating_sub(*at) < HOUR);
        if memory.recent.len() >= MOST_PER_HOUR {
            memory.off_by_limit = true;
            a.on = false;
            return Admit::TurnedOff;
        }
        memory.recent.push(now);
    }
    // A place that came free is for the first in line, not for a new run.
    let no_place = has_agent(a)
        && (places_left(live, at_once) == 0
            || next_in_line(live, at_once).is_some_and(|i| live[i].agent));
    if goes || no_place {
        Admit::Queue
    } else {
        Admit::Start
    }
}

/// Which run in line starts now, as its place in `live`, which holds the
/// ones in line in the order they came. A run that waits for the last one of
/// its own automation holds up no other.
pub fn next_in_line(live: &[Live], at_once: usize) -> Option<usize> {
    let place = places_left(live, at_once) > 0;
    live.iter().position(|run| {
        let last_goes = live
            .iter()
            .any(|l| l.automation == run.automation && l.stage != Stage::InLine);
        run.stage == Stage::InLine && !last_goes && (place || !run.agent)
    })
}

fn places_left(live: &[Live], at_once: usize) -> usize {
    let taken = live.iter().filter(|l| l.takes_place()).count();
    at_once.clamp(1, MOST_AT_ONCE).saturating_sub(taken)
}

/// The notice for [`Admit::TurnedOff`].
pub fn turned_off(name: &str) -> String {
    t!("automations-turned-off", name = name, count = MOST_PER_HOUR).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Trigger;

    const NOW: u64 = 1_767_600_000;

    fn agent(id: u64) -> Automation {
        Automation {
            id,
            name: "Review".into(),
            trigger: Trigger::PrOpened {
                repo: "a/b".into(),
                by_others: true,
            },
            steps: vec![Step::Agent {
                prompt: "Read it".into(),
                agent: None,
                model: None,
            }],
            ..Default::default()
        }
    }

    fn command(id: u64) -> Automation {
        Automation {
            steps: vec![Step::Run {
                command: "make".into(),
            }],
            ..agent(id)
        }
    }

    fn event() -> Cause {
        Cause::Event {
            key: "run:1".into(),
            line: String::new(),
        }
    }

    fn live(automation: u64, stage: Stage) -> Live {
        Live {
            automation,
            stage,
            agent: true,
        }
    }

    fn admitted(a: &Automation, cause: &Cause, live: &[Live]) -> Admit {
        let (mut a, mut m) = (a.clone(), Memory::made(NOW));
        admit(&mut a, &mut m, cause, live, 3, false, NOW)
    }

    #[test]
    fn three_agents_work_at_once_and_the_rest_wait_in_line() {
        use Stage::*;
        let two = [live(1, Running), live(2, Running)];
        assert_eq!(admitted(&agent(9), &event(), &two), Admit::Start);
        let three = [live(1, Running), live(2, Running), live(3, Running)];
        assert_eq!(admitted(&agent(9), &event(), &three), Admit::Queue);
        assert_eq!(admitted(&agent(9), &Cause::ByHand, &three), Admit::Queue);
        // A command needs no place.
        assert_eq!(admitted(&command(9), &event(), &three), Admit::Start);
        // Neither does a session that waits on you, nor a run with no agent.
        let asked = [live(1, Running), live(2, Running), live(3, WaitingOnYou)];
        assert_eq!(admitted(&agent(9), &event(), &asked), Admit::Start);
        let mut plain = three;
        plain[2].agent = false;
        assert_eq!(admitted(&agent(9), &event(), &plain), Admit::Start);
        // A place that just came free belongs to the first in line.
        let line = [live(1, Running), live(2, InLine)];
        assert_eq!(admitted(&agent(9), &event(), &line), Admit::Queue);
    }

    #[test]
    fn the_number_at_once_stays_within_bounds() {
        let admit = |running: u64, at_once| {
            let live: Vec<Live> = (1..=running).map(|i| live(i, Stage::Running)).collect();
            admit(
                &mut agent(99),
                &mut Memory::made(NOW),
                &event(),
                &live,
                at_once,
                false,
                NOW,
            )
        };
        assert_eq!(admit(0, 0), Admit::Start);
        assert_eq!(admit(1, 0), Admit::Queue);
        assert_eq!(admit(19, 500), Admit::Start);
        assert_eq!(admit(20, 500), Admit::Queue);
    }

    #[test]
    fn while_its_last_run_goes_it_skips_or_waits() {
        use Stage::*;
        let mut a = command(9);
        let still = Admit::Skip(Skip::StillRunning);
        for stage in [InLine, Running, WaitingOnYou] {
            assert_eq!(admitted(&a, &event(), &[live(9, stage)]), still);
            assert_eq!(admitted(&a, &Cause::ByHand, &[live(9, stage)]), still);
        }
        a.if_running = IfRunning::Wait;
        for stage in [Running, WaitingOnYou] {
            assert_eq!(admitted(&a, &event(), &[live(9, stage)]), Admit::Queue);
        }
        // One waits at most.
        let line = [live(9, Running), live(9, InLine)];
        assert_eq!(admitted(&a, &event(), &line), still);
    }

    #[test]
    fn a_plan_that_is_nearly_used_starts_no_agent_by_itself() {
        let full = |a: &Automation, cause: &Cause| {
            let mut m = Memory::made(NOW);
            admit(&mut a.clone(), &mut m, cause, &[], 3, true, NOW)
        };
        let skip = Admit::Skip(Skip::UsageNearLimit);
        assert_eq!(full(&agent(9), &event()), skip);
        assert_eq!(full(&agent(9), &Cause::Schedule), skip);
        assert_eq!(full(&command(9), &event()), Admit::Start);
        assert_eq!(full(&agent(9), &Cause::ByHand), Admit::Start);
        let session = Cause::Command { session: None };
        assert_eq!(full(&agent(9), &session), Admit::Start);
    }

    #[test]
    fn only_claudes_plan_can_be_nearly_used() {
        assert!(nearly_used(AgentKind::Claude, Some(90)));
        assert!(!nearly_used(AgentKind::Claude, Some(89)));
        assert!(!nearly_used(AgentKind::Claude, None));
        assert!(!nearly_used(AgentKind::Codex, Some(99)));
    }

    #[test]
    fn a_seventh_event_in_an_hour_turns_it_off() {
        let (mut a, mut m) = (command(9), Memory::made(NOW));
        let mut fire = |a: &mut Automation, cause: &Cause, live: &[Live], at| {
            admit(a, &mut m, cause, live, 3, false, at)
        };
        for i in 0..6 {
            assert_eq!(fire(&mut a, &event(), &[], NOW + i), Admit::Start);
        }
        // A skipped one did not run, and a run by hand is no loop.
        let running = [live(9, Stage::Running)];
        assert_eq!(
            fire(&mut a, &event(), &running, NOW + 6),
            Admit::Skip(Skip::StillRunning)
        );
        assert_eq!(fire(&mut a, &Cause::ByHand, &[], NOW + 7), Admit::Start);
        // The first is an hour ago: there is room for one.
        assert_eq!(fire(&mut a, &event(), &[], NOW + 3600), Admit::Start);
        assert!(a.on);
        assert_eq!(fire(&mut a, &event(), &[], NOW + 3600), Admit::TurnedOff);
        assert!(!a.on && m.off_by_limit);
        assert_eq!(
            turned_off("Review"),
            "Review ran 6 times in an hour and was turned off."
        );
    }

    #[test]
    fn a_schedule_every_five_minutes_is_no_mistake() {
        let (mut a, mut m) = (command(9), Memory::made(NOW));
        for i in 0..12 {
            let at = NOW + i * 300;
            assert_eq!(
                admit(&mut a, &mut m, &Cause::Schedule, &[], 3, false, at),
                Admit::Start
            );
        }
    }

    #[test]
    fn the_first_in_line_that_can_start_does() {
        use Stage::*;
        assert_eq!(next_in_line(&[], 3), None);
        let full = [
            live(1, Running),
            live(2, Running),
            live(3, Running),
            live(4, InLine),
        ];
        assert_eq!(next_in_line(&full, 3), None);
        assert_eq!(next_in_line(&full, 4), Some(3));
        // 1 waits for its own last run; 5 needs nothing from it.
        let own = [live(1, WaitingOnYou), live(1, InLine), live(5, InLine)];
        assert_eq!(next_in_line(&own, 3), Some(2));
        // One without an agent needs no place.
        let mut plain = [full[0], full[1], full[2], full[3], live(5, InLine)];
        plain[4].agent = false;
        assert_eq!(next_in_line(&plain, 3), Some(4));
    }
}
