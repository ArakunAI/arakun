//! What a session is for. Code is how every session ran before there was a
//! choice; the others tell the agent the person wants something other than
//! code from it, so it talks, researches, writes or plans instead.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Focus {
    #[default]
    Code,
    Talk,
    Research,
    Write,
    Plan,
}

impl Focus {
    pub const ALL: [Focus; 5] = [
        Focus::Code,
        Focus::Talk,
        Focus::Research,
        Focus::Write,
        Focus::Plan,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Focus::Code => "code",
            Focus::Talk => "talk",
            Focus::Research => "research",
            Focus::Write => "write",
            Focus::Plan => "plan",
        }
    }

    /// An unknown id, from a newer Arakun, reads as Code: what sessions did before.
    pub fn from_id(id: &str) -> Focus {
        Focus::ALL
            .into_iter()
            .find(|f| f.id() == id)
            .unwrap_or_default()
    }

    /// What the agent is told about the session; Code adds nothing, so its
    /// sessions get exactly what they got before focus existed.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Focus::Code => None,
            Focus::Talk => Some(TALK),
            Focus::Research => Some(RESEARCH),
            Focus::Write => Some(WRITE),
            Focus::Plan => Some(PLAN),
        }
    }

    /// How Arakun's own agent introduces itself in its system prompt.
    pub fn role(self) -> &'static str {
        match self {
            Focus::Code => "a coding agent",
            Focus::Talk => "an assistant the user talks things through with",
            Focus::Research => "a research assistant",
            Focus::Write => "a writing assistant",
            Focus::Plan => "a planning assistant",
        }
    }
}

const TALK: &str = "\
This session is for talking things through, not a coding task. Answer \
directly and briefly, ask when something is unclear, and use tools only when the \
user asks for something they need or the answer depends on a file or the web. \
Don't change files unless asked.";

const RESEARCH: &str = "\
This session is research, not a coding task. Find and read sources (the web, \
files in this folder), compare what they say, and cite each claim with where it \
came from. Say what is uncertain or disputed. When the findings are long, write \
them to a Markdown file in this folder and summarize them in the reply.";

const WRITE: &str = "\
This session is writing, not a coding task. Draft and revise documents in this \
folder with the user: keep their voice, change only what they asked for, and \
show what changed. Prefer Markdown files unless the user names another format.";

const PLAN: &str = "\
This session is planning, not a coding task. Help the user think the work \
through: the goal, the options with what each costs, a recommendation, and the \
steps with what each needs. Don't start doing the work. When the plan is \
settled, write it to a Markdown file in this folder.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_adds_nothing_and_every_other_focus_says_what_it_is_for() {
        assert_eq!(Focus::Code.note(), None);
        for f in Focus::ALL.into_iter().skip(1) {
            let note = f.note().expect("a note for every focus but Code");
            assert!(note.contains("not a coding task"), "{f:?}");
        }
        assert_eq!(Focus::Code.role(), "a coding agent");
    }

    #[test]
    fn ids_round_trip_and_unknown_ones_read_as_code() {
        for f in Focus::ALL {
            assert_eq!(Focus::from_id(f.id()), f);
            assert_eq!(
                serde_json::to_string(&f).unwrap(),
                format!("\"{}\"", f.id())
            );
        }
        assert_eq!(Focus::from_id("draw"), Focus::Code);
        assert_eq!(Focus::from_id(""), Focus::Code);
    }
}
