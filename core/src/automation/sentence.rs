//! Reads a sentence ("merge #64 when the checks pass and tell me") into a
//! draft of an automation: with plain rules for the common phrasings, or from
//! the JSON a small model answers with. Nothing is saved until the person
//! confirms the draft.

use serde_json::{Value, json};

use super::{Automation, Invalid, Repeat, Step, Trigger};
use crate::lowered::Lowered;
use crate::model::unix_now;
use crate::schedule::{self, Days, Schedule};
use crate::t;

/// An automation from a sentence waits a day unless told otherwise.
pub const DEFAULT_HOURS: u64 = 24;

/// An automation read from a sentence, before the person confirms it.
///
/// A schedule may be shorter than `validate` allows ("every 2 minutes"): it is
/// kept as said, so the caller can show the reason [`Draft::validate`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub trigger: Trigger,
    /// The trigger's usual one, unless the sentence says once.
    pub repeat: Repeat,
    pub steps: Vec<Step>,
    /// How long it waits; 0 for a reminder, which waits for its moment, and
    /// for one that runs every time, which has no end unless one is said.
    pub hours: u64,
}

impl Draft {
    /// Whether an automation made of it can be saved, or what is in the way.
    /// Which project it runs in is the caller's to say.
    pub fn validate(&self) -> Result<(), Invalid> {
        let made = Automation {
            name: self.title.clone(),
            trigger: self.trigger.clone(),
            repeat: self.repeat,
            steps: self.steps.clone(),
            project: Some(Default::default()),
            ..Default::default()
        };
        made.validate()
    }
}

fn has_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// Reads common English phrasings. `repo` is the project's GitHub
/// repository, for `#64`; `sessions` are (id, title) to find "when X finishes".
/// None for what is ambiguous: a wrong guess is worse than none.
pub fn parse(text: &str, repo: Option<&str>, sessions: &[(String, String)]) -> Option<Draft> {
    let (text, once) = take_once(text);
    let text = text.as_str();
    if let Some(d) = parse_when(text, repo, once) {
        return Some(d);
    }
    if let Some(d) = parse_reminder(text, &Clock::system(unix_now())) {
        return Some(d);
    }
    let s = Sentence::new(text);
    let t = text.to_lowercase();
    let number = pr_number(&t);
    let when = has_any(&t, &["when", "once ", "after "]);
    // What is left names one pull request, session or moment, or a branch in
    // words `parse_when` does not know: none of them can be promised every time.
    if !when || s.find(EVERY_TIME).is_some() || s.repeats() || s.happens_every_time(repo) {
        return None;
    }
    let mut named = 0;
    let trigger = if let (Some(n), Some(repo)) = (number, repo)
        && has_any(
            &t,
            &[
                "checks pass",      // l10n: matches what is typed
                "checks are green", // l10n: matches what is typed
                "is green",         // l10n: matches what is typed
                "goes green",       // l10n: matches what is typed
                "ci passes",        // l10n: matches what is typed
            ],
        ) {
        Trigger::PrChecksPass {
            repo: repo.to_string(),
            number: n,
        }
    } else if let (Some(n), Some(repo)) = (number, repo)
        // l10n: matches what is typed
        && has_any(&t, &["is merged", "gets merged", "merges"])
    {
        Trigger::PrMerged {
            repo: repo.to_string(),
            number: n,
        }
    } else if has_any(&t, &["fails", "breaks"]) && has_any(&t, &["ci", "build", "checks"]) {
        if s.fails_on_no_branch() || s.fails_on_more() {
            return None;
        }
        let branch = word_after(text, &["on "])
            .or_else(|| plain_branch(text))
            .unwrap_or_else(|| "main".into());
        Trigger::CiFailed {
            branch,
            project: None,
        }
        // l10n: matches what is typed
    } else if has_any(&t, &["finishes", "is done", "finish"]) {
        let (id, title) = sessions
            .iter()
            .filter(|(_, title)| !title.is_empty() && t.contains(&title.to_lowercase()))
            .max_by_key(|(_, title)| title.len())?;
        named = ends_of(text, &title.to_lowercase()).next().unwrap_or(0);
        Trigger::SessionDone {
            id: id.clone(),
            title: title.clone(),
        }
    } else {
        return None;
    };
    let merge_words = ["merge it", "merge #", "squash"]; // l10n: matches what is typed
    let merges = trigger.can_merge() && (has_any(&t, &merge_words) || t.starts_with("merge"));
    let steps = match s.told_after(named) {
        Some((what, free)) if !merges => steps_in(what, &trigger, free)?,
        _ => said_steps(text, &t, &trigger, merges),
    };
    let once = once || s.at(0) == "once";
    Some(draft(trigger, steps, once, hours_in(&t)))
}

/// The steps a sentence names anywhere in it, for the one-time triggers.
fn said_steps(text: &str, t: &str, trigger: &Trigger, merges: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    if merges {
        let method = if t.contains("rebase") {
            "rebase"
        } else if t.contains("merge commit") {
            "merge"
        } else {
            "squash"
        };
        steps.push(Step::Merge {
            method: method.into(),
        });
    }
    if let Some(cmd) = between(text, '`') {
        steps.push(Step::Run { command: cmd });
    }
    // l10n: matches what is typed
    if let Some(prompt) = after_any(text, &["ask an agent to ", "have an agent "]) {
        steps.push(agent(prompt));
    }
    if steps.is_empty() || has_any(t, TELL_ME) {
        steps.push(notice(notice_text(trigger)));
    }
    steps
}

/// A draft of what was read. `hours` are those the sentence says.
fn draft(trigger: Trigger, steps: Vec<Step>, once: bool, hours: Option<u64>) -> Draft {
    let repeat = if once {
        Repeat::Once
    } else {
        trigger.default_repeat()
    };
    let usual = match repeat {
        Repeat::Once => DEFAULT_HOURS,
        Repeat::EveryTime => 0,
    };
    Draft {
        title: title_for(&trigger, &steps),
        trigger,
        repeat,
        steps,
        hours: hours.unwrap_or(usual),
    }
}

fn agent(prompt: String) -> Step {
    Step::Agent {
        prompt,
        agent: None,
        model: None,
    }
}

fn notice(text: String) -> Step {
    Step::Notify { text }
}

/// Whether a sentence reads like it asks for something to happen later.
pub fn sounds_like_rule(text: &str) -> bool {
    if asks_reminder(text) {
        return true;
    }
    let t = text.to_lowercase();
    let s = Sentence::new(text);
    t.split_whitespace().count() >= 4
        // l10n: matches what is typed
        && (has_any(&t, &["when ", "once ", "after ", "as soon as"])
            || s.find(EVERY_TIME).is_some()
            || s.repeats())
        && !text.trim_end().ends_with('?')
}

/// The `#64` in a sentence.
pub fn pr_number(text: &str) -> Option<u64> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '#'))
        .find_map(|w| w.strip_prefix('#')?.parse::<u64>().ok())
}

fn notice_text(trigger: &Trigger) -> String {
    match trigger {
        Trigger::PrChecksPass { number, .. } => {
            t!("palette-rule-notice-checks-passed", number = *number).to_string()
        }
        Trigger::PrMerged { number, .. } => {
            t!("palette-rule-notice-merged", number = *number).to_string()
        }
        Trigger::CiFailed { branch, .. } => {
            t!("palette-rule-notice-ci-failed", branch = branch.as_str()).to_string()
        }
        Trigger::SessionDone { title, .. } => {
            t!("palette-rule-notice-session", title = title.as_str()).to_string()
        }
        Trigger::At { .. } => t!("palette-rule-reminder").to_string(),
        Trigger::PrOpened { .. } => t!("palette-rule-notice-opened").to_string(),
        Trigger::ChecksFailOnMine { .. } => t!("palette-rule-notice-checks-failed").to_string(),
        Trigger::BranchMoves {
            branch: Some(branch),
            ..
        } => t!("palette-rule-notice-branch", branch = branch.as_str()).to_string(),
        Trigger::BranchMoves { .. } => t!("palette-rule-notice-default-branch").to_string(),
        other => other.describe(),
    }
}

/// A short name: "Merge #64 when green". A schedule is named after what it
/// does, since many can run at nine: "Review yesterday's commits".
pub fn title_for(trigger: &Trigger, steps: &[Step]) -> String {
    let merges = steps.iter().any(|s| matches!(s, Step::Merge { .. }));
    match trigger {
        Trigger::PrChecksPass { number, .. } if merges => {
            t!("palette-rule-title-merge-when-green", number = *number).to_string()
        }
        Trigger::PrChecksPass { number, .. } => {
            t!("palette-rule-title-when-green", number = *number).to_string()
        }
        Trigger::PrMerged { number, .. } => {
            t!("palette-rule-title-when-merged", number = *number).to_string()
        }
        Trigger::CiFailed { branch, .. } => {
            t!("palette-rule-title-when-ci-fails", branch = branch.as_str()).to_string()
        }
        Trigger::SessionDone { title, .. } => {
            t!("palette-rule-title-when-session", title = title.as_str()).to_string()
        }
        Trigger::At { .. } => match steps.first() {
            Some(Step::Notify { text }) => {
                t!("palette-rule-title-reminder", text = text.as_str()).to_string()
            }
            _ => t!("palette-rule-reminder").to_string(),
        },
        Trigger::Schedule(_) => match steps.first() {
            Some(Step::Agent { prompt: text, .. } | Step::Notify { text }) => short(text),
            Some(step) => step.describe(),
            None => trigger.describe(),
        },
        other => other.describe(),
    }
}

/// The start of `text` as a name: its first line, cut between words.
fn short(text: &str) -> String {
    const MOST: usize = 48;
    let line = text
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.');
    let mut out = String::new();
    for word in line.split_whitespace() {
        let more = usize::from(!out.is_empty()) + word.chars().count();
        if !out.is_empty() && out.chars().count() + more > MOST {
            out.push('…');
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    let mut letters = out.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => out,
    }
}

/// `17:05`, `tomorrow 09:00`, `yesterday 14:05` or `21/11 09:00`: the local time of `at`.
pub fn clock(at: u64) -> String {
    clock_with(at, &Clock::system(unix_now()))
}

fn clock_with(at: u64, c: &Clock) -> String {
    let (Some(t), Some(n)) = ((c.to_local)(at), (c.to_local)(c.now)) else {
        return String::new();
    };
    let hm = format!("{:02}:{:02}", t.hour, t.minute);
    let day = |l: &crate::platform::LocalTime| {
        crate::platform::days_from_civil(l.year.into(), (l.month + 1).into(), l.day.into())
    };
    match day(&t) - day(&n) {
        0 => hm,
        1 => t!("palette-rule-clock-tomorrow", time = hm).to_string(),
        -1 => t!("palette-rule-clock-yesterday", time = hm).to_string(),
        _ => format!("{:02}/{:02} {hm}", t.day, t.month + 1),
    }
}

/// A reminder checked this long after its moment says it is late: the app was
/// closed, or the machine slept, when it should have rung.
const LATE: u64 = 5 * 60;

/// The notice's title when a reminder rings at `now`: "Reminder", or
/// "Reminder (missed at 14:05)" when it rings late.
pub fn reminder_title(at: u64, now: u64) -> String {
    reminder_title_with(at, &Clock::system(now))
}

fn reminder_title_with(at: u64, c: &Clock) -> String {
    if c.now.saturating_sub(at) >= LATE {
        t!("palette-rule-reminder-missed", time = clock_with(at, c)).to_string()
    } else {
        t!("palette-rule-reminder").to_string()
    }
}

/// Unix seconds to local wall time and back. The system's zone in the app; tests
/// pass a made-up one so they don't depend on the machine's.
pub struct Clock {
    pub now: u64,
    pub to_local: fn(u64) -> Option<crate::platform::LocalTime>,
    /// Year, 0-based month, day, hour, minute; days past the month's end roll over.
    pub from_local: fn(i32, i32, i32, i32, i32) -> Option<u64>,
}

impl Clock {
    pub fn system(now: u64) -> Self {
        Clock {
            now,
            to_local: crate::platform::local_time,
            from_local: crate::platform::from_local,
        }
    }
}

/// Words that ask for a reminder or a timer, matched as whole words.
const REMIND_WORDS: &[&str] = &["remind me", "reminder", "timer", "alarm"]; // l10n: matches what is typed

/// Words that ask for a timer, which may give its length bare: "timer 10 min".
const TIMER_WORDS: &[&str] = &["timer"];

/// The words of a sentence, lower case, without the punctuation around them.
/// `src/timer.rs` stays one word, so it does not read as "timer".
fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Where `phrase` (one or more words) first shows as whole words in `words`.
fn find_phrase(words: &[String], phrase: &str) -> Option<usize> {
    let p: Vec<&str> = phrase.split_whitespace().collect();
    if p.is_empty() || p.len() > words.len() {
        return None;
    }
    (0..=words.len() - p.len()).find(|&i| p.iter().zip(&words[i..]).all(|(a, b)| a == b))
}

fn has_phrase(words: &[String], phrases: &[&str]) -> bool {
    phrases.iter().any(|p| find_phrase(words, p).is_some())
}

/// Whether the text asks for a reminder or a timer at all.
fn asks_reminder(text: &str) -> bool {
    has_phrase(&words(text), REMIND_WORDS)
}

/// A reminder or a timer in a sentence: "remind me in 20 min to review the PR",
/// "reminder tomorrow at 9 to call Dani", "remind me at 5pm to stretch",
/// "timer 10 min". `clock` places clock times on the local day.
pub fn parse_reminder(text: &str, clock: &Clock) -> Option<Draft> {
    let w = words(text);
    // One that repeats would ring only once here.
    if !has_phrase(&w, REMIND_WORDS) || Sentence::new(text).repeats() {
        return None;
    }
    let low = Lowered::new(text);
    let t = low.text.as_str();
    let bare = has_phrase(&w, TIMER_WORDS);
    let (at, mut cuts) = relative_time(t, clock.now, bare)
        .map(|(at, span)| (at, vec![span]))
        .or_else(|| clock_time(t, clock))?;
    // The cuts are offsets in `t`, where some letters changed length (`İ`
    // grows, the Kelvin sign shrinks). Map them back and cut the typed text,
    // so the message keeps its case.
    cuts.sort();
    let mut kept = String::new();
    let mut from = 0;
    for (a, b) in cuts {
        let r = low.back(a..b);
        if r.start >= from {
            kept.push_str(&text[from..r.start]);
            kept.push(' ');
            from = r.end;
        }
    }
    kept.push_str(&text[from..]);
    let what = what_to_remember(&kept);
    let text = if what.is_empty() {
        t!("palette-rule-times-up").to_string()
    } else {
        what
    };
    let steps = vec![Step::Notify { text }];
    let trigger = Trigger::At { at };
    Some(Draft {
        title: title_for(&trigger, &steps),
        trigger,
        repeat: Repeat::Once,
        steps,
        hours: 0,
    })
}

/// "set a reminder to buy milk": a reminder with no time in it.
/// What to remember, so it can be kept as a to-do instead of being lost.
pub fn timeless_reminder(text: &str) -> Option<String> {
    // "Every week" is a time, also where no schedule has it.
    if !asks_reminder(text) || Sentence::new(text).repeats() {
        return None;
    }
    // Any clock does: only whether a time is there matters.
    if parse_reminder(text, &Clock::system(unix_now())).is_some() {
        return None;
    }
    Some(what_to_remember(text)).filter(|w| !w.is_empty())
}

/// The sentence without its asking words: what the person wants to remember.
fn what_to_remember(text: &str) -> String {
    const ASKING: &[&str] = &["set a", "set an", "make a"]; // l10n: matches what is typed
    const LEADS: &[&str] = &["to", "about", "of", "for"];
    let mut kept: Vec<&str> = text.split_whitespace().collect();
    for phrase in REMIND_WORDS.iter().chain(ASKING) {
        let lower: Vec<String> = kept.iter().map(|k| words(k).concat()).collect();
        if let Some(i) = find_phrase(&lower, phrase) {
            kept.drain(i..i + phrase.split_whitespace().count());
        }
    }
    // A lone comma left where a time was cut ("remind me tomorrow, at 5pm,
    // to stretch") would hide the "to" after it. Only such separators go: an
    // emoji has no letters either, but it can be the whole message.
    while kept.first().is_some_and(|k| {
        k.chars().all(|c| matches!(c, ',' | ';' | ':' | '.'))
            || LEADS.contains(&words(k).concat().as_str())
    }) {
        kept.remove(0);
    }
    // A period ends the sentence but may also start the message (".env").
    kept.join(" ")
        .trim_start_matches(|c: char| c == ',' || c == ':' || c.is_whitespace())
        .trim_end_matches(|c: char| c == ',' || c == '.' || c == ':' || c.is_whitespace())
        .to_string()
}

/// Whether byte `i` of `t` starts a word.
fn word_start(t: &str, i: usize) -> bool {
    t[..i]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric())
}

/// "20 min", "2 hours", "half an hour" at the start of `after`: minutes and bytes used.
fn duration(after: &str) -> Option<(f64, usize)> {
    // l10n: matches what is typed
    for (words, minutes) in [("half an hour", 30.0), ("an hour", 60.0)] {
        if after.starts_with(words) && !word_start_after(after, words.len()) {
            return Some((minutes, words.len()));
        }
    }
    let num: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let v = num.parse::<f64>().ok()?;
    let unit_start = num.len() + after[num.len()..].len() - after[num.len()..].trim_start().len();
    let unit: String = after[unit_start..]
        .chars()
        .take_while(|c| c.is_alphabetic())
        .collect();
    let minutes = match unit.as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => v / 60.,
        "m" | "min" | "mins" | "minute" | "minutes" => v,
        "h" | "hr" | "hrs" | "hour" | "hours" => v * 60.,
        "d" | "day" | "days" => v * 1440.,
        _ => return None,
    };
    Some((minutes, unit_start + unit.len()))
}

/// Whether a letter or digit follows byte `i` of `t`, so a word there goes on.
fn word_start_after(t: &str, i: usize) -> bool {
    t[i..].chars().next().is_some_and(char::is_alphanumeric)
}

/// "in 20 min", "in 2 hours", "in half an hour": the moment and where it was in `t`.
/// With `bare` (a timer), a length on its own counts too: "timer 10 min", "10 min timer".
fn relative_time(t: &str, now: u64, bare: bool) -> Option<(u64, (usize, usize))> {
    let heads: &[&str] = if bare { &["in ", ""] } else { &["in "] };
    for head in heads {
        let starts: Vec<usize> = if head.is_empty() {
            t.char_indices().map(|(i, _)| i).collect()
        } else {
            t.match_indices(head).map(|(i, _)| i).collect()
        };
        for i in starts {
            if !word_start(t, i) {
                continue;
            }
            let after = &t[i + head.len()..];
            let Some((minutes, used)) = duration(after) else {
                continue;
            };
            if word_start_after(after, used) {
                continue;
            }
            let secs = (minutes * 60.0).round() as u64;
            if secs == 0 {
                continue;
            }
            return Some((now + secs, (i, i + head.len() + used)));
        }
    }
    None
}

/// Where "tomorrow" shows in `t` as a whole word meaning the next day, with
/// its length.
fn tomorrow_words(t: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let word = "tomorrow";
    for (j, _) in t.match_indices(word) {
        let after = &t[j + word.len()..];
        if word_start(t, j)
            && !word_start_after(t, j + word.len())
            // "tomorrow's meeting" names a thing, not the day.
            && !after.starts_with("'s")
            && !after.starts_with("’s")
        {
            out.push((j, word.len()));
        }
    }
    out
}

struct TimeOfDay {
    hour: i32,
    minute: i32,
    /// Whether "am" or "pm" was said.
    half: bool,
    /// Bytes of the text it took.
    used: usize,
}

/// "5pm", "17:30", "9 a.m." at the start of `after`, which is in lower case.
fn time_of_day(after: &str) -> Option<TimeOfDay> {
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    let mut hour = digits.parse::<i32>().ok()?;
    let mut used = digits.len();
    let mut minute = 0;
    if let Some(r) = after[used..].strip_prefix(':') {
        let min: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
        minute = min.parse().unwrap_or(0);
        used += 1 + min.len();
    }
    let tail = after[used..].trim_start();
    let gap = after[used..].len() - tail.len();
    let mut pm = None;
    for (word, is_pm) in [("pm", true), ("p.m.", true), ("am", false), ("a.m.", false)] {
        if tail.starts_with(word) && !word_start_after(tail, word.len()) {
            pm = Some(is_pm);
            used += gap + word.len();
            break;
        }
    }
    match pm {
        Some(true) if hour < 12 => hour += 12,
        Some(false) if hour == 12 => hour = 0,
        _ => {}
    }
    (hour <= 23 && minute <= 59).then_some(TimeOfDay {
        hour,
        minute,
        half: pm.is_some(),
        used,
    })
}

/// "at 5pm", "at 17:30", "tomorrow at 9am": the moment and the
/// spans of `t` that said it. The day is counted in local dates and the time placed
/// with `clock`, so a day that changes to or from summer time still rings at the hour
/// said.
fn clock_time(t: &str, clock: &Clock) -> Option<(u64, Vec<(usize, usize)>)> {
    let head = "at ";
    for (i, _) in t.match_indices(head) {
        if !word_start(t, i) {
            continue;
        }
        let Some(TimeOfDay {
            hour: h,
            minute: m,
            used,
            ..
        }) = time_of_day(&t[i + head.len()..])
        else {
            continue;
        };
        // "Tomorrow" sets the day only next to the time or to the asking
        // words: in "remind me at 5pm to plan tomorrow" it is the message.
        // A comma between them ("at 5pm, tomorrow") still keeps them together.
        let next_to = |gap: &str| gap.chars().all(|c| c.is_whitespace() || c == ',');
        let mut start = i;
        let mut end = i + head.len() + used;
        let mut extra = None;
        let mut tomorrow = false;
        for (j, len) in tomorrow_words(t) {
            if j + len <= start && next_to(&t[j + len..start]) {
                start = j;
                tomorrow = true;
            } else if j >= end && next_to(&t[end..j]) {
                end = j + len;
                tomorrow = true;
            } else {
                let pre = t[..j].trim_end();
                if REMIND_WORDS
                    .iter()
                    .any(|p| pre.ends_with(p) && word_start(pre, pre.len() - p.len()))
                {
                    extra = Some((j, j + len));
                    tomorrow = true;
                }
            }
        }
        let today = (clock.to_local)(clock.now)?;
        let on = |days: i32| (clock.from_local)(today.year, today.month, today.day + days, h, m);
        let at = if tomorrow {
            on(1)?
        } else {
            // A time already gone today means the next one.
            on(0).filter(|at| *at > clock.now).or_else(|| on(1))?
        };
        let mut spans = vec![(start, end)];
        // Said twice ("reminder tomorrow at 9") it is cut once.
        spans.extend(extra.filter(|&(j, _)| j < start || j >= end));
        return Some((at, spans));
    }
    None
}

fn word_after(text: &str, heads: &[&str]) -> Option<String> {
    for h in heads {
        for end in ends_of(text, h) {
            let raw = text[end..].split_whitespace().next().unwrap_or("");
            let Some(w) = branch_token(raw) else {
                continue;
            };
            if w.contains('-') || w.contains('/') || w == "main" || w == "master" {
                return Some(w);
            }
        }
    }
    None
}

/// A typed word as a branch name, without the punctuation of the sentence
/// around it. A word with other characters is no branch at all: a prefix
/// of it ("release" of "release+hotfix") would watch the wrong one.
fn branch_token(raw: &str) -> Option<String> {
    let w = raw
        .trim_start_matches(['(', '[', '"', '\'', '«', '“'])
        .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'', '»', '”']);
    (!w.is_empty()
        && w.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '/' | '_' | '.' | '+' | '@')))
    .then(|| w.to_string())
}

/// A branch named without `-` or `/` ("CI fails on develop"), read only
/// after the CI is named, so "notify me on Slack when CI fails" has none.
fn plain_branch(text: &str) -> Option<String> {
    const CI: &[&str] = &["ci", "build", "checks", "fails", "breaks"];
    const HEADS: &[&str] = &["on", "branch"];
    // Skipped between a head and the branch: "on the develop branch".
    const ARTICLES: &[&str] = &["the", "my", "our"];
    const NOT_BRANCHES: &[&str] = &[
        "ci", "build", "checks", "branch", "project", "repo", "a", "an", "any", "this",
    ];
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| branch_token(w).unwrap_or_default())
        .collect();
    let lower = |w: &str| w.to_lowercase();
    let start = words.iter().position(|w| CI.contains(&lower(w).as_str()))?;
    let mut rest = words[start + 1..].iter();
    while let Some(w) = rest.next() {
        if !HEADS.contains(&lower(w).as_str()) {
            continue;
        }
        let next = rest
            .clone()
            .find(|w| !ARTICLES.contains(&lower(w).as_str()))?;
        if !next.is_empty() && !NOT_BRANCHES.contains(&lower(next).as_str()) {
            return Some(next.clone());
        }
    }
    None
}

/// The byte offsets in `text` just past each place `head` (lower case) shows,
/// ignoring case. Offsets found in `text.to_lowercase()` can't be used on
/// `text`: lower case changes some letters' length ("İ" grows a byte), and
/// slicing there could cut a letter in half and panic.
fn ends_of<'a>(text: &'a str, head: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.char_indices().filter_map(move |(i, _)| {
        let mut want = head;
        let mut used = 0;
        for c in text[i..].chars() {
            if want.is_empty() {
                break;
            }
            let mut buf = [0; 4];
            let mut lower = c.to_lowercase();
            // A letter whose lower case is more than one letter is compared
            // letter by letter.
            let rest = lower.try_fold(want, |w, l| w.strip_prefix(&*l.encode_utf8(&mut buf)))?;
            want = rest;
            used += c.len_utf8();
        }
        want.is_empty().then_some(i + used)
    })
}

fn between(text: &str, quote: char) -> Option<String> {
    let start = text.find(quote)? + quote.len_utf8();
    let len = text[start..].find(quote)?;
    let inner = text[start..start + len].trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

fn after_any(text: &str, heads: &[&str]) -> Option<String> {
    heads.iter().find_map(|h| {
        let end = ends_of(text, h).next()?;
        let rest = text[end..].trim();
        (!rest.is_empty()).then(|| rest.to_string())
    })
}

/// "for 3 hours", "48h".
fn hours_in(t: &str) -> Option<u64> {
    let words: Vec<&str> = t.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if let Some(n) = w.strip_suffix('h').and_then(|n| n.parse().ok()) {
            return Some(n);
        }
        if let Ok(n) = w.parse::<u64>()
            && words.get(i + 1).is_some_and(|u| u.starts_with("hour"))
        {
            return Some(n);
        }
    }
    None
}

// ---- schedules and what happens every time ---------------------------------------------

/// What is typed to be told: a notice, unless more follows.
// l10n: matches what is typed
const TELL_ME: &[&str] = &["notify me", "tell me", "let me know", "ping me"];
// l10n: matches what is typed
const THEN: &[&str] = &["then", "and then"];
// l10n: matches what is typed
const AND_THEN: &[&str] = &["and", "then", "and then"];
// l10n: matches what is typed
const PLEASE: &[&str] = &["please", "can you", "could you"];
// l10n: matches what is typed
const EVERY_TIME: &[&str] = &["every time", "each time"];
// l10n: matches what is typed
const NEXT_TIME: &[&str] = &["the next time", "next time", "the first time"];
// l10n: matches what is typed
const WHEN: &[&str] = &["when", "whenever", "once", "after", "as soon as"];

const DAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

const NUMBERS: &[(&str, u64)] = &[
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("eight", 8),
    ("ten", 10),
    ("twelve", 12),
    ("fifteen", 15),
    ("twenty", 20),
    ("thirty", 30),
];

const PULL: &[&str] = &["pull", "pr", "prs"];
// l10n: matches what is typed
const ARE_OPENED: &[&str] = &["is opened", "are opened", "gets opened", "opens"];
// l10n: matches what is typed
const A_PULL: &[&str] = &["pull request", "pull requests", "pr", "prs"];
// l10n: matches what is typed
const MY_PULLS: &[&str] = &[
    "my pull requests",         // l10n: matches what is typed
    "my prs",                   // l10n: matches what is typed
    "any of my pull requests",  // l10n: matches what is typed
    "any of my prs",            // l10n: matches what is typed
    "one of my pull requests",  // l10n: matches what is typed
    "one of my prs",            // l10n: matches what is typed
    "a pull request of mine",   // l10n: matches what is typed
    "a pr of mine",             // l10n: matches what is typed
    "any pull request of mine", // l10n: matches what is typed
    "any pr of mine",           // l10n: matches what is typed
    "pull requests of mine",    // l10n: matches what is typed
    "prs of mine",              // l10n: matches what is typed
];
const CHECKS: &[&str] = &[
    "ci",
    "the ci", // l10n: matches what is typed
    "checks",
    "the checks", // l10n: matches what is typed
    "a check",    // l10n: matches what is typed
    "the build",  // l10n: matches what is typed
    "a build",    // l10n: matches what is typed
    "builds",
];
const FAIL: &[&str] = &["fail", "fails", "break", "breaks"];
// l10n: matches what is typed
const HERE: &[&str] = &[
    "in this repo",       // l10n: matches what is typed
    "on this repo",       // l10n: matches what is typed
    "in this repository", // l10n: matches what is typed
    "on this repository", // l10n: matches what is typed
    "in this project",    // l10n: matches what is typed
    "on this project",    // l10n: matches what is typed
];

/// Words before new commits that name no branch: "when it gets new commits".
const NO_BRANCH: &[&str] = &[
    "it",
    "this",
    "that",
    "a",
    "an",
    "any",
    "my",
    "our",
    "the",
    "every",
    "each",
    "branch",
    "someone",
    "nobody",
    "anyone",
    "everyone",
    "repo",
    "repository",
    "project",
    "pull",
    "pr",
    "prs",
    "default",
];

/// Words that start a limit or a second moment, which a draft can't keep.
const LIMITS: &[&str] = &[
    "and",
    "or",
    "but",
    "except",
    "excluding",
    "until",
    "till",
    "unless",
    "if",
    "only",
    "not",
    "starting",
    "from",
    "for",
    "between",
    "when",
    "whenever",
    "while",
    "at",
    "on",
    "in",
    "every",
    "each",
    "to",
    "by",
];

/// Words that start a statement, not something to do: "every Monday at 9, it breaks".
const STATEMENTS: &[&str] = &[
    "i",
    "i'm",
    "i've",
    "we",
    "we're",
    "it",
    "it's",
    "its",
    "the",
    "my",
    "our",
    "there",
    "is",
    "are",
    "this",
    "that",
    "they",
    "he",
    "she",
    "you",
    "nothing",
    "everything",
    "someone",
];

/// Programs that make "run …" a command; "run the tests" is for an agent.
const PROGRAMS: &[&str] = &[
    "arakun", "bash", "bun", "bundle", "cargo", "composer", "curl", "deno", "docker", "dotnet",
    "gh", "git", "go", "gradle", "just", "make", "mix", "mvn", "node", "npm", "npx", "nx", "php",
    "pip", "pnpm", "poetry", "pytest", "python", "python3", "qlty", "rake", "ruby", "sh", "swift",
    "tox", "turbo", "uv", "yarn", "zig",
];

/// Words that make a typed command a sentence: "npm test in the web folder".
const PROSE: &[&str] = &[
    "a", "an", "the", "in", "on", "at", "with", "for", "if", "when", "to", "my", "our", "every",
    "it", "but", "or", "against", "again",
];

/// A typed word: in lower case, without the punctuation around it.
struct Word {
    low: String,
    /// Where it was, with its punctuation.
    start: usize,
    end: usize,
    /// Whether a comma or the like follows it.
    stop: bool,
}

/// A sentence as words, read by position.
struct Sentence<'a> {
    text: &'a str,
    words: Vec<Word>,
}

/// The time of day a word such as "evening" means.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Morning,
    Afternoon,
    Evening,
    Night,
}

/// The days a schedule runs on, before its time is known.
#[derive(Clone, Copy)]
enum Rhythm {
    Days(Days, Option<Part>),
    Month(u8),
}

/// How a sentence says when: what it waits for and whether only once.
struct When {
    trigger: Trigger,
    once: bool,
    /// The first word after it.
    end: usize,
}

impl<'a> Sentence<'a> {
    fn new(text: &'a str) -> Self {
        let mut words: Vec<Word> = Vec::new();
        let mut from = 0;
        for raw in text.split_whitespace() {
            let start = from + text[from..].find(raw).unwrap_or(0);
            from = start + raw.len();
            let low = raw
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '#')
                .to_lowercase();
            let stop = raw.ends_with([',', ';', ':', '.', '!', '?']);
            if !low.is_empty() {
                words.push(Word {
                    low,
                    start,
                    end: from,
                    stop,
                });
            } else if let Some(last) = words.last_mut()
                && (stop || matches!(raw, "-" | "–" | "—"))
            {
                last.stop = true;
            }
        }
        Sentence { text, words }
    }

    fn len(&self) -> usize {
        self.words.len()
    }

    /// The word at `i`, empty past the end.
    fn at(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| w.low.as_str())
    }

    fn raw(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| &self.text[w.start..w.end])
    }

    fn is(&self, i: usize, any: &[&str]) -> bool {
        any.contains(&self.at(i))
    }

    fn stops_before(&self, i: usize) -> bool {
        i > 0 && self.words.get(i - 1).is_some_and(|w| w.stop)
    }

    /// Past the longest of `phrases` that starts at `i`.
    fn eat(&self, i: usize, phrases: &[&str]) -> Option<usize> {
        phrases
            .iter()
            .filter(|p| p.split(' ').enumerate().all(|(n, w)| self.at(i + n) == w))
            .map(|p| i + p.split(' ').count())
            .max()
    }

    fn skip(&self, i: usize, phrases: &[&str]) -> usize {
        self.eat(i, phrases).unwrap_or(i)
    }

    fn find(&self, phrases: &[&str]) -> Option<usize> {
        (0..self.len()).find(|&i| self.eat(i, phrases).is_some())
    }

    /// The typed text from the word at `i` on.
    fn from(&self, i: usize) -> &'a str {
        self.words.get(i).map_or("", |w| &self.text[w.start..])
    }

    fn before(&self, i: usize) -> &'a str {
        self.words
            .get(i)
            .map_or(self.text, |w| &self.text[..w.start])
    }

    // ---- schedules

    /// A day of the week by its name, short name or plural.
    fn day(&self, i: usize) -> Option<u8> {
        let word = self.at(i);
        let name = |d: &&str| {
            let d = d.to_lowercase();
            word == d || word.strip_suffix('s') == Some(&d)
        };
        schedule::WEEKDAYS
            .iter()
            .position(name)
            .or_else(|| DAY_NAMES.iter().position(|n| *n == word))
            .or(match word {
                "tues" => Some(2),
                "thur" | "thurs" => Some(4),
                _ => None,
            })
            .map(|d| d as u8)
    }

    /// "Mondays": a day that repeats without "every".
    fn plural_day(&self, i: usize) -> bool {
        self.day(i).is_some() && self.at(i).ends_with("days")
    }

    /// "Monday, Wednesday and Friday", "Monday to Friday".
    fn days(&self, i: usize) -> Option<(Days, usize)> {
        let mut last = self.day(i)?;
        let mut days = Days::from_iter([last]);
        let mut i = i + 1;
        loop {
            let next = i + usize::from(self.is(i, &["and", "to", "through"]));
            let Some(day) = self.day(next) else {
                return Some((days, i));
            };
            if self.is(i, &["to", "through"]) {
                while last != day {
                    last = (last + 1) % 7;
                    days = days.with(last, true);
                }
            }
            days = days.with(day, true);
            last = day;
            i = next + 1;
        }
    }

    /// "the 15th", "day 15", "the last day".
    fn day_of_month(&self, i: usize) -> Option<(u8, usize)> {
        let i = self.skip(i, &["the"]);
        // l10n: matches what is typed
        if let Some(end) = self.eat(i, &["last day"]) {
            return Some((31, end));
        }
        // l10n: matches what is typed
        if let Some(end) = self.eat(i, &["first day", "first"]) {
            return Some((1, end));
        }
        let (number, end) = if self.at(i) == "day" {
            (self.at(i + 1).parse().ok()?, i + 2)
        } else {
            let word = self.at(i);
            let number = ["st", "nd", "rd", "th"]
                .iter()
                .find_map(|s| word.strip_suffix(s))?;
            (number.parse().ok()?, i + 1)
        };
        (1..=31).contains(&number).then_some((number, end))
    }

    fn part(&self, i: usize) -> Option<Part> {
        Some(match self.at(i) {
            "morning" => Part::Morning,
            "afternoon" => Part::Afternoon,
            "evening" => Part::Evening,
            "night" => Part::Night,
            _ => return None,
        })
    }

    /// "every weekday", "Mondays", "on the 1st of every month".
    fn rhythm(&self, i: usize) -> Option<(Rhythm, usize)> {
        let month = |day, end| Some((Rhythm::Month(day), end));
        let days = |days, end| {
            let part = self.part(end);
            Some((Rhythm::Days(days, part), end + usize::from(part.is_some())))
        };
        let on = self.skip(i, &["on"]);
        if let Some((day, end)) = self.day_of_month(on)
            // l10n: matches what is typed
            && let Some(end) = self.eat(end, &["of every month", "of each month"])
        {
            return month(day, end);
        }
        if self.is(on, &["weekdays", "workdays"]) {
            return days(Days::MONDAY_TO_FRIDAY, on + 1);
        }
        if self.plural_day(on) || (self.day(on).is_some() && self.is(on + 1, &["to", "through"])) {
            let (chosen, end) = self.days(on)?;
            return days(chosen, end);
        }
        match self.at(i) {
            "every" | "each" => {
                let i = i + 1;
                if self.at(i) == "day" {
                    return Some((Rhythm::Days(Days::ALL, None), i + 1));
                }
                if let Some(part) = self.part(i) {
                    return Some((Rhythm::Days(Days::ALL, Some(part)), i + 1));
                }
                if self.is(i, &["weekday", "workday"]) {
                    return days(Days::MONDAY_TO_FRIDAY, i + 1);
                }
                if let Some((chosen, end)) = self.days(i) {
                    return days(chosen, end);
                }
                // l10n: matches what is typed
                if let Some(end) = self.eat(i, &["month on"]) {
                    let (day, end) = self.day_of_month(end)?;
                    return month(day, end);
                }
                let (day, end) = self.day_of_month(i)?;
                // l10n: matches what is typed
                month(day, self.eat(end, &["of the month"])?)
            }
            "daily" => Some((Rhythm::Days(Days::ALL, None), i + 1)),
            "nightly" => Some((Rhythm::Days(Days::ALL, Some(Part::Night)), i + 1)),
            "weekly" if self.at(i + 1) == "on" => {
                let (chosen, end) = self.days(i + 2)?;
                days(chosen, end)
            }
            "monthly" if self.at(i + 1) == "on" => {
                let (day, end) = self.day_of_month(i + 2)?;
                month(day, end)
            }
            _ => None,
        }
    }

    /// "at 9", "at 17:30", "at 4 pm", with nothing else stuck to it.
    fn time(&self, i: usize) -> Option<(TimeOfDay, usize)> {
        if self.at(i) != "at" {
            return None;
        }
        let start = self.words.get(i + 1)?.start;
        let time = time_of_day(&self.text[start..].to_ascii_lowercase())?;
        let end = start + time.used;
        // "9.30" and "9-10" are not nine, and "9:5" may be a slip.
        let said = &self.text[start..end];
        let minutes = said.split_once(':').map(|(_, m)| m);
        let digits = minutes.map_or(0, |m| m.chars().take_while(char::is_ascii_digit).count());
        let rest = self.text[end..].split(char::is_whitespace).next()?;
        let hour = said.split(|c: char| !c.is_ascii_digit()).next()?;
        if time.half && !(1..=12).contains(&hour.parse::<u32>().ok()?) {
            return None;
        }
        if !matches!(digits, 0 | 2) || !rest.chars().all(|c| ",;:.!".contains(c)) {
            return None;
        }
        let next = self.words.iter().position(|w| w.start >= end);
        Some((time, next.unwrap_or(self.len())))
    }

    /// "every 30 minutes", "every 2h", "hourly".
    fn interval(&self, i: usize) -> Option<(Schedule, usize)> {
        if self.at(i) == "hourly" {
            return Some((Schedule::Hourly { minute: 0 }, i + 1));
        }
        if !self.is(i, &["every", "each"]) {
            return None;
        }
        let i = i + 1;
        // l10n: matches what is typed
        if let Some(end) = self.eat(i, &["half hour", "half an hour"]) {
            return Some((Schedule::Minutes { count: 30 }, end));
        }
        let word = self.at(i);
        let split = word
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(word.len());
        let (number, unit) = word.split_at(split);
        let named = NUMBERS.iter().find(|(n, _)| *n == word).map(|(_, n)| *n);
        let (count, unit, end) = match (number.parse::<u64>().ok().or(named), unit) {
            (Some(count), "") => (count, self.at(i + 1), i + 2),
            (Some(count), _) if named.is_some() => (count, self.at(i + 1), i + 2),
            (Some(count), unit) => (count, unit, i + 1),
            (None, unit) => (1, unit, i + 1),
        };
        let schedule = match unit {
            "m" | "min" | "mins" | "minute" | "minutes" => Schedule::Minutes {
                count: count.try_into().ok()?,
            },
            "h" | "hr" | "hrs" | "hour" | "hours" => every_hours(count)?,
            _ => return None,
        };
        Some((schedule, end))
    }

    /// The schedule that starts at the word `i`, and the word after it.
    fn schedule(&self, i: usize) -> Option<(Schedule, usize)> {
        if let Some(found) = self.interval(i) {
            return Some(found);
        }
        let (rhythm, time, end) = if let Some((time, end)) = self.time(i) {
            let (rhythm, end) = self.rhythm(end)?;
            (rhythm, time, end)
        } else {
            let (rhythm, end) = self.rhythm(i)?;
            let (time, end) = self.time(end)?;
            (rhythm, time, end)
        };
        let minute = time.minute.try_into().ok()?;
        let schedule = match rhythm {
            Rhythm::Days(days, part) => on_days(days, hour_in(&time, part)?, minute),
            Rhythm::Month(day) => Schedule::Monthly {
                day,
                hour: hour_in(&time, None)?,
                minute,
            },
        };
        Some((schedule, end))
    }

    /// Whether it says that something repeats, also in a way no schedule has:
    /// "every other day". "Check every file" does not.
    fn repeats(&self) -> bool {
        const UNITS: &[&str] = &[
            "second", "minute", "hour", "day", "weekday", "workday", "week", "weekend", "month",
            "year",
        ];
        let unit = |i: usize| {
            let word = self.at(i);
            UNITS.contains(&word)
                || word.strip_suffix('s').is_some_and(|w| UNITS.contains(&w))
                || self.is(i, &["min", "mins", "sec", "secs", "h", "hr", "hrs"])
        };
        (0..self.len()).any(|i| {
            if self.schedule(i).is_some() {
                return true;
            }
            if self.is(i, &["every", "each"]) {
                let next = i + 1;
                let count = self.is(next, &["other", "few", "half", "single"])
                    || self.at(next).parse::<u64>().is_ok()
                    || NUMBERS.iter().any(|(n, _)| *n == self.at(next));
                return unit(next)
                    || self.part(next).is_some()
                    || self.day(next).is_some()
                    || count && (unit(next + 1) || self.day(next + 1).is_some());
            }
            self.is(i, &["daily", "nightly", "weekly", "monthly", "hourly"])
                && self.is(i + 1, &["at", "on"])
        })
    }

    // ---- what happens

    /// What happens every time, from its "when" at the word `i`.
    fn event(&self, i: usize, repo: Option<&str>) -> Option<When> {
        let next = self.eat(i, NEXT_TIME);
        let start = next
            .or_else(|| self.eat(i, EVERY_TIME))
            .or_else(|| self.eat(i, WHEN))?;
        let (trigger, end) = self
            .opened(start, repo)
            .or_else(|| self.checks_fail(start, repo))
            .or_else(|| self.branch_moves(start, repo))?;
        Some(When {
            trigger,
            // "Once CI fails" is about one time, "when" is not.
            once: next.is_some() || self.at(i) == "once",
            end,
        })
    }

    /// "a pull request is opened", "someone opens a pull request".
    fn opened(&self, i: usize, repo: Option<&str>) -> Option<(Trigger, usize)> {
        // l10n: matches what is typed
        const SOMEONE: &[&str] = &["someone", "someone else", "somebody", "somebody else"];
        const ANYONE: &[&str] = &["anyone", "anybody"];
        let mut by_others = true;
        let who = self.eat(i, SOMEONE).or_else(|| {
            by_others = false;
            self.eat(i, ANYONE)
        });
        let mut end = if let Some(who) = who {
            let verb = self.eat(who, &["opens", "creates"])?;
            let one = self.skip(self.skip(verb, &["a"]), &["new"]);
            self.eat(one, A_PULL)?
        } else {
            by_others = self.at(i) != "any";
            let one = self.skip(self.skip(i, &["a", "any"]), &["new"]);
            self.eat(self.eat(one, A_PULL)?, ARE_OPENED)?
        };
        end = self.skip(end, HERE);
        // l10n: matches what is typed
        if let Some(said) = self.eat(end, &["by someone else", "by others"]) {
            end = said;
        // l10n: matches what is typed
        } else if let Some(said) = self.eat(end, &["by anyone", "including mine", "even mine"]) {
            by_others = false;
            end = said;
        }
        let repo = repo?.to_string();
        Some((Trigger::PrOpened { repo, by_others }, end))
    }

    /// "checks fail on my pull requests", "CI fails on develop".
    fn checks_fail(&self, i: usize, repo: Option<&str>) -> Option<(Trigger, usize)> {
        const ON: &[&str] = &["on", "for", "of", "in"];
        let checks = self.eat(i, CHECKS)?;
        let mine = |end| {
            let repo = repo?.to_string();
            Some((Trigger::ChecksFailOnMine { repo }, end))
        };
        // "the checks of my pull requests fail"
        if let Some(on) = self.eat(checks, ON) {
            return mine(self.eat(self.eat(on, MY_PULLS)?, FAIL)?);
        }
        let failed = self.eat(checks, FAIL)?;
        let ci = |branch: String, end| {
            let project = None;
            Some((Trigger::CiFailed { branch, project }, end))
        };
        if let Some(here) = self.eat(failed, HERE) {
            return ci("main".into(), here);
        }
        let Some(on) = self.eat(failed, ON) else {
            return ci("main".into(), failed);
        };
        if let Some(end) = self.eat(on, MY_PULLS) {
            return mine(end);
        }
        let (branch, end) = self.branch(on)?;
        // Which one is the default is not known here.
        ci(branch?, end)
    }

    /// "main gets new commits", "new commits land on the default branch".
    fn branch_moves(&self, i: usize, repo: Option<&str>) -> Option<(Trigger, usize)> {
        // l10n: matches what is typed
        const GETS: &[&str] = &["gets new commits", "gets a new commit", "has new commits"];
        // l10n: matches what is typed
        const LAND: &[&str] = &[
            "new commits land on",       // l10n: matches what is typed
            "a new commit lands on",     // l10n: matches what is typed
            "new commits arrive on",     // l10n: matches what is typed
            "new commits are pushed to", // l10n: matches what is typed
            "a new commit is pushed to", // l10n: matches what is typed
            "there are new commits on",  // l10n: matches what is typed
        ];
        let (branch, end) = if let Some(on) = self.eat(i, LAND) {
            self.branch(on)?
        } else {
            let (branch, end) = self.branch(i)?;
            // Many things move; these are surely branches.
            let sure = self.at(end - 1) == "branch" || self.is(i, &["main", "master"]);
            let moves = self.eat(end, &["moves"]).filter(|_| sure);
            (branch, self.eat(end, GETS).or(moves)?)
        };
        let repo = repo?.to_string();
        Some((Trigger::BranchMoves { repo, branch }, end))
    }

    /// "develop", "the release branch", "branch feat/x", or the default
    /// branch, which has no name.
    fn branch(&self, i: usize) -> Option<(Option<String>, usize)> {
        // l10n: matches what is typed
        if let Some(end) = self.eat(i, &["the default branch", "default branch"]) {
            return Some((None, end));
        }
        let the = self.eat(i, &["the", "our"]);
        let at = the.or_else(|| self.eat(i, &["branch"])).unwrap_or(i);
        if self.is(at, NO_BRANCH) {
            return None;
        }
        let name = branch_token(self.raw(at))?;
        let end = self.skip(at + 1, &["branch"]);
        // "The app" is no branch, "the release branch" is.
        (the.is_none() || end > at + 1).then_some((Some(name), end))
    }

    /// Whether the CI it names fails on something that is no branch, or the
    /// default one: "on #64", "on my pull request".
    fn fails_on_no_branch(&self) -> bool {
        let Some(failed) = (0..self.len()).find(|&i| self.is(i, FAIL)) else {
            return false;
        };
        let near =
            (failed + 2..failed + 5).take_while(|&i| i == failed + 2 || !self.stops_before(i));
        self.is(failed + 1, &["on", "for", "of", "in"])
            && near.into_iter().any(|i| {
                self.is(i, PULL)
                    || self.at(i).starts_with('#')
                    || self.eat(i, &["default branch"]).is_some() // l10n: matches what is typed
            })
    }

    /// Past "for 3 hours", "for 48h", "for 2 weeks".
    fn for_hours(&self, i: usize) -> Option<usize> {
        let count = self.at(i + 1);
        let digits = count.trim_end_matches('h');
        if self.at(i) != "for" || digits.parse::<u64>().is_err() {
            return None;
        }
        if digits != count {
            return Some(i + 2);
        }
        const UNITS: &[&str] = &["hour", "hours", "day", "days", "week", "weeks"];
        self.eat(i + 2, UNITS)
    }

    /// Whether it starts with a program that is no word of a sentence, so it is
    /// a command without "run". "Make a list" and "go over it" are not.
    fn starts_command(&self) -> bool {
        self.is(0, PROGRAMS) && !self.is(0, &["go", "just", "make", "mix", "bundle", "swift"])
    }

    // ---- the whole sentence

    fn when(&self, i: usize, repo: Option<&str>) -> Option<When> {
        let schedule = self.schedule(i).map(|(schedule, end)| When {
            trigger: Trigger::Schedule(schedule),
            once: false,
            end,
        });
        schedule.or_else(|| self.event(i, repo))
    }

    /// Where the first "when CI fails on main" ends.
    fn after_failure(&self) -> Option<usize> {
        (0..self.len()).find_map(|i| Some(self.checks_fail(self.eat(i, WHEN)?, None)?.1))
    }

    /// Whether the CI it names fails on a second branch: "on main or develop".
    fn fails_on_more(&self) -> bool {
        let Some(end) = self.after_failure() else {
            return false;
        };
        self.at(end) == "or"
            || self.at(end) == "and" && (end + 2 == self.len() || self.stops_before(end + 2))
    }

    /// Whether it names something that can only happen every time.
    fn happens_every_time(&self, repo: Option<&str>) -> bool {
        (0..self.len())
            .filter_map(|i| self.event(i, repo))
            .any(|when| !when.trigger.repeats().contains(&Repeat::Once))
    }

    /// What to do in "when …, do this", for the triggers `parse` reads by
    /// their words, and whether it is set apart from them. Nothing before
    /// byte `named` counts, such as a title.
    fn told_after(&self, named: usize) -> Option<(&'a str, bool)> {
        self.eat(0, WHEN)?;
        let apart = |i: usize| self.stops_before(i) || self.at(i) == "then";
        let start = self
            .after_failure()
            .or_else(|| (1..self.len()).find(|&i| self.words[i].start >= named && apart(i)))?;
        // How long it waits is not a part of it.
        let last = self.len();
        let start = self.for_hours(start).unwrap_or(start);
        let what = match (start..last).find(|&i| self.for_hours(i) == Some(last)) {
            Some(end) => &self.text[self.words[start].start..self.words[end].start],
            None => self.from(start),
        };
        Some((what.trim(), apart(start))).filter(|(w, _)| !w.is_empty())
    }
}

/// `count` hours; every hour is "hourly". None for what a schedule can't have.
fn every_hours(count: u64) -> Option<Schedule> {
    match count {
        0 => None,
        1 => Some(Schedule::Hourly { minute: 0 }),
        _ => Some(Schedule::Hours {
            count: count.try_into().ok()?,
        }),
    }
}

/// The plainest schedule for the chosen days.
fn on_days(days: Days, hour: u8, minute: u8) -> Schedule {
    let mut chosen = days.iter();
    match (chosen.next(), chosen.next()) {
        _ if days == Days::ALL => Schedule::Daily { hour, minute },
        _ if days == Days::MONDAY_TO_FRIDAY => Schedule::Weekdays { hour, minute },
        (Some(day), None) => Schedule::Weekly { day, hour, minute },
        _ => Schedule::Days { days, hour, minute },
    }
}

/// The hour meant by "every evening at 8". None when the two disagree.
fn hour_in(time: &TimeOfDay, part: Option<Part>) -> Option<u8> {
    let hour = match part {
        Some(Part::Afternoon) if !time.half && time.hour <= 6 => time.hour + 12,
        Some(Part::Evening) if !time.half && (4..12).contains(&time.hour) => time.hour + 12,
        Some(Part::Night) if !time.half && (6..12).contains(&time.hour) => time.hour + 12,
        Some(Part::Night) if !time.half && time.hour == 12 => 0,
        _ => time.hour,
    };
    let fits = match part {
        None => true,
        Some(Part::Morning) => hour < 12,
        Some(Part::Afternoon) => (12..19).contains(&hour),
        Some(Part::Evening) => hour >= 16,
        Some(Part::Night) => !(6..18).contains(&hour),
    };
    fits.then(|| hour.try_into().ok())?
}

/// Takes the "once" that asks for one time out of a sentence: "tell me once
/// when CI fails". The "once" that means "when" stays.
fn take_once(text: &str) -> (String, bool) {
    let s = Sentence::new(text);
    let last = s.len().saturating_sub(1);
    let said = (0..s.len()).find(|&i| {
        s.at(i) == "once"
            && (s.is(i + 1, &["when", "whenever"])
                || (i > 0 && s.is(i - 1, &["only", "just"]))
                || i == last
                    && (s.stops_before(i) || (0..i).any(|from| s.eat(from, TELL_ME) == Some(i))))
    });
    let Some(i) = said else {
        return (text.to_string(), false);
    };
    let from = i - usize::from(i > 0 && s.is(i - 1, &["only", "just"]));
    (format!("{}{}", s.before(from), s.from(i + 1)), true)
}

/// A schedule, or something that can happen every time, and what to do then.
fn parse_when(text: &str, repo: Option<&str>, once: bool) -> Option<Draft> {
    if text.trim_end().ends_with('?') {
        return None;
    }
    let s = Sentence::new(text);
    let (when, steps) = remind_when(&s)
        .or_else(|| when_first(&s, repo))
        .or_else(|| when_last(&s, repo))?;
    let once = once || when.once;
    (!once || when.trigger.repeats().contains(&Repeat::Once))
        .then(|| draft(when.trigger, steps, once, None))
}

/// "Every weekday at 9, review yesterday's commits".
fn when_first(s: &Sentence, repo: Option<&str>) -> Option<(When, Vec<Step>)> {
    let when = s.when(0, repo)?;
    if when.end == s.len() {
        // "When CI fails on main" can only mean to be told; a schedule alone
        // says nothing.
        let told = !matches!(when.trigger, Trigger::Schedule(_));
        let text = notice_text(&when.trigger);
        return told.then(|| (when, vec![notice(text)]));
    }
    let free = s.stops_before(when.end) || s.at(when.end) == "then";
    let steps = steps_in(s.from(when.end), &when.trigger, free)?;
    Some((when, steps))
}

/// "Run npm test every 30 minutes", "tell me when main gets new commits".
fn when_last(s: &Sentence, repo: Option<&str>) -> Option<(When, Vec<Step>)> {
    let (i, when) = (1..s.len()).find_map(|i| {
        let when = s.when(i, repo)?;
        (when.end == s.len()).then_some((i, when))
    })?;
    // "The job that runs every day at 9" is about a schedule.
    let free = s.stops_before(i);
    let scheduled = matches!(when.trigger, Trigger::Schedule(_));
    if scheduled
        && !free
        && Sentence::new(s.before(i))
            .find(&["that", "which"])
            .is_some()
    {
        return None;
    }
    let steps = steps_in(s.before(i), &when.trigger, free)?;
    Some((when, steps))
}

/// "Remind me every weekday at 9 to plan the day": a notice that repeats.
fn remind_when(s: &Sentence) -> Option<(When, Vec<Step>)> {
    let asked = s.find(REMIND_WORDS).filter(|i| *i <= 2)?;
    let after = s.eat(asked, REMIND_WORDS)?;
    let (i, schedule, end) = (after..s.len()).find_map(|i| {
        let (schedule, end) = s.schedule(i)?;
        (i == after || end == s.len()).then_some((i, schedule, end))
    })?;
    let rest = format!("{}{}", s.before(i), s.from(end));
    let left = Sentence::new(&rest);
    // "The job that runs every day" is what to remember, not when.
    let about = i > after && left.find(&["that", "which"]).is_some();
    if about || left.repeats() || left.is(after, LIMITS) && left.at(after) != "to" {
        return None;
    }
    let text = match what_to_remember(&rest) {
        what if what.is_empty() => t!("palette-rule-reminder").to_string(),
        what => what,
    };
    let when = When {
        trigger: Trigger::Schedule(schedule),
        once: false,
        end,
    };
    Some((when, vec![notice(text)]))
}

/// The steps in what is left of a sentence without its "when". `free` text,
/// set apart by a comma or "then", is a prompt for an agent; other text must
/// say that it asks for something: "run npm test", "tell me".
fn steps_in(what: &str, trigger: &Trigger, free: bool) -> Option<Vec<Step>> {
    let what = what
        .trim()
        .trim_start_matches([',', ';', ':', '-', '–', '—'])
        .trim_end_matches([',', ';', ':'])
        .trim();
    let s = Sentence::new(what);
    let start = s.skip(s.skip(0, THEN), PLEASE);
    let what = s.from(start);
    let s = Sentence::new(what);
    if s.words.is_empty() || what.ends_with('?') || s.is(0, LIMITS) {
        return None;
    }
    // A limit or a second moment in it would be lost.
    if s.find(&["until", "till", "except", "unless"]).is_some()
        || s.find(EVERY_TIME).is_some()
        || (0..s.len()).any(|i| {
            s.when(i, Some("")).is_some()
                || s.time(i).is_some_and(|(_, end)| end == s.len())
                || s.for_hours(i).is_some_and(|end| end == s.len())
        })
    {
        return None;
    }
    // "… and tell me" after something else.
    let told = (1..s.len()).find(|&i| s.eat(i, TELL_ME) == Some(s.len()));
    if let Some(i) = told
        && (s.stops_before(i) || s.is(i - 1, &["and", "then"]))
    {
        let first = (0..i).rfind(|&i| !s.is(i, &["and", "then"]))?;
        let mut steps = steps_in(s.before(first + 1), trigger, free)?;
        steps.push(notice(told_of(trigger, &steps)?));
        return Some(steps);
    }
    if let Some(after) = s.eat(0, TELL_ME).or_else(|| s.eat(0, REMIND_WORDS)) {
        if s.is(after, &["and", "then"]) {
            let mut steps = vec![notice(told_of(trigger, &[])?)];
            steps.extend(steps_in(s.from(after + 1), trigger, free)?);
            return Some(steps);
        }
        return tell_step(&s, after, trigger).map(|step| vec![step]);
    }
    // l10n: matches what is typed
    if let Some(after) = s.eat(0, &["ask an agent to", "have an agent"]) {
        return (after < s.len()).then(|| vec![agent(s.from(after).to_string())]);
    }
    if s.at(0) == "run" || what.starts_with('`') || s.starts_command() {
        let typed = if s.at(0) == "run" { s.from(1) } else { what };
        if let Some(steps) = command_steps(typed, trigger) {
            return Some(steps);
        }
    }
    // An agent asked to merge would get around what a merge step checks.
    let merges = !matches!(trigger, Trigger::Schedule(_)) && s.is(0, &["merge", "squash"]);
    (free && !merges && s.len() > 1 && !s.is(0, STATEMENTS)).then(|| vec![agent(what.to_string())])
}

/// What a bare "tell me" says: the event, or what the steps before it did.
fn told_of(trigger: &Trigger, steps: &[Step]) -> Option<String> {
    match trigger {
        Trigger::Schedule(_) if steps.is_empty() => None,
        Trigger::Schedule(_) => Some(title_for(trigger, steps)),
        _ => Some(notice_text(trigger)),
    }
}

/// "Tell me", "tell me to call Dani", "tell me what broke".
fn tell_step(s: &Sentence, after: usize, trigger: &Trigger) -> Option<Step> {
    let rest = |i: usize| s.from(i).trim_end_matches('.').to_string();
    match s.at(after) {
        "" => told_of(trigger, &[]).map(notice),
        // The place is Arakun's to choose: "on Slack".
        "on" if after + 2 == s.len() => told_of(trigger, &[]).map(notice),
        "about" if s.at(after + 1) == "it" && after + 2 == s.len() => {
            told_of(trigger, &[]).map(notice)
        }
        "to" | "that" if after + 1 < s.len() => Some(notice(rest(after + 1))),
        "what" | "which" | "how" | "who" | "why" | "where" | "whether" | "if" | "about"
            if after + 1 < s.len() =>
        {
            Some(agent(s.text.to_string()))
        }
        _ => None,
    }
}

/// The command typed after "run", and the steps after it. None for what an
/// agent must read: "the tests", "npm test in the web folder".
fn command_steps(typed: &str, trigger: &Trigger) -> Option<Vec<Step>> {
    let (command, rest) = if let Some(quoted) = typed.strip_prefix('`') {
        let (command, rest) = quoted.split_once('`')?;
        (command.trim().to_string(), rest.trim())
    } else {
        let s = Sentence::new(typed);
        if !PROGRAMS.contains(&s.at(0)) && !s.raw(0).contains('/') {
            return None;
        }
        let end = (1..s.len())
            .find(|&i| s.is(i, &["and", "then"]) || s.stops_before(i))
            .unwrap_or(s.len());
        let command = s.before(end).trim();
        if (1..end).any(|i| s.is(i, PROSE)) {
            return None;
        }
        // A period ends the sentence; one on its own is a folder.
        let command = match command.strip_suffix(['.', ',', ';', ':', '!']) {
            Some(cut) if cut.ends_with(char::is_alphanumeric) => cut,
            _ => command,
        };
        (command.to_string(), s.from(end))
    };
    if command.is_empty() {
        return None;
    }
    let mut steps = vec![Step::Run { command }];
    let s = Sentence::new(rest);
    if s.words.is_empty() {
        return Some(steps);
    }
    let next = s.skip(0, AND_THEN);
    if next == 0 && !rest.starts_with(',') && typed.starts_with('`') {
        return None;
    }
    if s.eat(next, TELL_ME) == Some(s.len()) {
        steps.push(notice(told_of(trigger, &steps)?));
    } else {
        steps.extend(steps_in(s.from(next), trigger, true)?);
    }
    Some(steps)
}

// ---- the model's JSON ------------------------------------------------------------------

/// The JSON schema the small model must answer with (structured output). The
/// descriptions say what the prompt around it leaves out.
pub fn schema() -> Value {
    // l10n: the schema for the model
    let number = "The pull request; the count of every minutes or hours; the day of every month";
    // l10n: the schema for the model
    let branch = "For ci_failed and branch_moves; empty for the default branch";
    // l10n: the schema for the model
    let every = "For schedule: every number minutes, every number hours, on days at time, or on day number of the month at time";
    // l10n: the schema for the model
    let days = "For every days: the chosen days, all seven for daily";
    // l10n: the schema for the model
    let time = "HH:MM, 24 hours, for every days and every month";
    // l10n: the schema for the model
    let others = "For pr_opened: false only when the user's own pull requests count too";
    // l10n: the schema for the model
    let hours = "How long it waits: 24 for once, 0 for every_time, unless the sentence says";
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["understood", "trigger", "repeat", "steps", "hours"],
        "properties": {
            "understood": {"type": "boolean"},
            "trigger": {
                "type": "object",
                "additionalProperties": false,
                "required": ["type", "number", "branch", "session", "minutes", "every", "days", "time", "by_others"],
                "properties": {
                    "type": {"type": "string", "enum": [
                        "pr_checks_pass", "pr_merged", "ci_failed", "session_finished", "at",
                        "schedule", "pr_opened", "checks_fail_on_mine", "branch_moves"
                    ]},
                    "minutes": {"type": "integer"},
                    "number": {"type": "integer", "description": number},
                    "branch": {"type": "string", "description": branch},
                    "session": {"type": "string"},
                    "every": {"type": "string", "enum": ["", "minutes", "hours", "days", "month"], "description": every},
                    "days": {"type": "array", "items": {"type": "string", "enum": DAY_NAMES}, "description": days},
                    "time": {"type": "string", "description": time},
                    "by_others": {"type": "boolean", "description": others}
                }
            },
            "repeat": {"type": "string", "enum": ["once", "every_time"]},
            "steps": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["type", "text"],
                    "properties": {
                        "type": {"type": "string", "enum": ["merge", "notify", "run", "agent"]},
                        "text": {"type": "string"}
                    }
                }
            },
            "hours": {"type": "integer", "description": hours}
        }
    })
}

/// The model's schedule. None when a part it needs is missing or can't be.
fn schedule_from(tr: &Value) -> Option<Schedule> {
    let number = tr["number"].as_u64()?;
    let time = || schedule::parse_time(tr["time"].as_str()?);
    Some(match tr["every"].as_str()? {
        "minutes" => Schedule::Minutes {
            count: number.try_into().ok()?,
        },
        "hours" => every_hours(number)?,
        "days" => {
            let days = tr["days"]
                .as_array()?
                .iter()
                .map(|d| DAY_NAMES.iter().position(|n| d == n).map(|n| n as u8))
                .collect::<Option<Days>>()?;
            let (hour, minute) = time()?;
            on_days(days, hour, minute)
        }
        "month" => {
            let (hour, minute) = time()?;
            Schedule::Monthly {
                day: number.try_into().ok().filter(|d| (1..=31).contains(d))?,
                hour,
                minute,
            }
        }
        _ => return None,
    })
}

/// Checks the model's answer and turns it into a draft. Anything off (an
/// unknown type, a merge without a pull request, a session that does not
/// exist, an empty command, what `validate` refuses) refuses the whole answer.
pub fn from_json(
    v: &Value,
    repo: Option<&str>,
    sessions: &[(String, String)],
) -> Result<Draft, String> {
    if v["understood"] != json!(true) {
        return Err(t!("palette-rule-error-not-automation").to_string());
    }
    let tr = &v["trigger"];
    let number = tr["number"].as_u64().filter(|n| *n > 0);
    let on_github = || {
        repo.map(str::to_string)
            .ok_or_else(|| t!("palette-rule-error-no-repo").to_string())
    };
    let trigger = match tr["type"].as_str().unwrap_or("") {
        kind @ ("pr_checks_pass" | "pr_merged") => {
            let n = number.ok_or_else(|| t!("palette-rule-error-pull-number").to_string())?;
            let repo = on_github()?;
            if kind == "pr_merged" {
                Trigger::PrMerged { repo, number: n }
            } else {
                Trigger::PrChecksPass { repo, number: n }
            }
        }
        "ci_failed" => {
            let b = tr["branch"].as_str().unwrap_or("").trim();
            if b.is_empty() || b.contains(char::is_whitespace) {
                return Err(t!("palette-rule-error-ci-branch").to_string());
            }
            Trigger::CiFailed {
                branch: b.to_string(),
                project: None,
            }
        }
        "session_finished" => {
            let want = tr["session"].as_str().unwrap_or("").trim().to_lowercase();
            let (id, title) = sessions
                .iter()
                .find(|(id, title)| {
                    !want.is_empty() && (id.to_lowercase() == want || title.to_lowercase() == want)
                })
                .ok_or_else(|| t!("palette-rule-error-no-session").to_string())?;
            Trigger::SessionDone {
                id: id.clone(),
                title: title.clone(),
            }
        }
        "at" => {
            let m = tr["minutes"]
                .as_u64()
                .filter(|m| *m > 0 && *m <= 60 * 24 * 30)
                .ok_or_else(|| t!("palette-rule-error-reminder-minutes").to_string())?;
            Trigger::At {
                at: unix_now() + m * 60,
            }
        }
        "schedule" => Trigger::Schedule(
            schedule_from(tr).ok_or_else(|| t!("palette-rule-error-schedule").to_string())?,
        ),
        "pr_opened" => Trigger::PrOpened {
            repo: on_github()?,
            by_others: tr["by_others"].as_bool().unwrap_or(true),
        },
        "checks_fail_on_mine" => Trigger::ChecksFailOnMine { repo: on_github()? },
        "branch_moves" => {
            let b = tr["branch"].as_str().unwrap_or("").trim();
            if b.contains(char::is_whitespace) {
                return Err(t!("palette-rule-error-branch").to_string());
            }
            Trigger::BranchMoves {
                repo: on_github()?,
                branch: (!b.is_empty()).then(|| b.to_string()),
            }
        }
        other => {
            return Err(t!(
                "palette-rule-error-unknown-trigger",
                kind = format!("{other:?}")
            )
            .to_string());
        }
    };
    let mut steps = Vec::new();
    let list = v["steps"]
        .as_array()
        .ok_or_else(|| t!("palette-rule-error-steps-list").to_string())?;
    for s in list {
        let text = s["text"].as_str().unwrap_or("").trim().to_string();
        steps.push(match s["type"].as_str().unwrap_or("") {
            "merge" => {
                if !matches!(trigger, Trigger::PrChecksPass { .. }) {
                    return Err(t!("palette-rule-error-merge-needs-checks").to_string());
                }
                let method = match text.as_str() {
                    "merge" | "rebase" => text,
                    _ => "squash".into(),
                };
                Step::Merge { method }
            }
            "notify" => Step::Notify {
                text: if text.is_empty() {
                    notice_text(&trigger)
                } else {
                    text
                },
            },
            "run" if !text.is_empty() => Step::Run { command: text },
            "agent" if !text.is_empty() => Step::Agent {
                prompt: text,
                agent: None,
                model: None,
            },
            other => {
                return Err(
                    t!("palette-rule-error-bad-step", kind = format!("{other:?}")).to_string(),
                );
            }
        });
    }
    if steps.is_empty() || steps.len() > 4 {
        return Err(t!("palette-rule-error-step-count").to_string());
    }
    let repeat = match v["repeat"].as_str() {
        None => trigger.default_repeat(),
        Some("once") => Repeat::Once,
        Some("every_time") => Repeat::EveryTime,
        Some(_) => return Err(t!("palette-rule-error-not-automation").to_string()),
    };
    let hours = v["hours"].as_u64();
    let hours = match repeat {
        // It waits for its moment, however far: an end could come first.
        _ if matches!(trigger, Trigger::At { .. }) => 0,
        Repeat::Once => hours.unwrap_or(DEFAULT_HOURS).max(1),
        Repeat::EveryTime => hours.unwrap_or(0),
    };
    let draft = Draft {
        title: title_for(&trigger, &steps),
        trigger,
        repeat,
        steps,
        hours: hours.min(24 * 7),
    };
    draft.validate().map_err(|why| why.describe())?;
    Ok(draft)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::platform::{LocalTime, civil_from_days, days_from_civil};
    use crate::schedule::Schedule;

    /// A made-up zone, so tests don't depend on the machine's: UTC-8, and UTC-7
    /// from 2026-03-08 10:00 UTC (02:00 local), when summer time starts.
    const SPRING: i64 = 20_520 * 86_400 + 10 * 3600;

    fn offset(unix: i64) -> i64 {
        if unix < SPRING { -8 * 3600 } else { -7 * 3600 }
    }

    fn zone_to_local(unix: u64) -> Option<LocalTime> {
        let local = unix as i64 + offset(unix as i64);
        let days = local.div_euclid(86_400);
        let secs = local.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        Some(LocalTime {
            year: y as i32,
            month: m as i32 - 1,
            day: d as i32,
            hour: (secs / 3600) as i32,
            minute: (secs % 3600 / 60) as i32,
            wday: (days + 4).rem_euclid(7) as i32,
        })
    }

    fn zone_from_local(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> Option<u64> {
        let days = days_from_civil(y.into(), (mo + 1).into(), 1) + i64::from(d) - 1;
        let naive = days * 86_400 + i64::from(h * 3600 + mi * 60);
        let winter = naive + 8 * 3600;
        let at = if winter < SPRING {
            winter
        } else {
            naive + 7 * 3600
        };
        u64::try_from(at).ok()
    }

    /// Unix seconds of a local wall time in the made-up zone.
    fn local(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> u64 {
        zone_from_local(y, mo - 1, d, h, mi).unwrap()
    }

    fn zone(now: u64) -> Clock {
        Clock {
            now,
            to_local: zone_to_local,
            from_local: zone_from_local,
        }
    }

    fn notice(d: &Draft) -> &str {
        match d.steps.as_slice() {
            [Step::Notify { text }] => text,
            _ => panic!("not one notice: {:?}", d.steps),
        }
    }

    const REPO: &str = "ArakunAI/arakun";

    #[test]
    fn reminders_and_timers_are_read() {
        // Thursday 15 January 2026, 10:00 local.
        let now = local(2026, 1, 15, 10, 0);
        let c = zone(now);
        let d = parse_reminder("remind me in 20 min to review Rik's PR", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: now + 20 * 60 });
        assert_eq!(notice(&d), "review Rik's PR");
        let d = parse_reminder("set a reminder to call Dani at 5pm", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: now + 7 * 3600 });
        assert_eq!(notice(&d), "call Dani");
        let d = parse_reminder("reminder tomorrow at 9 to pay the power bill", &c).unwrap();
        assert_eq!(
            d.trigger,
            Trigger::At {
                at: local(2026, 1, 16, 9, 0)
            }
        );
        assert_eq!(notice(&d), "pay the power bill");
        let d = parse_reminder("remind me at 17:30 to stretch", &c).unwrap();
        assert_eq!(
            d.trigger,
            Trigger::At {
                at: local(2026, 1, 15, 17, 30)
            }
        );
        assert_eq!(notice(&d), "stretch");
        // A time already gone today rings tomorrow.
        let d = parse_reminder("remind me at 8 am to run", &c).unwrap();
        assert_eq!(
            d.trigger,
            Trigger::At {
                at: local(2026, 1, 16, 8, 0)
            }
        );
        assert_eq!(notice(&d), "run");
        let d = parse_reminder("set a timer in 10 minutes", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: now + 600 });
        assert_eq!(notice(&d), "Time's up");
        let d = parse_reminder("remind me in half an hour to take out the laundry", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: now + 1800 });
        assert_eq!(notice(&d), "take out the laundry");
        let d = parse_reminder("alarm in 5 min", &c).unwrap();
        assert_eq!(notice(&d), "Time's up");
        assert!(parse_reminder("in 20 min review the PR", &c).is_none());
        assert!(sounds_like_rule("set a reminder for something"));
        assert!(title_for(&d.trigger, &d.steps).starts_with("Reminder: "));
    }

    #[test]
    fn reminders_with_letters_that_change_length_do_not_panic() {
        let now = local(2026, 1, 15, 10, 0);
        let c = zone(now);
        // `İ` grows and the Kelvin sign shrinks when lowered: the totals match,
        // but the span's end falls inside `é` in the typed text.
        let d = parse_reminder("İİ reminder in 5 min é\u{212A}", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: now + 300 });
        assert!(notice(&d).contains('é'));
        // Letters that keep their length keep their case too.
        let d = parse_reminder("remind me in 5 min to call José 🦀", &c).unwrap();
        assert_eq!(notice(&d), "call José 🦀");
        let d = parse_reminder("İstanbul: remind me in 10 min", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: now + 600 });
        // The message is cut from the typed text, so one `İ` keeps the case
        // of the rest, paths included.
        let d = parse_reminder("remind me in 5 min Review İstanbul/README.md", &c).unwrap();
        assert_eq!(notice(&d), "Review İstanbul/README.md");
        let d = parse_reminder("İİ reminder in 5 min é\u{212A}", &c).unwrap();
        assert_eq!(notice(&d), "İİ é\u{212A}");
        let d = parse_reminder("remind me tomorrow at 9 to see İzmir", &c).unwrap();
        assert_eq!(notice(&d), "see İzmir");
    }

    #[test]
    fn tomorrow_counts_only_next_to_the_time() {
        // Thursday 15 January 2026, 10:00 local.
        let c = zone(local(2026, 1, 15, 10, 0));
        let at = |text: &str| match parse_reminder(text, &c).unwrap().trigger {
            Trigger::At { at } => at,
            t => panic!("{t:?}"),
        };
        let today = local(2026, 1, 15, 17, 0);
        let tomorrow = local(2026, 1, 16, 17, 0);
        let d = parse_reminder("remind me at 5pm to plan tomorrow", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: today });
        assert_eq!(notice(&d), "plan tomorrow");
        assert_eq!(at("remind me tomorrow at 5pm to stretch"), tomorrow);
        let d = parse_reminder("remind me at 5pm tomorrow to stretch", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: tomorrow });
        assert_eq!(notice(&d), "stretch");
        let d = parse_reminder("remind me tomorrow to call Dani at 5pm", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: tomorrow });
        assert_eq!(notice(&d), "call Dani");
        let d = parse_reminder("remind me to stretch at 5pm, tomorrow", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: tomorrow });
        assert_eq!(notice(&d), "stretch");
        let d = parse_reminder("remind me tomorrow, at 5pm, to stretch", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: tomorrow });
        assert_eq!(notice(&d), "stretch");
        let d = parse_reminder("remind me in 5 minutes 🔑", &c).unwrap();
        assert_eq!(notice(&d), "🔑");
        let d = parse_reminder("remind me in 5 minutes 🔑 keys", &c).unwrap();
        assert_eq!(notice(&d), "🔑 keys");
        let d = parse_reminder("remind me in 5 minutes .env", &c).unwrap();
        assert_eq!(notice(&d), ".env");
        let d = parse_reminder("remind me at 5pm, tomorrow's meeting starts at 9", &c).unwrap();
        assert_eq!(d.trigger, Trigger::At { at: today });
        assert_eq!(notice(&d), "tomorrow's meeting starts at 9");
    }

    #[test]
    fn a_timer_can_give_its_length_alone() {
        let now = local(2026, 1, 15, 10, 0);
        let c = zone(now);
        for (text, mins) in [
            ("timer 10 min", 10),
            ("Timer 10min", 10),
            ("10 min timer", 10),
            ("set a timer for 1 hour", 60),
            ("timer half an hour", 30),
        ] {
            let d = parse_reminder(text, &c).unwrap_or_else(|| panic!("{text:?}"));
            assert_eq!(
                d.trigger,
                Trigger::At {
                    at: now + mins * 60
                },
                "{text:?}"
            );
            assert_eq!(notice(&d), "Time's up", "{text:?}");
        }
        // A bare length is only a timer's: a reminder needs "in" or a clock time.
        assert!(parse_reminder("remind me to check the 2 days of logs", &c).is_none());
    }

    #[test]
    fn reminder_words_match_whole_words_only() {
        let c = zone(local(2026, 1, 15, 10, 0));
        for text in [
            "fix the timeranges bug in 10 min",
            "open src/alarms.rs in 5 min",
            "open src/timer.rs",
            "the alarmed users at 5pm",
            "reminders.rs fails in 2 min",
        ] {
            assert!(parse_reminder(text, &c).is_none(), "{text:?}");
            assert!(!sounds_like_rule(text), "{text:?}");
        }
        // Heads of times are whole words too: "chat 5pm" is not "at 5pm".
        assert!(parse_reminder("reminder: chat 5pm", &c).is_none());
        let d = parse_reminder("Reminder, at 5pm: deploy", &c).unwrap();
        assert_eq!(notice(&d), "deploy");
    }

    #[test]
    fn a_clock_time_across_summer_time_keeps_its_hour() {
        // Saturday 7 March 2026, 18:00 winter time; summer time starts overnight.
        let now = local(2026, 3, 7, 18, 0);
        let c = zone(now);
        let d = parse_reminder("remind me tomorrow at 9 to pay the power bill", &c).unwrap();
        let at = local(2026, 3, 8, 9, 0);
        assert_eq!(d.trigger, Trigger::At { at });
        // Counting a day in seconds from today's offset would land an hour late.
        assert_eq!(at, now + 15 * 3600 - 3600);
        let l = zone_to_local(at).unwrap();
        assert_eq!((l.day, l.hour, l.minute), (8, 9, 0));
        // "at 8am" when 8 is gone today: tomorrow's 8, in summer time.
        let d = parse_reminder("remind me at 8am to run", &c).unwrap();
        assert_eq!(
            d.trigger,
            Trigger::At {
                at: local(2026, 3, 8, 8, 0)
            }
        );
    }

    #[test]
    fn a_reminder_that_rings_late_says_so() {
        let at = local(2026, 1, 15, 14, 5);
        assert_eq!(
            reminder_title_with(at, &zone(at + 2 * 3600)),
            "Reminder (missed at 14:05)"
        );
        assert_eq!(
            reminder_title_with(at, &zone(at + 10 * 86_400)),
            "Reminder (missed at 15/01 14:05)"
        );
        assert_eq!(reminder_title_with(at, &zone(at + 15)), "Reminder");
    }

    #[test]
    fn clock_says_the_day_when_it_is_not_today() {
        let now = local(2026, 1, 15, 10, 0);
        let c = zone(now);
        assert_eq!(clock_with(local(2026, 1, 15, 17, 5), &c), "17:05");
        assert_eq!(clock_with(local(2026, 1, 16, 9, 0), &c), "tomorrow 09:00");
        assert_eq!(clock_with(local(2026, 1, 14, 9, 0), &c), "yesterday 09:00");
        assert_eq!(clock_with(local(2026, 1, 21, 9, 0), &c), "21/01 09:00");
    }

    #[test]
    fn the_mock_sentence_reads_as_merge_when_green() {
        let d = parse(
            "merge #64 when the checks pass and let me know",
            Some(REPO),
            &[],
        )
        .unwrap();
        assert_eq!(
            d.trigger,
            Trigger::PrChecksPass {
                repo: REPO.into(),
                number: 64
            }
        );
        assert_eq!(d.steps.len(), 2);
        assert!(matches!(d.steps[0], Step::Merge { ref method } if method == "squash"));
        assert!(matches!(d.steps[1], Step::Notify { .. }));
        assert_eq!(d.hours, 24);
        assert_eq!(d.title, "Merge #64 when green");
    }

    #[test]
    fn english_and_other_triggers() {
        let d = parse("merge #12 when checks pass, notify me", Some(REPO), &[]).unwrap();
        assert!(matches!(d.steps[0], Step::Merge { .. }));
        let d = parse("tell me when #12 is merged", Some(REPO), &[]).unwrap();
        assert!(matches!(d.trigger, Trigger::PrMerged { number: 12, .. }));
        assert_eq!(d.steps.len(), 1);
        let d = parse("tell me when CI fails on phone-local", Some(REPO), &[]).unwrap();
        assert_eq!(
            d.trigger,
            Trigger::CiFailed {
                branch: "phone-local".into(),
                project: None,
            }
        );
        let sessions = vec![("s1".to_string(), "Sidebar redesign".to_string())];
        let d = parse(
            "when Sidebar redesign finishes run `cargo test` for 2 hours",
            None,
            &sessions,
        )
        .unwrap();
        assert_eq!(
            d.trigger,
            Trigger::SessionDone {
                id: "s1".into(),
                title: "Sidebar redesign".into()
            }
        );
        assert_eq!(
            d.steps,
            vec![Step::Run {
                command: "cargo test".into()
            }]
        );
        assert_eq!(d.hours, 2);
    }

    #[test]
    fn rule_like_sentences() {
        assert!(sounds_like_rule("ping me when the relay deploy is done"));
        assert!(!sounds_like_rule("when is it done?"));
        assert!(!sounds_like_rule("sidebar"));
    }

    #[test]
    fn plain_searches_are_not_rules() {
        assert!(parse("sidebar", Some(REPO), &[]).is_none());
        assert!(parse("merge #64", Some(REPO), &[]).is_none());
        // A PR trigger needs a repository to point at.
        assert!(parse("merge #64 when checks pass", None, &[]).is_none());
    }

    #[test]
    fn model_json_is_validated() {
        let ok = json!({
            "understood": true,
            "trigger": {"type": "pr_checks_pass", "number": 64, "branch": "", "session": ""},
            "steps": [{"type": "merge", "text": ""}, {"type": "notify", "text": ""}],
            "hours": 24
        });
        let d = from_json(&ok, Some(REPO), &[]).unwrap();
        assert_eq!(d.title, "Merge #64 when green");
        assert!(matches!(&d.steps[1], Step::Notify { text } if text == "#64: checks passed"));

        let mut bad = ok.clone();
        bad["trigger"]["type"] = json!("deploy");
        assert!(from_json(&bad, Some(REPO), &[]).is_err());

        let mut bad = ok.clone();
        bad["trigger"]["type"] = json!("pr_merged");
        assert!(
            from_json(&bad, Some(REPO), &[]).is_err(),
            "merge needs a checks rule"
        );

        let mut bad = ok.clone();
        bad["trigger"]["number"] = json!(0);
        assert!(from_json(&bad, Some(REPO), &[]).is_err());

        assert!(from_json(&ok, None, &[]).is_err());

        let mut bad = ok.clone();
        bad["steps"] = json!([{"type": "run", "text": ""}]);
        assert!(from_json(&bad, Some(REPO), &[]).is_err());

        let mut bad = ok.clone();
        bad["steps"] = json!([]);
        assert!(from_json(&bad, Some(REPO), &[]).is_err());

        assert!(from_json(&json!({"understood": false}), Some(REPO), &[]).is_err());

        let sess = json!({
            "understood": true,
            "trigger": {"type": "session_finished", "number": 0, "branch": "", "session": "sidebar redesign"},
            "steps": [{"type": "notify", "text": "done"}],
            "hours": 999
        });
        let sessions = vec![("s1".to_string(), "Sidebar redesign".to_string())];
        let d = from_json(&sess, None, &sessions).unwrap();
        assert_eq!(d.hours, 24 * 7);
        assert!(from_json(&sess, None, &[]).is_err());
    }

    #[test]
    fn a_reminder_with_no_time_is_kept_as_a_to_do() {
        assert_eq!(
            timeless_reminder("set a reminder to buy milk").as_deref(),
            Some("buy milk")
        );
        assert_eq!(
            timeless_reminder("remind me to call Dani").as_deref(),
            Some("call Dani")
        );
        assert_eq!(timeless_reminder("remind me in 5 min to call Dani"), None);
        assert_eq!(timeless_reminder("timer 10 min"), None);
        assert_eq!(timeless_reminder("open PR 12"), None);
        // Not whole reminder words: not to-dos either.
        assert_eq!(timeless_reminder("open src/alarms.rs"), None);
        assert_eq!(timeless_reminder("open src/timer.rs"), None);
        assert_eq!(timeless_reminder("fix the timeranges bug"), None);
    }

    #[test]
    fn a_plain_branch_name_is_read_after_the_ci() {
        let branch = |text: &str| match parse(text, None, &[]).unwrap().trigger {
            Trigger::CiFailed { branch, .. } => branch,
            t => panic!("{t:?}"),
        };
        assert_eq!(branch("tell me when CI fails on develop"), "develop");
        assert_eq!(branch("tell me when the CI fails on staging."), "staging");
        assert_eq!(
            branch("when the build breaks on the develop branch"),
            "develop"
        );
        assert_eq!(
            branch("tell me when the CI fails on the release branch"),
            "release"
        );
        // Not a prefix of the name: the whole of it.
        assert_eq!(
            branch("tell me when CI fails on release+hotfix"),
            "release+hotfix"
        );
        assert_eq!(branch("tell me when CI fails on (develop)."), "develop");
        // A word a branch can't be is none, not a piece of it.
        assert_eq!(branch("tell me when CI fails on feat/x*y"), "main");
        assert_eq!(
            branch("tell me when CI fails on feature/user@domain"),
            "feature/user@domain"
        );
        // "on Slack" comes before the CI: it isn't a branch.
        assert_eq!(branch("notify me on Slack when CI fails"), "main");
        assert_eq!(branch("tell me when CI fails on this project"), "main");
    }

    #[test]
    fn letters_that_grow_in_lower_case_dont_break_the_branch() {
        // "İ" is two bytes and its lower case three: offsets from the lower
        // case text once cut "é" in half here and panicked.
        let d = parse("İ when CI fails on é-main", None, &[]).unwrap();
        assert_eq!(
            d.trigger,
            Trigger::CiFailed {
                branch: "é-main".into(),
                project: None,
            }
        );
        assert_eq!(
            word_after("İİ CI ON feat/x", &["on "]).as_deref(),
            Some("feat/x")
        );
        assert_eq!(
            after_any("İ: Ask An Agent To fix it", &["ask an agent to "]).as_deref(),
            Some("fix it")
        );
        assert_eq!(after_any("İ", &["ask an agent to "]), None);
    }

    // ---- schedules and repeating events -------------------------------------------

    fn read(text: &str) -> Draft {
        parse(text, Some(REPO), &[]).unwrap_or_else(|| panic!("not read: {text:?}"))
    }

    fn schedule(text: &str) -> Schedule {
        match read(text).trigger {
            Trigger::Schedule(s) => s,
            t => panic!("{text:?}: {t:?}"),
        }
    }

    fn agent(prompt: &str) -> Step {
        Step::Agent {
            prompt: prompt.into(),
            agent: None,
            model: None,
        }
    }

    fn run(command: &str) -> Step {
        Step::Run {
            command: command.into(),
        }
    }

    fn notify(text: &str) -> Step {
        Step::Notify { text: text.into() }
    }

    fn none(texts: &[&str]) {
        for text in texts {
            let d = parse(text, Some(REPO), &[]);
            assert!(d.is_none(), "{text:?} read as {d:?}");
        }
    }

    #[test]
    fn the_editors_sentence_is_a_weekday_agent() {
        let d = read("Every weekday at 9, review yesterday's commits");
        assert_eq!(
            d,
            Draft {
                title: "Review yesterday's commits".into(),
                trigger: Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
                repeat: Repeat::EveryTime,
                steps: vec![agent("review yesterday's commits")],
                hours: 0,
            }
        );
    }

    #[test]
    fn schedules_are_read_from_the_usual_phrasings() {
        let daily = |hour, minute| Schedule::Daily { hour, minute };
        let weekdays = |hour, minute| Schedule::Weekdays { hour, minute };
        let weekly = |day, hour| Schedule::Weekly {
            day,
            hour,
            minute: 0,
        };
        let days = |days: &[u8], hour| Schedule::Days {
            days: days.iter().copied().collect(),
            hour,
            minute: 0,
        };
        let monthly = |day, hour| Schedule::Monthly {
            day,
            hour,
            minute: 0,
        };
        for (when, want) in [
            ("every 30 minutes", Schedule::Minutes { count: 30 }),
            ("every 30min", Schedule::Minutes { count: 30 }),
            ("every fifteen minutes", Schedule::Minutes { count: 15 }),
            ("every half hour", Schedule::Minutes { count: 30 }),
            ("every 2 hours", Schedule::Hours { count: 2 }),
            ("every two hours", Schedule::Hours { count: 2 }),
            ("every hour", Schedule::Hourly { minute: 0 }),
            ("hourly", Schedule::Hourly { minute: 0 }),
            ("every day at 9", daily(9, 0)),
            ("daily at 17:30", daily(17, 30)),
            ("at 9 every day", daily(9, 0)),
            ("every morning at 8", daily(8, 0)),
            ("every evening at 8", daily(20, 0)),
            ("every night at 11", daily(23, 0)),
            ("every night at 2", daily(2, 0)),
            ("nightly at 2:30", daily(2, 30)),
            ("every day at 12 am", daily(0, 0)),
            ("every day at 12 p.m.", daily(12, 0)),
            ("every weekday at 9", weekdays(9, 0)),
            ("weekdays at 09:00", weekdays(9, 0)),
            ("on weekdays at 9:15am", weekdays(9, 15)),
            ("monday to friday at 9", weekdays(9, 0)),
            ("every Monday through Friday at 9", weekdays(9, 0)),
            ("every Monday at 10", weekly(1, 10)),
            ("every Monday morning at 10", weekly(1, 10)),
            ("weekly on Monday at 10", weekly(1, 10)),
            ("Fridays at 4pm", weekly(5, 16)),
            ("on Fridays at 4 pm", weekly(5, 16)),
            ("every Monday and Thursday at 10", days(&[1, 4], 10)),
            ("every mon, wed and fri at 10", days(&[1, 3, 5], 10)),
            ("Tuesdays & Sundays at 10", days(&[2, 0], 10)),
            ("on the 1st of every month at 9", monthly(1, 9)),
            ("every 1st of the month at 9", monthly(1, 9)),
            ("every month on the 31st at 9", monthly(31, 9)),
            ("on the last day of every month at 9", monthly(31, 9)),
            ("monthly on the 15th at 12:00", monthly(15, 12)),
            ("monthly on day 15 at 12:00", monthly(15, 12)),
        ] {
            // First in the sentence, last after a comma, and last after a command.
            assert_eq!(schedule(&format!("{when}, tidy the docs")), want, "{when}");
            assert_eq!(schedule(&format!("tidy the docs, {when}")), want, "{when}");
            assert_eq!(schedule(&format!("run npm test {when}")), want, "{when}");
            let d = read(&format!("remind me {when} to stretch"));
            assert_eq!(d.trigger, Trigger::Schedule(want), "{when}");
            assert_eq!(d.steps, [notify("stretch")], "{when}");
        }
    }

    #[test]
    fn an_interval_too_short_is_left_for_validate_to_refuse() {
        let d = read("every 2 minutes, run `date`");
        assert_eq!(
            d.trigger,
            Trigger::Schedule(Schedule::Minutes { count: 2 }),
            "not rounded up without a word"
        );
        assert_eq!(d.validate(), Err(Invalid::TooOften));
        assert_eq!(read("every 5 minutes, run `date`").validate(), Ok(()));
    }

    #[test]
    fn schedules_with_a_doubt_are_not_read() {
        none(&[
            // No time, no day word, or nothing to do.
            "every day, review the commits",
            "every weekday review the commits",
            "every monday, write the changelog",
            "at 9, review the commits",
            "every weekday at 9",
            "every 30 minutes",
            "every weekday at 9, tell me",
            "every weekday at 9, standup",
            // Times and days that can't be, or that say two things.
            "every day at 25, review the commits",
            "every day at 9.30, review the commits",
            "every day at 9-10, review the commits",
            "every day at 9 and 17, review the commits",
            "every morning at 8pm, review the commits",
            "every weekday at 9 and every sunday at 10, review the commits",
            "every weekday at 9, review commits, and every friday at 4, write the changelog",
            // Rhythms there is no schedule for.
            "every other day at 9, review the commits",
            "every 2 days at 9, review the commits",
            "every week at 9, review the commits",
            "every 30 seconds, run `date`",
            "every 0 hours, run `date`",
            "every 300 hours, run `date`",
            "on the first Monday of every month at 9, review the commits",
            "on the 32nd of every month at 9, review the commits",
            "on Monday at 9, review the commits",
            // Limits that would be lost.
            "every weekday at 9 except Friday, review the commits",
            "every weekday at 9, except on holidays, review the commits",
            "every 30 minutes until 5pm, check the deploy",
            "every 30 minutes, check the deploy until Friday",
            "every 30 minutes for 3 hours, check the deploy",
            "once every weekday at 9, review the commits",
            // About a schedule, not asking for one.
            "fix the job that runs every 30 minutes",
            "fix the job every 30 minutes",
            "run the job that fails every day at 9",
            "every weekday at 9 the build breaks",
            "every weekday at 9, it breaks",
            "every weekday at 9, review the commits?",
            "check every file",
            "every pull request needs a review",
        ]);
    }

    #[test]
    fn a_reminder_that_repeats_is_not_a_reminder_for_once() {
        let d = read("remind me every weekday at 9 to plan the day");
        assert_eq!(d.repeat, Repeat::EveryTime);
        assert_eq!(d.steps, [notify("plan the day")]);
        assert_eq!(d.title, "Plan the day");
        let d = read("remind me to stretch every 30 minutes");
        assert_eq!(d.steps, [notify("stretch")]);
        let d = read("set a reminder every day at 9");
        assert_eq!(d.steps, [notify("Reminder")]);
        let d = read("every Friday at 16:00, remind me to write the changelog");
        assert_eq!(d.steps, [notify("write the changelog")]);
        none(&[
            "remind me every other day at 9 to water the plants",
            "remind me to fix the job that runs every day at 9",
            "remind me every week at 9 to write the changelog",
        ]);
        // Nor a to-do: the time it names would be lost.
        assert_eq!(
            timeless_reminder("remind me every 30 minutes to stretch"),
            None
        );
        assert_eq!(timeless_reminder("remind me every week to stretch"), None);
        // "Every" in what to remember changes nothing.
        let d = read("remind me at 9 to check every file");
        assert!(matches!(d.trigger, Trigger::At { .. }));
        assert_eq!(notice(&d), "check every file");
        assert_eq!((d.repeat, d.hours), (Repeat::Once, 0));
        assert_eq!(
            timeless_reminder("remind me to check every file").as_deref(),
            Some("check every file")
        );
    }

    #[test]
    fn a_pull_request_opened_is_someone_elses_unless_said() {
        let opened = |by_others| Trigger::PrOpened {
            repo: REPO.into(),
            by_others,
        };
        for (when, by_others) in [
            ("when a pull request is opened", true),
            ("every time a new PR is opened", true),
            ("whenever someone opens a pull request", true),
            ("when someone else opens a pull request", true),
            ("when pull requests are opened", true),
            ("when a pull request is opened by someone else", true),
            ("when a pull request is opened in this repo", true),
            ("when any pull request is opened", false),
            ("when anyone opens a pull request", false),
            ("when a pull request is opened by anyone", false),
            ("when a pull request is opened, including mine", false),
        ] {
            let d = read(&format!("{when}, look it over"));
            assert_eq!(d.trigger, opened(by_others), "{when}");
            assert_eq!(d.repeat, Repeat::EveryTime, "{when}");
            assert_eq!(d.steps, [agent("look it over")], "{when}");
            let d = read(&format!("tell me {when}"));
            assert_eq!(d.trigger, opened(by_others), "{when}");
            assert_eq!(d.steps, [notify("A pull request was opened")], "{when}");
        }
        none(&[
            // Only yours, one person's or one branch's can't be said.
            "when I open a pull request, look it over",
            "when a pull request of mine is opened, look it over",
            "when a pull request is opened by dependabot, look it over",
            "when a pull request is opened against main, look it over",
            "when #64 is opened, look it over",
            "when a pull request is opened, merge it",
            "when a pull request is opened look it over",
            // It repeats, so it can't be for once.
            "the next time a pull request is opened, look it over",
        ]);
        assert!(parse("when a pull request is opened, look it over", None, &[]).is_none());
    }

    #[test]
    fn checks_that_fail_on_mine_are_every_time() {
        let mine = Trigger::ChecksFailOnMine { repo: REPO.into() };
        for when in [
            "when checks fail on my pull requests",
            "every time checks fail on a pull request of mine",
            "whenever the checks fail on one of my PRs",
            "when CI fails on any of my pull requests",
            "when the checks of my pull requests fail",
        ] {
            let d = read(&format!("{when}, fix them"));
            assert_eq!(d.trigger, mine, "{when}");
            assert_eq!(d.repeat, Repeat::EveryTime, "{when}");
            assert_eq!(d.steps, [agent("fix them")], "{when}");
        }
        assert_eq!(
            read("tell me when checks fail on my PRs").steps,
            [notify("Checks failed on a pull request of yours")]
        );
        none(&[
            "when checks fail on a pull request, fix them",
            "when CI fails on my pull request, fix it",
            "when checks fail on #64, fix them",
            "when the build breaks on Rik's pull requests, fix it",
        ]);
    }

    #[test]
    fn a_branch_that_gets_new_commits_is_every_time() {
        let moves = |branch: Option<&str>| Trigger::BranchMoves {
            repo: REPO.into(),
            branch: branch.map(Into::into),
        };
        for (when, branch) in [
            ("when main gets new commits", Some("main")),
            ("when the main branch gets new commits", Some("main")),
            ("when the default branch gets new commits", None),
            (
                "every time Release/2.0 gets a new commit",
                Some("Release/2.0"),
            ),
            ("whenever develop gets new commits", Some("develop")),
            ("when new commits land on main", Some("main")),
            ("when new commits are pushed to the default branch", None),
            ("when main moves", Some("main")),
        ] {
            let d = read(&format!("{when}, run npm test"));
            assert_eq!(d.trigger, moves(branch), "{when}");
            assert_eq!(d.repeat, Repeat::EveryTime, "{when}");
            assert_eq!(d.steps, [run("npm test")], "{when}");
        }
        assert_eq!(
            read("let me know when main gets new commits").steps,
            [notify("New commits on main")]
        );
        none(&[
            "when it gets new commits, run npm test",
            "when my branch gets new commits, run npm test",
            "when a pull request gets new commits, run npm test",
            "when #64 gets new commits, run npm test",
            "when the app moves, run npm test",
            "when Rik moves, run npm test",
            "when main gets new commits run it",
        ]);
    }

    #[test]
    fn ci_repeats_unless_the_sentence_says_once() {
        let fails = |branch: &str| Trigger::CiFailed {
            branch: branch.into(),
            project: None,
        };
        for (text, branch, repeat, hours) in [
            (
                "tell me when CI fails on develop",
                "develop",
                Repeat::EveryTime,
                0,
            ),
            (
                "every time CI fails on develop, tell me",
                "develop",
                Repeat::EveryTime,
                0,
            ),
            (
                "each time the build breaks on feat/x, tell me",
                "feat/x",
                Repeat::EveryTime,
                0,
            ),
            ("whenever CI fails, tell me", "main", Repeat::EveryTime, 0),
            (
                "tell me when CI fails on develop for 3 hours",
                "develop",
                Repeat::EveryTime,
                3,
            ),
            (
                "tell me once when CI fails on develop",
                "develop",
                Repeat::Once,
                24,
            ),
            (
                "when CI fails on develop, tell me once",
                "develop",
                Repeat::Once,
                24,
            ),
            (
                "the next time CI fails on develop, tell me",
                "develop",
                Repeat::Once,
                24,
            ),
        ] {
            let d = read(text);
            assert_eq!(d.trigger, fails(branch), "{text}");
            assert_eq!((d.repeat, d.hours), (repeat, hours), "{text}");
            assert_eq!(d.steps.len(), 1, "{text}");
            assert!(matches!(d.steps[0], Step::Notify { .. }), "{text}");
        }
        none(&[
            "every time I look, CI is red",
            "every time I look at this it breaks",
            "every time, tell me",
            // Its name is not known here.
            "when CI fails on the default branch, tell me",
        ]);
    }

    #[test]
    fn one_pull_request_or_session_stays_once() {
        let sessions = vec![("s1".to_string(), "Tidy up".to_string())];
        for text in [
            "tell me when #12 is merged",
            "when checks pass on #12, tell me",
            "tell me when Tidy up finishes",
        ] {
            let d = parse(text, Some(REPO), &sessions).unwrap();
            assert_eq!((d.repeat, d.hours), (Repeat::Once, 24), "{text}");
        }
        assert!(parse("every time #12 is merged, tell me", Some(REPO), &[]).is_none());
        assert!(parse("every time Tidy up finishes, tell me", None, &sessions).is_none());
    }

    #[test]
    fn the_step_is_a_prompt_unless_it_reads_as_a_command_or_a_notice() {
        for (what, steps) in [
            ("run npm test", vec![run("npm test")]),
            (
                "run `make all && echo done`",
                vec![run("make all && echo done")],
            ),
            ("then run ./tools/check.sh.", vec![run("./tools/check.sh")]),
            ("run the tests", vec![agent("run the tests")]),
            (
                "run npm test in the web folder",
                vec![agent("run npm test in the web folder")],
            ),
            (
                "run npm test and fix what fails",
                vec![run("npm test"), agent("fix what fails")],
            ),
            (
                "run npm test, then tell me",
                vec![run("npm test"), notify("CI failed on main")],
            ),
            (
                "fix the build and let me know",
                vec![agent("fix the build"), notify("CI failed on main")],
            ),
            (
                "run npm test and npm run lint",
                vec![run("npm test"), run("npm run lint")],
            ),
            (
                "run npm test and make a list",
                vec![run("npm test"), agent("make a list")],
            ),
            ("npm test", vec![run("npm test")]),
            (
                "tell me and fix it now",
                vec![notify("CI failed on main"), agent("fix it now")],
            ),
            ("could you let me know", vec![notify("CI failed on main")]),
            ("ping me about it", vec![notify("CI failed on main")]),
            ("ask an agent to fix it", vec![agent("fix it")]),
            ("notify me", vec![notify("CI failed on main")]),
            ("tell me to call Dani", vec![notify("call Dani")]),
            ("tell me what broke", vec![agent("tell me what broke")]),
            // Code named in a prompt is not a command.
            (
                "look at `src/main.rs`",
                vec![agent("look at `src/main.rs`")],
            ),
        ] {
            let text = format!("every time CI fails on main, {what}");
            assert_eq!(read(&text).steps, steps, "{text}");
        }
        // The one-time kinds read what follows the comma the same way.
        let d = read("when #12 is merged, update `CHANGELOG.md`");
        assert_eq!(d.steps, [agent("update `CHANGELOG.md`")]);
    }

    #[test]
    fn a_part_that_would_be_lost_is_not_a_guess() {
        none(&[
            // A second branch, event or moment.
            "every day at 9, and 17:30, review the commits",
            "when CI fails on main and develop, fix the build",
            "tell me when CI fails on main or develop",
            "when a pull request is opened and CI fails, look at it",
            "when main gets new commits or CI fails, tell me",
            "every 5 minutes, check the deploy when CI fails",
            "every 30 minutes, run npm test every time I push",
            "every 30 minutes, run npm test for 3 hours",
            "every day at 9, run npm test at 10",
            // What to do, not set apart from the branch.
            "when CI fails on main fix the build",
            "when #12 is merged, update the changelog unless it is a draft",
            // An agent would merge without the checks a merge step makes.
            "when CI fails on main, merge it",
            "when nobody gets new commits, tell me",
            "every day at 13pm, review the commits",
            // "Once it happens" is one time, which these can't be.
            "once a pull request is opened, look it over",
        ]);
        let first = read("when CI fails on main for 3 hours, fix the build");
        assert_eq!(
            (first.steps, first.hours),
            (vec![agent("fix the build")], 3)
        );
        let once = read("once CI fails on main, tell me");
        assert_eq!(once.repeat, Repeat::Once);
        let and_more = read("tell me when CI fails on main and ask an agent to fix it");
        assert_eq!(
            and_more.steps,
            [agent("fix it"), notify("CI failed on main")]
        );
    }

    #[test]
    fn a_schedule_is_named_after_what_it_does() {
        for (text, title) in [
            ("every 30 minutes, run npm test", "Run `npm test`"),
            ("every 30 minutes, tidy the docs.", "Tidy the docs"),
            (
                "every weekday at 9, read every open pull request and write up what each one waits for",
                "Read every open pull request and write up what…",
            ),
            (
                "when main gets new commits, run npm test",
                "When main gets new commits",
            ),
        ] {
            assert_eq!(read(text).title, title);
        }
    }

    #[test]
    fn sentences_that_repeat_sound_like_rules() {
        assert!(sounds_like_rule("every other day at 9, water the plants"));
        assert!(sounds_like_rule("every time I push, run the tests"));
        assert!(!sounds_like_rule("check every file in src"));
        assert!(!sounds_like_rule("is the build red every day at 9?"));
    }

    /// The model's answer with every field, as the schema makes it.
    fn answer(trigger: Value, repeat: &str) -> Value {
        let mut v = json!({
            "understood": true,
            "trigger": {
                "type": "", "number": 0, "branch": "", "session": "", "minutes": 0,
                "every": "", "days": [], "time": "", "by_others": true
            },
            "repeat": repeat,
            "steps": [{"type": "agent", "text": "Look it over"}],
            "hours": 0
        });
        for (key, value) in trigger.as_object().unwrap() {
            v["trigger"][key] = value.clone();
        }
        v
    }

    #[test]
    fn the_schema_names_every_field_the_answer_has() {
        let s = schema();
        let full = answer(json!({}), "every_time");
        for (schema, value) in [(&s, &full), (&s["properties"]["trigger"], &full["trigger"])] {
            let mut required: Vec<_> = schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|k| k.as_str().unwrap())
                .collect();
            required.sort_unstable();
            let keys = |v: &Value| -> Vec<String> {
                let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
                keys.sort();
                keys
            };
            assert_eq!(keys(&schema["properties"]), required);
            assert_eq!(keys(value), required);
            assert_eq!(schema["additionalProperties"], json!(false));
        }
    }

    #[test]
    fn the_models_schedules_and_events_are_read() {
        let repo = || REPO.to_string();
        for (trigger, want) in [
            (
                json!({"type": "schedule", "every": "minutes", "number": 30}),
                Trigger::Schedule(Schedule::Minutes { count: 30 }),
            ),
            (
                json!({"type": "schedule", "every": "hours", "number": 2}),
                Trigger::Schedule(Schedule::Hours { count: 2 }),
            ),
            (
                json!({"type": "schedule", "every": "days", "days": ["mon", "tue", "wed", "thu", "fri"], "time": "09:00"}),
                Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
            ),
            (
                json!({"type": "schedule", "every": "days", "days": ["mon", "thu"], "time": "17:30"}),
                Trigger::Schedule(Schedule::Days {
                    days: [1, 4].into_iter().collect(),
                    hour: 17,
                    minute: 30,
                }),
            ),
            (
                json!({"type": "schedule", "every": "month", "number": 15, "time": "12:00"}),
                Trigger::Schedule(Schedule::Monthly {
                    day: 15,
                    hour: 12,
                    minute: 0,
                }),
            ),
            (
                json!({"type": "pr_opened", "by_others": false}),
                Trigger::PrOpened {
                    repo: repo(),
                    by_others: false,
                },
            ),
            (
                json!({"type": "checks_fail_on_mine"}),
                Trigger::ChecksFailOnMine { repo: repo() },
            ),
            (
                json!({"type": "branch_moves"}),
                Trigger::BranchMoves {
                    repo: repo(),
                    branch: None,
                },
            ),
            (
                json!({"type": "branch_moves", "branch": "release"}),
                Trigger::BranchMoves {
                    repo: repo(),
                    branch: Some("release".into()),
                },
            ),
        ] {
            let d = from_json(&answer(trigger, "every_time"), Some(REPO), &[]).unwrap();
            assert_eq!(d.trigger, want);
            assert_eq!((d.repeat, d.hours), (Repeat::EveryTime, 0), "{want:?}");
        }
        let ci = json!({"type": "ci_failed", "branch": "main"});
        let d = from_json(&answer(ci.clone(), "once"), None, &[]).unwrap();
        assert_eq!(d.repeat, Repeat::Once);
        let d = from_json(&answer(ci, "every_time"), None, &[]).unwrap();
        assert_eq!((d.repeat, d.hours), (Repeat::EveryTime, 0));
    }

    #[test]
    fn a_reminder_the_model_reads_does_not_end_before_it_rings() {
        let mut v = answer(json!({"type": "at", "minutes": 3 * 24 * 60}), "once");
        v["steps"] = json!([{"type": "notify", "text": "Renew the domain"}]);
        v["hours"] = json!(24);
        let d = from_json(&v, None, &[]).unwrap();
        assert!(matches!(d.trigger, Trigger::At { .. }));
        assert_eq!((d.repeat, d.hours), (Repeat::Once, 0));
    }

    #[test]
    fn the_models_answer_is_refused_where_validate_would() {
        let every = "every_time";
        for (trigger, repeat) in [
            (json!({"type": "schedule"}), every),
            (
                json!({"type": "schedule", "every": "minutes", "number": 2}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "minutes", "number": 90000}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "hours", "number": 0}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "hours", "number": 300}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "days", "time": "09:00"}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "days", "days": ["mon", "someday"], "time": "09:00"}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "days", "days": ["mon"], "time": "9am"}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "days", "days": ["mon"]}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "month", "number": 32, "time": "09:00"}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "month", "time": "09:00"}),
                every,
            ),
            (
                json!({"type": "schedule", "every": "hours", "number": 2}),
                "once",
            ),
            (json!({"type": "pr_opened"}), "once"),
            (json!({"type": "branch_moves", "branch": "a b"}), every),
            (json!({"type": "pr_merged", "number": 64}), every),
            (json!({"type": "ci_failed", "branch": "main"}), "sometimes"),
        ] {
            let got = from_json(&answer(trigger.clone(), repeat), Some(REPO), &[]);
            assert!(got.is_err(), "{trigger} {repeat}: {got:?}");
        }
        for kind in ["pr_opened", "checks_fail_on_mine", "branch_moves"] {
            let v = answer(json!({"type": kind}), every);
            assert!(
                from_json(&v, None, &[]).is_err(),
                "{kind} needs a repository"
            );
        }
        let mut merge = answer(json!({"type": "pr_opened"}), every);
        merge["steps"] = json!([{"type": "merge", "text": ""}]);
        assert!(from_json(&merge, Some(REPO), &[]).is_err());
        // It says why, as the editor would.
        let short = json!({"type": "schedule", "every": "minutes", "number": 2});
        assert_eq!(
            from_json(&answer(short, every), None, &[]).unwrap_err(),
            Invalid::TooOften.describe()
        );
    }
}
