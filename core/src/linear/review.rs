//! A review of an issue's open pull request, asked for in Linear:
//! `@Arakun review` on the issue, or a reply of `review`. The session reads
//! and runs things on the pull request's branch but changes nothing. Its
//! review waits in Arakun as a draft, as the GitHub tab's agent reviews do,
//! and nothing goes to GitHub until the person replies `post`. A reply of
//! `discard` drops the draft.
//!
//! The words are tasks of [`super::task`]; the prompt is
//! [`crate::github::prompts::delegated_review_prompt`]. The draft's findings
//! come in a fixed shape (a summary, then one `` `file:line` `` item each), so
//! posting can put each on its line.

/// Most findings that go on their lines in one review. More stay in the text.
pub const MAX_INLINE: usize = 30;

/// One finding of a draft, for its line in the diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// From the repository's root, as the diff names it.
    pub path: String,
    /// In the new version of the file.
    pub line: u32,
    pub text: String,
}

/// The findings of a review written in the asked shape: a list item that
/// starts with `` `path:line` ``, its text after it, and the lines indented
/// under it. Anything else stays only in the review's text.
pub fn findings(body: &str) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    let mut open = false;
    for line in body.lines() {
        if let Some(f) = finding(line) {
            out.push(f);
            open = true;
        } else if open && line.starts_with("  ") && !line.trim().is_empty() {
            let last = out.last_mut().expect("open means one was pushed");
            last.text.push('\n');
            last.text.push_str(line.trim());
        } else {
            open = false;
        }
    }
    out
}

/// The findings that go on their lines, at most [`MAX_INLINE`], and how
/// many the review has in all.
pub fn on_lines(body: &str) -> (Vec<Finding>, usize) {
    let mut all = findings(body);
    let found = all.len();
    all.truncate(MAX_INLINE);
    (all, found)
}

fn finding(line: &str) -> Option<Finding> {
    let item = line
        .trim_start()
        .strip_prefix(['-', '*'])?
        .strip_prefix(' ')?
        .trim_start();
    let (place, text) = match item.strip_prefix('`') {
        Some(quoted) => quoted.split_once('`')?,
        // Unquoted, the place may end in the `:` before the text.
        None => item
            .split_once(char::is_whitespace)
            .map(|(place, text)| (place.trim_end_matches(':'), text))?,
    };
    let (path, number) = place.rsplit_once(':')?;
    let line: u32 = number.parse().ok().filter(|n| *n > 0)?;
    let text = text
        .trim_start()
        .trim_start_matches(['—', '–', '-', ':'])
        .trim();
    (safe_path(path) && !text.is_empty()).then(|| Finding {
        path: path.to_string(),
        line,
        text: text.to_string(),
    })
}

/// A path inside the repository: relative, without `..` or a backslash.
fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ' ', '`'])
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// The branch's head moved while the review ran: the session changed what
/// it was asked only to read.
pub fn moved_line(branch: &str) -> String {
    format!(
        "The review session moved the branch {branch} while it ran, though it was asked \
         only to read. Check the branch before you post the review."
    )
}

/// `post` or `discard` in a session with no pull request.
pub fn no_pr_line() -> String {
    "This session has no pull request with a draft review. Reply `review` to write one.".into()
}

pub fn no_draft_line(computer: &str, number: u64) -> String {
    format!("There is no draft review of #{number} on {computer}. Reply `review` to write one.")
}

pub fn still_working_line() -> String {
    "The session is still at work. Reply `post` or `discard` once it is done.".into()
}

/// `inline` of the draft's `found` findings went on their lines.
pub fn posted_line(number: u64, inline: usize, found: usize) -> String {
    let on_lines = match (inline, found) {
        (_, 0) => String::new(),
        (0, _) => ", with its findings in the text: GitHub refused them on their lines".into(),
        (1, 1) => ", with its finding on its line".into(),
        (i, f) if i == f => format!(", with its {f} findings on their lines"),
        (i, f) => format!(", with {i} of its {f} findings on their lines"),
    };
    format!("Posted the review on #{number} as a comment{on_lines}.")
}

pub fn post_failed_line(reason: &str) -> String {
    format!(
        "Could not post the review: {}. The draft is kept.",
        super::start::reason(reason, std::env::home_dir().as_deref())
    )
}

pub fn discard_failed_line(reason: &str) -> String {
    format!(
        "Could not drop the draft review: {}",
        super::start::reason(reason, std::env::home_dir().as_deref())
    )
}

pub fn discarded_line(number: u64) -> String {
    format!("Dropped the draft review of #{number}. Nothing went to GitHub.")
}

/// `arakun server` has no draft reviews: the GitHub tab keeps them.
pub fn server_line(computer: &str) -> String {
    format!(
        "Reviews from Linear run in the Arakun app for now, not on {computer}. Map this \
         project on a computer that runs the app, then ask again."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findings_are_read_in_the_asked_shape() {
        let body = "The change adds a cache.\n\n\
                    - `src/cache.rs:42` The lock is held across the await.\n  \
                    Take it after the read.\n\
                    - `src/lib.rs:7` — Unused import.\n\
                    * src/main.rs:3: A plain one.\n\
                    - A point with no line.\n\
                    - `../etc/passwd:1` Outside.\n\
                    - `/abs.rs:1` Absolute.\n\
                    - `src/a.rs:0` No line zero.\n\
                    - `src/a.rs:x` Not a line.\n\
                    - `src/a.rs:5`\n\
                    Not indented, so not part of it.";
        assert_eq!(
            findings(body),
            [
                Finding {
                    path: "src/cache.rs".into(),
                    line: 42,
                    text: "The lock is held across the await.\nTake it after the read.".into(),
                },
                Finding {
                    path: "src/lib.rs".into(),
                    line: 7,
                    text: "Unused import.".into(),
                },
                Finding {
                    path: "src/main.rs".into(),
                    line: 3,
                    text: "A plain one.".into(),
                },
            ]
        );
    }

    #[test]
    fn only_so_many_findings_go_on_lines() {
        let body: String = (1..=MAX_INLINE + 5)
            .map(|n| format!("- `a.rs:{n}` x\n"))
            .collect();
        let (lines, found) = on_lines(&body);
        assert_eq!((lines.len(), found), (MAX_INLINE, MAX_INLINE + 5));
        assert_eq!(
            posted_line(7, MAX_INLINE, found),
            "Posted the review on #7 as a comment, with 30 of its 35 findings on their lines."
        );
    }

    #[test]
    fn the_lines_read_as_planned() {
        assert_eq!(
            posted_line(7, 0, 0),
            "Posted the review on #7 as a comment."
        );
        assert_eq!(
            posted_line(7, 1, 1),
            "Posted the review on #7 as a comment, with its finding on its line."
        );
        assert_eq!(
            posted_line(7, 3, 3),
            "Posted the review on #7 as a comment, with its 3 findings on their lines."
        );
        assert_eq!(
            posted_line(7, 2, 3),
            "Posted the review on #7 as a comment, with 2 of its 3 findings on their lines."
        );
        assert!(posted_line(7, 0, 3).contains("in the text"));
        assert_eq!(
            discarded_line(7),
            "Dropped the draft review of #7. Nothing went to GitHub."
        );
        assert_eq!(
            no_draft_line("rik-mac", 7),
            "There is no draft review of #7 on rik-mac. Reply `review` to write one."
        );
    }
}
