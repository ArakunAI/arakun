//! The issue a session works on, and how it got it. A session started from an
//! issue keeps it; a pick by hand wins over that and survives a restart; with
//! neither, a Linear key in the branch name links it, read fresh each time so
//! a renamed branch follows. Unlinking by hand is remembered too, or the
//! branch key would bring the issue straight back.

use gpui::SharedString;
use serde::{Deserialize, Serialize};

/// An issue in Linear (`ENG-412`) or on GitHub (`owner/repo#12`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IssueRef {
    Linear { id: String },
    GitHub { repo: String, number: u64 },
}

impl IssueRef {
    /// The short name a row shows: `ENG-412`, or `#12` for GitHub.
    pub fn key(&self) -> SharedString {
        match self {
            IssueRef::Linear { id } => id.clone().into(),
            IssueRef::GitHub { number, .. } => format!("#{number}").into(),
        }
    }

    /// The Linear identifier, when it is a Linear issue.
    pub fn linear_id(&self) -> Option<&str> {
        match self {
            IssueRef::Linear { id } => Some(id),
            IssueRef::GitHub { .. } => None,
        }
    }
}

/// How the session got its issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// It was started from the issue.
    Start,
    /// Someone picked it in the panel.
    Manual,
    /// Read from the branch name; never saved.
    Branch,
}

/// What a session keeps about its issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "link", rename_all = "snake_case")]
pub enum IssueLink {
    Linked {
        issue: IssueRef,
        source: Source,
    },
    /// Unlinked by hand: no branch key links it again.
    Unlinked,
}

impl IssueLink {
    pub fn start(issue: IssueRef) -> Self {
        IssueLink::Linked {
            issue,
            source: Source::Start,
        }
    }

    pub fn manual(issue: IssueRef) -> Self {
        IssueLink::Linked {
            issue,
            source: Source::Manual,
        }
    }

    /// The saved issue, if any.
    pub fn issue(&self) -> Option<&IssueRef> {
        match self {
            IssueLink::Linked { issue, .. } => Some(issue),
            IssueLink::Unlinked => None,
        }
    }
}

/// The issue a session works on now: what was saved, else a Linear key in its
/// branch whose team the signed-in Linear account has.
pub fn effective(
    saved: Option<&IssueLink>,
    branch: Option<&str>,
    teams: &[String],
) -> Option<(IssueRef, Source)> {
    match saved {
        Some(IssueLink::Linked { issue, source }) => Some((issue.clone(), *source)),
        Some(IssueLink::Unlinked) => None,
        None => branch
            .and_then(|b| branch_key(b, teams))
            .map(|id| (IssueRef::Linear { id }, Source::Branch)),
    }
}

/// The first Linear key in a branch name (`ara-412-login-loop` → `ARA-412`),
/// counted only for a team in `teams`, so `fix/utf-8` stays a branch.
pub fn branch_key(branch: &str, teams: &[String]) -> Option<String> {
    let words: Vec<&str> = branch
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.windows(2).find_map(|pair| {
        let team = pair[0].to_ascii_uppercase();
        let number = pair[1];
        let known = teams.iter().any(|t| t.eq_ignore_ascii_case(&team));
        let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        (known && digits && !number.starts_with('0')).then(|| format!("{team}-{number}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn teams() -> Vec<String> {
        vec!["ARA".into(), "ENG".into()]
    }

    #[test]
    fn a_branch_key_links_when_the_team_is_known() {
        let got = effective(None, Some("ara-412-login-loop"), &teams());
        assert_eq!(
            got,
            Some((
                IssueRef::Linear {
                    id: "ARA-412".into()
                },
                Source::Branch
            ))
        );
        assert_eq!(
            branch_key("feat/ENG-7-x", &teams()).as_deref(),
            Some("ENG-7")
        );
    }

    #[test]
    fn words_that_only_look_like_keys_stay_branches() {
        assert_eq!(branch_key("fix/utf-8", &teams()), None);
        assert_eq!(branch_key("fix/sha-256", &teams()), None);
        assert_eq!(branch_key("ara-0", &teams()), None);
        assert_eq!(branch_key("ara-412", &[]), None, "signed out: no teams");
    }

    #[test]
    fn the_first_of_two_keys_wins() {
        assert_eq!(
            branch_key("ara-12-and-ara-14", &teams()).as_deref(),
            Some("ARA-12")
        );
    }

    #[test]
    fn a_pick_by_hand_wins_over_the_branch_and_survives_a_save() {
        let picked = IssueLink::manual(IssueRef::Linear { id: "ARA-9".into() });
        let saved = serde_json::to_string(&picked).unwrap();
        let back: IssueLink = serde_json::from_str(&saved).unwrap();
        let got = effective(Some(&back), Some("ara-412-x"), &teams());
        assert_eq!(
            got,
            Some((IssueRef::Linear { id: "ARA-9".into() }, Source::Manual))
        );
    }

    #[test]
    fn unlinking_keeps_the_branch_key_away() {
        let saved = serde_json::to_string(&IssueLink::Unlinked).unwrap();
        let back: IssueLink = serde_json::from_str(&saved).unwrap();
        assert_eq!(effective(Some(&back), Some("ara-412-x"), &teams()), None);
    }

    #[test]
    fn a_github_issue_shows_its_number() {
        let issue = IssueRef::GitHub {
            repo: "o/r".into(),
            number: 12,
        };
        assert_eq!(issue.key().as_ref(), "#12");
        assert_eq!(issue.linear_id(), None);
    }
}
