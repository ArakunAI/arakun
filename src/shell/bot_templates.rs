//! The bots New bot offers to start from. A template is the form filled in
//! and nothing else: what it makes can be made by hand, and no code asks
//! which one a bot came from.

use gpui::SharedString;

use crate::bots::Autonomy;
use crate::bots::automation::Automation;
use crate::bots::autonomy::Preset;
use crate::bots::cron::Cron;
use crate::bots::event::{Kind, ME, Trigger};
use crate::bots::look::{self, Face, Picture};
use crate::bots::record::Agent;
use crate::bots::template::Template;
use crate::schedule::Schedule;
use crate::t;

/// One of Arakun's, with its raccoon's face and the places of its colors: fur,
/// eyes and background.
fn template(
    title: SharedString,
    line: SharedString,
    name: &str,
    identity: SharedString,
    (face, [fur, eyes, background]): (Face, [usize; 3]),
    autonomy: Preset,
    automations: Vec<Automation>,
) -> Template {
    Template {
        title: title.to_string(),
        line: line.to_string(),
        name: name.to_string(),
        identity: identity.to_string(),
        picture: Picture {
            face,
            fur: look::FURS[fur].into(),
            eyes: look::EYES[eyes].into(),
            background: look::BACKGROUNDS[background].into(),
            ..Picture::default()
        },
        autonomy: Autonomy::of(autonomy),
        agent: Agent::default(),
        automations,
    }
}

fn at(name: SharedString, prompt: SharedString, schedule: Schedule, now: u64) -> Automation {
    let mut a = Automation::new(&name, &prompt, now);
    a.schedule = Cron::from_schedule(schedule);
    a
}

fn on(name: SharedString, prompt: SharedString, kinds: &[Kind], now: u64) -> Automation {
    let mut a = Automation::new(&name, &prompt, now);
    a.on = kinds
        .iter()
        .map(|k| {
            let mut t = Trigger::new(*k);
            // A caretaker of the whole team's work would surprise everyone.
            if k.can_be_mine() {
                t.author = vec![ME.into()];
            }
            t
        })
        .collect();
    a
}

/// Every template, in the order the gallery shows them.
pub(super) fn all(now: u64) -> Vec<Template> {
    vec![
        template(
            t!("bots-tpl-caretaker"),
            t!("bots-tpl-caretaker-line"),
            "Pip",
            t!("bots-tpl-caretaker-for"),
            (Face::Classic, [0, 0, 0]),
            Preset::AskFirst,
            vec![
                on(
                    t!("bots-tpl-checks"),
                    t!("bots-tpl-checks-what"),
                    &[Kind::CiFailed],
                    now,
                ),
                on(
                    t!("bots-tpl-reviews"),
                    t!("bots-tpl-reviews-what"),
                    &[Kind::Review, Kind::ReviewComment],
                    now,
                ),
                on(
                    t!("bots-tpl-conflicts"),
                    t!("bots-tpl-conflicts-what"),
                    &[Kind::PrConflicted],
                    now,
                ),
                on(
                    t!("bots-tpl-ready"),
                    t!("bots-tpl-ready-what"),
                    &[Kind::CiPassed, Kind::Review],
                    now,
                ),
            ],
        ),
        template(
            t!("bots-tpl-reviewer"),
            t!("bots-tpl-reviewer-line"),
            "Otto",
            t!("bots-tpl-reviewer-for"),
            (Face::Tech, [3, 1, 2]),
            Preset::AskFirst,
            vec![on(
                t!("bots-tpl-requested"),
                t!("bots-tpl-requested-what"),
                &[Kind::ReviewRequested],
                now,
            )],
        ),
        template(
            t!("bots-tpl-triage"),
            t!("bots-tpl-triage-line"),
            "Scout",
            t!("bots-tpl-triage-for"),
            (Face::Classic, [1, 0, 1]),
            Preset::AskFirst,
            vec![on(
                t!("bots-tpl-issues"),
                t!("bots-tpl-issues-what"),
                &[Kind::IssueOpened],
                now,
            )],
        ),
        template(
            t!("bots-tpl-morning"),
            t!("bots-tpl-morning-line"),
            "Luna",
            t!("bots-tpl-morning-for"),
            (Face::Classic, [5, 2, 3]),
            Preset::OnlyTell,
            vec![at(
                t!("bots-tpl-morning"),
                t!("bots-tpl-morning-what"),
                Schedule::Weekdays { hour: 9, minute: 0 },
                now,
            )],
        ),
        template(
            t!("bots-tpl-deps"),
            t!("bots-tpl-deps-line"),
            "Rusty",
            t!("bots-tpl-deps-for"),
            (Face::Tech, [2, 5, 4]),
            Preset::AskFirst,
            vec![at(
                t!("bots-tpl-deps-check"),
                t!("bots-tpl-deps-what"),
                Schedule::Weekly {
                    day: 1,
                    hour: 9,
                    minute: 0,
                },
                now,
            )],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::{Automations, record};

    #[test]
    fn every_template_makes_a_bot_that_can_be_saved() {
        for t in all(1) {
            assert!(record::check_name(&t.name).is_ok(), "{}", t.name);
            assert!(!t.picture.is_lost(), "{}", t.name);
            assert!(
                t.identity.chars().count() <= record::IDENTITY_MAX,
                "{}",
                t.name
            );
            let mut list = Automations::default();
            for a in t.automations {
                assert!(a.enabled && (a.schedule.is_some() || !a.on.is_empty()));
                list.add(a, 1).unwrap();
            }
            assert!(!list.list.is_empty());
        }
    }

    #[test]
    fn a_caretaker_acts_only_on_the_persons_own_pull_requests() {
        let caretaker = &all(1)[0];
        assert_eq!(caretaker.automations.len(), 4);
        for a in &caretaker.automations {
            assert!(a.on.iter().all(Trigger::only_mine), "{}", a.name);
        }
        // Issues others open and reviews they ask for are never the
        // person's own.
        let theirs = [1, 2].map(|i| all(1)[i].automations[0].on[0].clone());
        assert!(theirs.iter().all(|t| t.author.is_empty()));
    }
}
