//! Sessions an agent opens with `arakun agent` and the session that opened
//! them, their opener (`Session::opened_by`). The opener watches them
//! (`arakun agent wait`, `pending`, `approve`), so the sidebar folds them
//! under its row and leaves them out of Needs you. A question from one goes
//! up to the person, on that row, only once its opener can't answer it.
//! Settings › Appearance can list them like the rest instead.

use gpui::SharedString;

use crate::model::Status;
use crate::settings::AgentSessions;

/// Whether the sidebar folds sessions under their opener.
pub fn on() -> bool {
    crate::settings::read(|s| s.general.agent_sessions) == AgentSessions::Nested
}

/// What a session that has an opener in the list knows of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nest {
    /// The first session of its line of openers: the row it folds under.
    pub root: SharedString,
    /// Its opener is still in a turn, so it can answer a question.
    pub answered: bool,
    /// The root's row is listed (not archived), so this one folds under it.
    pub folded: bool,
}

/// A session, as far as working out its opener goes.
pub struct Member<'a> {
    pub id: &'a str,
    pub opened_by: Option<&'a str>,
    pub status: Status,
    /// Its state as a row shows it on its own, a turn not read yet as
    /// needing the person (`Session::shown_status`).
    pub shown: Status,
    pub settled: bool,
}

/// Where a session goes in the sidebar (`place`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub nest: Option<Nest>,
    /// What it asks of the person (`Session::attention`).
    pub attention: Status,
    /// What its row shows, the sessions folded under it included; `None`
    /// when it folds under its opener's row instead.
    pub row: Option<Status>,
    /// The members folded under its row, in the list's order.
    pub kids: Vec<usize>,
}

/// Places every member: under its opener's row, or in a row of its own
/// that carries up what the sessions folded under it ask. With `on` unset
/// (Settings › Appearance) each is a row like any other.
pub fn place(members: &[Member], on: bool) -> Vec<Placed> {
    let nests = if on {
        nests(members)
    } else {
        vec![None; members.len()]
    };
    let mut placed: Vec<Placed> = members
        .iter()
        .zip(nests)
        .map(|(m, nest)| {
            let attention = match &nest {
                Some(n) => attention(m.status, n.answered),
                None => m.shown,
            };
            Placed {
                nest,
                attention,
                row: None,
                kids: Vec::new(),
            }
        })
        .collect();
    for i in 0..members.len() {
        let root = match &placed[i].nest {
            Some(n) if n.folded && !members[i].settled => &n.root,
            _ => continue,
        };
        if let Some(r) = members.iter().position(|m| m.id == root.as_ref()) {
            placed[r].kids.push(i);
        }
    }
    for i in 0..members.len() {
        let folded = placed[i]
            .nest
            .as_ref()
            .is_some_and(|n| n.folded && !members[i].settled);
        let kids: Vec<Status> = placed[i]
            .kids
            .iter()
            .map(|&k| placed[k].attention)
            .collect();
        placed[i].row = (!folded).then(|| lead(placed[i].attention, &kids));
    }
    placed
}

/// Whether an opener can still answer what a session it opened asks: it is
/// in a turn, working or itself waiting on the person. One that finished or
/// failed may never read the question.
pub fn answers(status: Status, settled: bool) -> bool {
    !settled && matches!(status, Status::Working | Status::NeedsInput)
}

/// Each member's nest, in their order: `None` for one with no opener in the
/// list, whose opener was deleted, or that names itself.
pub fn nests(members: &[Member]) -> Vec<Option<Nest>> {
    let index = |id: &str| members.iter().position(|m| m.id == id);
    let opener = |i: usize| {
        let m = &members[i];
        m.opened_by.filter(|o| *o != m.id).and_then(index)
    };
    (0..members.len())
        .map(|i| {
            let direct = opener(i)?;
            // Up the line of openers to the first; a loop, which a hand
            // edit could make, stops where it comes back.
            let mut root = direct;
            let mut seen = vec![i, direct];
            while let Some(up) = opener(root).filter(|up| !seen.contains(up)) {
                seen.push(up);
                root = up;
            }
            let (d, r) = (&members[direct], &members[root]);
            Some(Nest {
                root: r.id.to_string().into(),
                answered: answers(d.status, d.settled),
                folded: !r.settled,
            })
        })
        .collect()
}

/// What a session with an opener asks of the person: a question only when
/// its opener can't answer it, and its work as work. A finished turn, read
/// or not, and a failure are its opener's to see.
pub fn attention(status: Status, answered: bool) -> Status {
    match status {
        Status::NeedsInput if !answered => Status::NeedsInput,
        Status::NeedsInput | Status::Working => Status::Working,
        Status::Idle | Status::Error => Status::Idle,
    }
}

/// The state of an opener's row: its own (`own`), unless a session folded
/// under it asks the person something, or it rests while they work.
/// `kids` are those sessions' [`attention`].
pub fn lead(own: Status, kids: &[Status]) -> Status {
    if kids.contains(&Status::NeedsInput) {
        Status::NeedsInput
    } else if own == Status::Idle && kids.contains(&Status::Working) {
        Status::Working
    } else {
        own
    }
}

/// How many of the sessions folded under a row ask the person something.
pub fn asks(kids: &[Status]) -> usize {
    kids.iter().filter(|s| **s == Status::NeedsInput).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Status::*;

    fn member<'a>(id: &'a str, opened_by: Option<&'a str>, status: Status) -> Member<'a> {
        Member {
            id,
            opened_by,
            status,
            shown: status,
            settled: false,
        }
    }

    #[test]
    fn a_session_nests_under_the_one_that_opened_it() {
        let members = [
            member("chief", None, Working),
            member("w1", Some("chief"), Idle),
            member("plain", None, Idle),
        ];
        let placed = nests(&members);
        assert_eq!(placed[0], None);
        assert_eq!(
            placed[1],
            Some(Nest {
                root: "chief".into(),
                answered: true,
                folded: true,
            })
        );
        assert_eq!(placed[2], None);
    }

    #[test]
    fn a_session_whose_opener_was_deleted_is_on_its_own() {
        let members = [member("w1", Some("gone"), NeedsInput)];
        assert_eq!(nests(&members), [None]);
        let itself = [member("w1", Some("w1"), Idle)];
        assert_eq!(nests(&itself), [None]);
    }

    #[test]
    fn a_line_of_openers_folds_under_the_first() {
        let members = [
            member("chief", None, Idle),
            member("lead", Some("chief"), Working),
            member("w1", Some("lead"), NeedsInput),
        ];
        let placed = nests(&members);
        let w1 = placed[2].as_ref().unwrap();
        assert_eq!(w1.root, "chief");
        // Its own opener, still working, is the one that answers it.
        assert!(w1.answered);
        assert!(!placed[1].as_ref().unwrap().answered);
        // A loop stops where it comes back.
        let looped = [member("a", Some("b"), Idle), member("b", Some("a"), Idle)];
        assert_eq!(nests(&looped)[0].as_ref().unwrap().root, "b");
    }

    #[test]
    fn an_archived_or_finished_opener_answers_nothing() {
        assert!(answers(Working, false));
        assert!(answers(NeedsInput, false));
        assert!(!answers(Idle, false));
        assert!(!answers(Error, false));
        assert!(!answers(Working, true));
        let mut members = [
            member("chief", None, Working),
            member("w1", Some("chief"), Idle),
        ];
        members[0].settled = true;
        let w1 = nests(&members)[1].clone().unwrap();
        assert!(!w1.answered);
        assert!(!w1.folded, "an archived opener's row isn't listed");
    }

    #[test]
    fn only_a_question_its_opener_cant_answer_needs_the_person() {
        // The opener answers it: nothing goes up, work stays work.
        assert_eq!(attention(NeedsInput, true), Working);
        assert_eq!(attention(Working, true), Working);
        assert_eq!(attention(Idle, true), Idle);
        assert_eq!(attention(Error, true), Idle);
        // The opener finished or is gone: the question goes up.
        assert_eq!(attention(NeedsInput, false), NeedsInput);
        // A finished or failed turn never does.
        assert_eq!(attention(Idle, false), Idle);
        assert_eq!(attention(Error, false), Idle);
    }

    /// The rows that Needs you lists: those that want the person.
    fn needs_you(members: &[Member], on: bool) -> Vec<String> {
        place(members, on)
            .iter()
            .zip(members)
            .filter(|(p, _)| p.row == Some(NeedsInput))
            .map(|(_, m)| m.id.to_string())
            .collect()
    }

    /// An orchestrator and the workers it started, each finished with a
    /// turn nobody read, as in Needs you filled with 25 rows.
    fn chief_and_workers(chief: Status) -> Vec<Member<'static>> {
        const IDS: [&str; 4] = ["w1", "w2", "w3", "w4"];
        let mut members = vec![member("chief", None, chief)];
        for id in IDS {
            let mut w = member(id, Some("chief"), Idle);
            w.shown = NeedsInput;
            members.push(w);
        }
        members
    }

    #[test]
    fn workers_an_orchestrator_started_stay_out_of_needs_you() {
        for chief in [Working, Idle] {
            let members = chief_and_workers(chief);
            assert!(needs_you(&members, true).is_empty(), "{chief:?}");
            let placed = place(&members, true);
            assert_eq!(placed[0].kids, [1, 2, 3, 4]);
            assert!(placed[1..].iter().all(|p| p.row.is_none()));
        }
        // A plain session that finished unread still needs the person.
        let mut plain = member("plain", None, Idle);
        plain.shown = NeedsInput;
        assert_eq!(needs_you(&[plain], true), ["plain"]);
    }

    #[test]
    fn a_question_its_opener_cant_answer_goes_up_on_the_openers_row() {
        let mut members = chief_and_workers(Working);
        members[2].status = NeedsInput;
        // The orchestrator is in a turn: it answers (`arakun agent approve`).
        assert!(needs_you(&members, true).is_empty());
        assert_eq!(place(&members, true)[0].row, Some(Working));
        // It finished: the question goes up on its row, not the worker's.
        members[0].status = Idle;
        members[0].shown = Idle;
        assert_eq!(needs_you(&members, true), ["chief"]);
        let placed = place(&members, true);
        assert_eq!(placed[2].row, None);
        let kids: Vec<Status> = placed[0]
            .kids
            .iter()
            .map(|&k| placed[k].attention)
            .collect();
        assert_eq!(asks(&kids), 1);
    }

    #[test]
    fn without_its_opener_a_session_is_listed_like_any_other() {
        // Deleted: its own row again, with all it asks.
        let mut members = chief_and_workers(Working);
        members.remove(0);
        assert_eq!(needs_you(&members, true), ["w1", "w2", "w3", "w4"]);
        // Archived: no row to fold under, so only a question goes up.
        let mut members = chief_and_workers(Working);
        members[0].settled = true;
        assert!(needs_you(&members, true).is_empty());
        members[3].status = NeedsInput;
        assert_eq!(needs_you(&members, true), ["w3"]);
    }

    #[test]
    fn the_setting_lists_them_like_the_rest() {
        let members = chief_and_workers(Working);
        assert_eq!(needs_you(&members, false), ["w1", "w2", "w3", "w4"]);
        assert!(
            place(&members, false)
                .iter()
                .all(|p| p.nest.is_none() && p.kids.is_empty())
        );
    }

    #[test]
    fn the_openers_row_says_what_its_sessions_need() {
        assert_eq!(lead(Idle, &[]), Idle);
        assert_eq!(lead(Idle, &[Idle, Working]), Working);
        assert_eq!(lead(Error, &[Working]), Error);
        assert_eq!(lead(Working, &[NeedsInput, Idle]), NeedsInput);
        assert_eq!(lead(NeedsInput, &[Idle]), NeedsInput);
        assert_eq!(asks(&[NeedsInput, Working, NeedsInput]), 2);
    }
}
