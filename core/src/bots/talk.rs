//! What a group's leader and its members said to each other, as threads the
//! person can read: one for each thing they asked for, in the order it was
//! said.

use super::group::{Group, How, Said, State, Task};

/// How a thread stands, for its one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stand {
    /// So many are at it.
    Working(usize),
    /// A member's question waits for an answer.
    Asks,
    /// Ids of the members whose last word was that, each once.
    Failed(Vec<String>),
    Stopped(Vec<String>),
    /// All of it came back.
    Over,
}

/// The thread of one request of the person.
#[derive(Clone, Debug)]
pub struct Talk<'a> {
    /// When the person asked for it.
    pub thread: u64,
    /// Every line, with the task it is of.
    pub lines: Vec<(&'a Task, &'a Said)>,
}

impl How {
    /// Said by one of them, and not something done about it.
    pub fn is_message(self) -> bool {
        matches!(
            self,
            How::Given | How::Answered | How::Question | How::Failed
        )
    }

    fn starts_work(self) -> bool {
        matches!(self, How::Given | How::Resumed)
    }

    fn ends_work(self) -> bool {
        self.is_message() && self != How::Given || matches!(self, How::Stopped | How::CalledOff)
    }
}

impl<'a> Talk<'a> {
    /// The tasks that are in it now, and not in a later one.
    pub fn tasks(&self) -> Vec<&'a Task> {
        let mut out: Vec<&Task> = Vec::new();
        for (t, _) in &self.lines {
            if t.thread() == self.thread && !out.iter().any(|o| o.id == t.id) {
                out.push(t);
            }
        }
        out
    }

    /// The members in it, in the order they came in.
    pub fn members(&self) -> Vec<&'a str> {
        each_once(self.lines.iter().map(|(t, _)| t.member.as_str()))
    }

    pub fn messages(&self) -> usize {
        self.lines
            .iter()
            .filter(|(_, s)| s.how.is_message())
            .count()
    }

    pub fn stand(&self) -> Stand {
        let tasks = self.tasks();
        let with = |state| tasks.iter().filter(move |t| t.state == state);
        let working = tasks.iter().filter(|t| t.state.is_active()).count();
        let who = |state| -> Vec<String> {
            let ids = each_once(with(state).map(|t| t.member.as_str()));
            ids.into_iter().map(str::to_string).collect()
        };
        if working > 0 {
            Stand::Working(working)
        } else if with(State::Asks).next().is_some() {
            Stand::Asks
        } else if with(State::Failed).next().is_some() {
            Stand::Failed(who(State::Failed))
        } else if with(State::Stopped).next().is_some() {
            Stand::Stopped(who(State::Stopped))
        } else {
            Stand::Over
        }
    }

    /// The seconds somebody was at it: two at once count once.
    pub fn worked(&self) -> u64 {
        let mut spans: Vec<(u64, u64)> = Vec::new();
        for (i, (t, s)) in self.lines.iter().enumerate() {
            let end = self.lines[i + 1..]
                .iter()
                .find(|(o, e)| o.id == t.id && e.how.ends_work());
            if s.how.starts_work()
                && let Some((_, end)) = end
            {
                spans.push((s.at, end.at));
            }
        }
        spans.sort_unstable();
        let (mut sum, mut until) = (0, 0);
        for (from, to) in spans {
            let from = from.max(until);
            sum += to.saturating_sub(from);
            until = until.max(to);
        }
        sum
    }
}

fn each_once<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for id in ids {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

impl Group {
    /// Its threads, oldest first: all of them, or those about `item`, with
    /// only what was said about it.
    pub fn talks(&self, item: Option<u32>) -> Vec<Talk<'_>> {
        let tasks = self.tasks.iter();
        let mut lines: Vec<(&Task, &Said)> = tasks
            .filter(|t| item.is_none() || t.item == item)
            .flat_map(|t| t.talk.iter().map(move |s| (t, s)))
            .collect();
        lines.sort_by_key(|(_, s)| (s.thread, s.at));
        let mut out: Vec<Talk> = Vec::new();
        for (t, s) in lines {
            match out.last_mut().filter(|o| o.thread == s.thread) {
                Some(o) => o.lines.push((t, s)),
                None => out.push(Talk {
                    thread: s.thread,
                    lines: vec![(t, s)],
                }),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::group::Request;
    use super::super::item::By;
    use super::*;

    fn group() -> Group {
        Group {
            name: "Shop".into(),
            leader: "pip".into(),
            members: ["fern", "ivy"].map(String::from).into(),
            ..Group::default()
        }
    }

    fn asks(g: &mut Group, at: u64, item: Option<u32>) {
        g.asked(Request {
            at,
            item,
            ..Request::default()
        });
    }

    fn hows(t: &Talk) -> Vec<How> {
        t.lines.iter().map(|(_, s)| s.how).collect()
    }

    #[test]
    fn an_answer_goes_on_in_its_thread_and_something_new_opens_another() {
        let mut g = group();
        asks(&mut g, 100, None);
        g.give("fern", "The hours", None, None, 101).unwrap();
        g.give("ivy", "The total", None, None, 101).unwrap();
        g.sent(1, "s1", 102);
        g.sent(2, "s2", 102);
        assert_eq!(g.talks(None)[0].stand(), Stand::Working(2));
        g.ended(1, State::Done, "I looked.\n**Question:** which days?", 110);
        g.ended(2, State::Done, "Done, 14 tests pass", 120);
        let talk = &g.talks(None)[0];
        assert_eq!(talk.stand(), Stand::Asks);
        assert_eq!(talk.lines[2].1.text, "I looked.\nwhich days?");

        // The person answers in the chat, and the leader passes it on.
        asks(&mut g, 200, None);
        g.go_on(1, "Monday to Saturday", 201).unwrap();
        g.sent(1, "s1", 202);
        g.ended(1, State::Done, "Written", 211);
        let talks = g.talks(None);
        assert_eq!(talks.len(), 1);
        assert_eq!((talks[0].thread, talks[0].messages()), (100, 6));
        assert_eq!(talks[0].members(), ["fern", "ivy"]);
        assert_eq!(talks[0].stand(), Stand::Over);
        assert_eq!(talks[0].worked(), 19 + 10);

        // More of the same task for a new request is in the new thread.
        asks(&mut g, 300, None);
        g.go_on(1, "Now the README", 301).unwrap();
        let talks = g.talks(None);
        assert_eq!((talks[0].thread, talks[1].thread), (100, 300));
        assert_eq!(talks[1].stand(), Stand::Working(1));
        assert_eq!(talks[0].stand(), Stand::Over);
    }

    #[test]
    fn what_is_said_on_an_item_goes_on_with_its_thread() {
        let mut g = group();
        asks(&mut g, 100, None);
        g.give("fern", "a", None, Some(3), 101).unwrap();
        g.give("ivy", "b", None, Some(4), 101).unwrap();
        g.sent(1, "s1", 102);
        g.ended(1, State::Done, "ok", 103);
        asks(&mut g, 200, Some(3));
        g.give("ivy", "more", None, None, 201).unwrap();
        assert_eq!(g.talks(None).len(), 1);
        let about = g.talks(Some(3));
        assert_eq!((about.len(), about[0].messages()), (1, 3));
        assert_eq!(g.talks(Some(4))[0].messages(), 1);
    }

    #[test]
    fn the_thread_says_who_stopped_it_and_what_the_person_allowed() {
        let mut g = group();
        asks(&mut g, 100, None);
        g.give("fern", "a", None, None, 101).unwrap();
        g.sent(1, "s1", 102);
        g.stop(1, By::Person, 103).unwrap();
        g.stop(1, By::Person, 103).unwrap();
        g.ended(1, State::Stopped, "", 104);
        assert_eq!(hows(&g.talks(None)[0]), [How::Given, How::Stopped]);
        assert_eq!(
            g.talks(None)[0].stand(),
            Stand::Stopped(vec!["fern".into()])
        );

        g.resume(1, 110).unwrap();
        assert!(g.resume(1, 110).is_err(), "it goes on already");
        assert!(g.to_send()[0].say.as_deref().unwrap().contains("go on"));
        g.sent(1, "s1", 111);
        g.ended(1, State::Failed, "No permission", 112);
        assert!(g.decided("s1", true, "Push x", 120));
        assert!(!g.decided("s9", true, "Push x", 120));
        let talks = g.talks(None);
        assert_eq!(
            hows(&talks[0])[2..],
            [How::Resumed, How::Failed, How::Allowed]
        );
        assert_eq!(talks[0].stand(), Stand::Failed(vec!["fern".into()]));
        assert_eq!(talks[0].worked(), 2 + 2);

        // Stopped in the member's own session, or by the leader.
        g.give("ivy", "b", None, None, 130).unwrap();
        g.sent(2, "s2", 131);
        g.ended(2, State::Stopped, "", 132);
        g.give("ivy", "c", None, None, 140).unwrap();
        g.stop(3, By::Bot, 141).unwrap();
        let talks = g.talks(None);
        let last: Vec<How> = hows(&talks[0]).into_iter().rev().take(4).collect();
        assert_eq!(last, [How::CalledOff, How::Given, How::Stopped, How::Given]);
    }

    #[test]
    fn a_thread_from_before_reads_as_none() {
        let old = r#"{"id":1,"leader":"pip","members":["fern"],"request":{"at":5,"item":null},
            "next":2,"tasks":[{"id":1,"member":"fern","title":"a","state":"done","reply":"ok"}]}"#;
        let g: Group = serde_json::from_str(old).unwrap();
        assert!(g.talks(None).is_empty());
    }
}
