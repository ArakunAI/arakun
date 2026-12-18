//! The OSC sequences a program uses to say how it is doing. alacritty's parser
//! drops them, so [`Scanner`] picks them out of the output before it parses:
//!
//! - OSC 7501, the Program Status Protocol
//!   (<https://www.superlogical.com/rex/docs/build/program-status>): working,
//!   blocked on the person, done, error or idle. Claude Code sends it once the
//!   terminal answers its `OSC 7501 ; ?` probe.
//! - OSC 9 (iTerm2) and OSC 777 `notify` (rxvt): one-off notifications.
//! - OSC 9;4 (ConEmu): progress, mapped to the root record until the program
//!   sends OSC 7501, as the protocol allows.
//! - OSC 133;A: a new shell prompt, after which nothing is working any more.

use std::collections::BTreeMap;

use base64::Engine as _;

/// What a terminal answers to `OSC 7501 ; ?`: it understands the protocol.
pub const STATUS_REPLY: &[u8] = b"\x1b]7501;?\x1b\\";

/// The longest OSC kept. Longer ones are dropped, and those this module does not
/// read are never buffered at all.
const MAX_OSC: usize = 4096;
/// The most records one terminal keeps; reports for new ids past it are dropped.
const MAX_RECORDS: usize = 64;
/// The most characters kept of a notification, a title or a message.
const MAX_TEXT: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// At rest, waiting for the next instruction.
    Idle,
    Working,
    /// Finished, with a result the person has not seen yet.
    Done,
    /// Cannot go on until the person acts.
    Blocked,
    /// Failed and stopped.
    Error,
}

impl State {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "done" => Self::Done,
            "blocked" => Self::Blocked,
            "error" => Self::Error,
            _ => return None,
        })
    }

    /// Ranks the states for a terminal whose program reports no root record:
    /// the one a person should look at first wins.
    fn urgency(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Done => 1,
            Self::Working => 2,
            Self::Error => 3,
            Self::Blocked => 4,
        }
    }

    /// Ends with the program or a new shell prompt; the others stay until cleared.
    fn is_live(self) -> bool {
        matches!(self, Self::Working | Self::Blocked)
    }
}

/// What a blocked program waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Permission,
    Question,
    Auth,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "permission" => Self::Permission,
            "question" => Self::Question,
            "auth" => Self::Auth,
            _ => return None,
        })
    }
}

/// One record of the Program Status Protocol: the program itself (the root) or
/// one of its parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub state: Option<State>,
    pub kind: Option<Kind>,
    /// 0 to 100; `None` when the program does not know.
    pub progress: Option<u8>,
    /// Which program it is, for example `claude-code`.
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
}

impl Record {
    pub fn state(&self) -> State {
        self.state.unwrap_or(State::Idle)
    }
}

/// An OSC 7501 report: `state=clear` has no state, and removes records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// A `/`-separated path; empty for the root record.
    pub id: String,
    pub record: Record,
}

/// A sequence [`Scanner`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Osc {
    /// `OSC 7501 ; ?`, answered with [`STATUS_REPLY`].
    StatusQuery,
    Status(Report),
    Notify {
        title: Option<String>,
        body: String,
    },
    /// OSC 9;4: `Some` while busy or failed, `None` once it is over.
    Progress(Option<(State, Option<u8>)>),
    /// OSC 133;A.
    Prompt,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Ground,
    Escape,
    /// Inside an OSC this module reads: its bytes go to the buffer.
    Keep,
    /// Inside an OSC it does not read, or one past [`MAX_OSC`].
    Skip,
    /// An ESC inside an OSC: `\` ends it, and anything else does too.
    KeepEscape,
    SkipEscape,
}

/// Finds the sequences of [`Osc`] in a terminal's output, which may split them
/// anywhere between reads.
#[derive(Default)]
pub struct Scanner {
    phase: Phase,
    buf: Vec<u8>,
}

impl Scanner {
    pub fn scan(&mut self, bytes: &[u8], out: &mut Vec<Osc>) {
        let mut rest = bytes;
        while let Some((&byte, tail)) = rest.split_first() {
            rest = tail;
            match self.phase {
                Phase::Ground if byte == 0x1b => self.phase = Phase::Escape,
                Phase::Ground => {
                    // Most output has no escape at all: jump to the next one.
                    let Some(at) = rest.iter().position(|&b| b == 0x1b) else {
                        return;
                    };
                    rest = &rest[at + 1..];
                    self.phase = Phase::Escape;
                }
                Phase::Escape => self.escape(byte),
                Phase::Keep => match byte {
                    0x07 => self.end(out),
                    0x1b => self.phase = Phase::KeepEscape,
                    0x18 | 0x1a => self.phase = Phase::Ground,
                    _ => self.keep(byte),
                },
                Phase::Skip => match byte {
                    0x07 | 0x18 | 0x1a => self.phase = Phase::Ground,
                    0x1b => self.phase = Phase::SkipEscape,
                    _ => {}
                },
                Phase::KeepEscape => {
                    self.end(out);
                    self.after_string(byte);
                }
                Phase::SkipEscape => self.after_string(byte),
            }
        }
    }

    fn escape(&mut self, byte: u8) {
        match byte {
            b']' => {
                self.buf.clear();
                self.phase = Phase::Keep;
            }
            0x1b => self.phase = Phase::Escape,
            _ => self.phase = Phase::Ground,
        }
    }

    /// The byte after the ESC that ended a string: `\` completes ST, anything else
    /// starts the next escape sequence, as alacritty reads it.
    fn after_string(&mut self, byte: u8) {
        self.phase = Phase::Ground;
        if byte != b'\\' {
            self.escape(byte);
        }
    }

    fn keep(&mut self, byte: u8) {
        self.buf.push(byte);
        let wanted = match self.buf.iter().position(|&b| b == b';') {
            // Decide on the number as soon as it is whole, so the OSCs this
            // module does not read (images, the clipboard) are never buffered.
            Some(at) => matches!(&self.buf[..at], b"7501" | b"9" | b"777" | b"133"),
            None => self.buf.len() <= 4 && byte.is_ascii_digit(),
        };
        if !wanted || self.buf.len() > MAX_OSC {
            self.buf.clear();
            self.phase = Phase::Skip;
        }
    }

    fn end(&mut self, out: &mut Vec<Osc>) {
        self.phase = Phase::Ground;
        out.extend(parse(&self.buf));
        self.buf.clear();
    }
}

fn parse(buf: &[u8]) -> Option<Osc> {
    let text = String::from_utf8_lossy(buf);
    let (number, rest) = text.split_once(';')?;
    match number {
        "7501" if rest.trim() == "?" => Some(Osc::StatusQuery),
        "7501" => report(rest).map(Osc::Status),
        "9" => conemu(rest).unwrap_or_else(|| {
            let body = clean(rest)?;
            Some(Osc::Notify { title: None, body })
        }),
        "777" => {
            let mut parts = rest.splitn(3, ';');
            if parts.next()? != "notify" {
                return None;
            }
            let title = parts.next().and_then(clean);
            let body = parts.next().and_then(clean);
            match (title, body) {
                (title, Some(body)) => Some(Osc::Notify { title, body }),
                (Some(title), None) => Some(Osc::Notify {
                    title: None,
                    body: title,
                }),
                (None, None) => None,
            }
        }
        "133" if rest.starts_with('A') => Some(Osc::Prompt),
        _ => None,
    }
}

/// ConEmu's numbered OSC 9 commands, which are not notifications. `None` when
/// `rest` is not one; `Some(None)` for one this module does not read.
fn conemu(rest: &str) -> Option<Option<Osc>> {
    let mut parts = rest.split(';');
    let command: u8 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&command) {
        return None;
    }
    if command != 4 {
        return Some(None);
    }
    let state = parts.next().and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
    let progress = parts
        .next()
        .and_then(|s| s.parse::<u8>().ok())
        .map(|p| p.min(100));
    Some(Some(Osc::Progress(match state {
        1 => Some((State::Working, progress)),
        2 => Some((State::Error, progress)),
        3 => Some((State::Working, None)),
        4 => Some((State::Working, progress)),
        _ => None,
    })))
}

/// Text a person reads: no control characters, trimmed, and not too long.
fn clean(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn report(body: &str) -> Option<Report> {
    let mut pairs = BTreeMap::new();
    for pair in body.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let key_ok = !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase());
        let value_ok = value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b));
        if key_ok && value_ok {
            pairs.insert(key, value);
        }
    }
    let state = match *pairs.get("state")? {
        "clear" => None,
        s => Some(State::parse(s)?),
    };
    let text = |key| match pairs.get(key) {
        None => Some(None),
        Some(v) => decode(v).map(Some),
    };
    let record = Record {
        state,
        kind: pairs.get("kind").and_then(|k| Kind::parse(k)),
        progress: pairs
            .get("progress")
            .and_then(|p| p.parse::<u8>().ok())
            .filter(|p| *p <= 100),
        app: pairs
            .get("app")
            .filter(|a| !a.is_empty())
            .map(|a| a.to_string()),
        title: text("title")?,
        msg: text("msg")?,
    };
    let id = pairs.get("id").map_or("", |id| id.trim_matches('/'));
    Some(Report {
        id: id.to_string(),
        record,
    })
}

/// A `title` or `msg`: base64 of UTF-8 with no control characters. `None`
/// throws the whole report away, as the protocol says.
fn decode(value: &str) -> Option<String> {
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let text = String::from_utf8(engine.decode(value).ok()?).ok()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    Some(text.chars().take(MAX_TEXT).collect())
}

/// The records a terminal's programs reported, by id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Records {
    by_id: BTreeMap<String, Record>,
    /// A program sent OSC 7501: OSC 9;4 no longer speaks for the root record.
    reported: bool,
}

impl Records {
    /// Applies `report`; true when anything changed.
    pub fn apply(&mut self, report: Report) -> bool {
        self.reported = true;
        let Report { id, record } = report;
        if record.state.is_none() {
            let before = self.by_id.len();
            if id.is_empty() {
                self.by_id.clear();
            } else {
                let children = format!("{id}/");
                self.by_id
                    .retain(|k, _| k != &id && !k.starts_with(&children));
            }
            return self.by_id.len() != before;
        }
        if !self.by_id.contains_key(&id) && self.by_id.len() >= MAX_RECORDS {
            return false;
        }
        self.by_id.insert(id, record.clone()) != Some(record)
    }

    /// OSC 9;4, for programs that do not send OSC 7501.
    pub fn progress(&mut self, progress: Option<(State, Option<u8>)>) -> bool {
        if self.reported {
            return false;
        }
        match progress {
            Some((state, progress)) => {
                let record = Record {
                    state: Some(state),
                    progress,
                    ..Record::default()
                };
                self.by_id.insert(String::new(), record.clone()) != Some(record)
            }
            None => self.by_id.remove("").is_some(),
        }
    }

    /// A new shell prompt, or the program ended: what was working or blocked
    /// no longer is. Done and error stay for the person to see. The next
    /// program may only send OSC 9;4, so it speaks for the root again.
    pub fn settle(&mut self) -> bool {
        let before = self.by_id.len();
        self.by_id.retain(|_, r| !r.state().is_live());
        self.reported = false;
        self.by_id.len() != before
    }

    /// Some record is working or blocked: it ends with its program.
    pub fn live(&self) -> bool {
        self.by_id.values().any(|r| r.state().is_live())
    }

    /// The terminal's status: the root record, or when the program reports only
    /// parts, the part a person should look at first. Children inherit `app`.
    pub fn status(&self) -> Option<Record> {
        let (id, record) = match self.by_id.get_key_value("") {
            Some(root) => root,
            None => self.by_id.iter().max_by_key(|(_, r)| r.state().urgency())?,
        };
        let mut record = record.clone();
        if record.app.is_none() {
            let mut parent = id.as_str();
            while record.app.is_none() && !parent.is_empty() {
                parent = parent.rsplit_once('/').map_or("", |(p, _)| p);
                record.app = self.by_id.get(parent).and_then(|r| r.app.clone());
            }
        }
        Some(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(chunks: &[&[u8]]) -> Vec<Osc> {
        let mut scanner = Scanner::default();
        let mut out = Vec::new();
        for chunk in chunks {
            scanner.scan(chunk, &mut out);
        }
        out
    }

    fn b64(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }

    fn status(state: State) -> Record {
        Record {
            state: Some(state),
            ..Record::default()
        }
    }

    #[test]
    fn a_status_query_is_found_with_either_terminator() {
        assert_eq!(scan(&[b"\x1b]7501;?\x07"]), [Osc::StatusQuery]);
        assert_eq!(scan(&[b"a\x1b]7501;?\x1b\\b"]), [Osc::StatusQuery]);
    }

    #[test]
    fn a_report_reads_every_key() {
        let msg = b64("answer: tea or coffee?");
        let seq = format!(
            "\x1b]7501;state=blocked:kind=question:app=claude-code:progress=40:msg={msg}\x1b\\"
        );
        let [Osc::Status(report)] = &scan(&[seq.as_bytes()])[..] else {
            panic!("no report");
        };
        assert_eq!(report.id, "");
        assert_eq!(report.record.state, Some(State::Blocked));
        assert_eq!(report.record.kind, Some(Kind::Question));
        assert_eq!(report.record.app.as_deref(), Some("claude-code"));
        assert_eq!(report.record.progress, Some(40));
        assert_eq!(report.record.msg.as_deref(), Some("answer: tea or coffee?"));
    }

    #[test]
    fn a_sequence_split_across_reads_is_whole() {
        let seq = b"x\x1b]7501;state=working:app=cargo\x1b\\y";
        for at in 0..seq.len() {
            let (a, b) = seq.split_at(at);
            let found = scan(&[a, b]);
            assert!(
                matches!(&found[..], [Osc::Status(r)] if r.record.state == Some(State::Working)),
                "split at {at}: {found:?}"
            );
        }
    }

    #[test]
    fn a_malformed_pair_is_skipped_and_a_bad_state_drops_the_report() {
        let found = scan(&[b"\x1b]7501;state=working:bad:Key=x:app=a b:kind=nope\x07"]);
        let [Osc::Status(report)] = &found[..] else {
            panic!("{found:?}");
        };
        assert_eq!(report.record.app, None);
        assert_eq!(report.record.kind, None);
        assert_eq!(scan(&[b"\x1b]7501;state=sleeping\x07"]), []);
        assert_eq!(scan(&[b"\x1b]7501;app=x\x07"]), []);
    }

    #[test]
    fn bad_base64_or_control_characters_drop_the_report() {
        assert_eq!(scan(&[b"\x1b]7501;state=done:msg=a\x07"]), []);
        let seq = format!("\x1b]7501;state=done:msg={}\x07", b64("a\nb"));
        assert_eq!(scan(&[seq.as_bytes()]), []);
        // Padding is optional.
        let seq = format!(
            "\x1b]7501;state=done:title={}\x07",
            b64("ab").trim_end_matches('=')
        );
        assert!(
            matches!(&scan(&[seq.as_bytes()])[..], [Osc::Status(r)] if r.record.title.as_deref() == Some("ab"))
        );
    }

    #[test]
    fn notifications_come_from_osc_9_and_777() {
        assert_eq!(
            scan(&[b"\x1b]9;Build finished\x07"]),
            [Osc::Notify {
                title: None,
                body: "Build finished".into()
            }]
        );
        assert_eq!(
            scan(&[b"\x1b]777;notify;Codex;Needs approval; now\x1b\\"]),
            [Osc::Notify {
                title: Some("Codex".into()),
                body: "Needs approval; now".into()
            }]
        );
        assert_eq!(scan(&[b"\x1b]777;preexec\x07"]), []);
    }

    #[test]
    fn osc_9_numbered_commands_are_not_notifications() {
        assert_eq!(
            scan(&[b"\x1b]9;4;1;30\x07"]),
            [Osc::Progress(Some((State::Working, Some(30))))]
        );
        assert_eq!(scan(&[b"\x1b]9;4;0;\x07"]), [Osc::Progress(None)]);
        assert_eq!(
            scan(&[b"\x1b]9;4;2\x07"]),
            [Osc::Progress(Some((State::Error, None)))]
        );
        assert_eq!(scan(&[b"\x1b]9;9;/home\x07"]), []);
    }

    #[test]
    fn other_oscs_are_skipped_without_being_kept() {
        let mut scanner = Scanner::default();
        let mut out = Vec::new();
        scanner.scan(b"\x1b]52;c;", &mut out);
        scanner.scan(&[b'A'; 100_000], &mut out);
        assert!(scanner.buf.is_empty());
        scanner.scan(b"\x07\x1b]0;title\x07\x1b]133;A\x07", &mut out);
        assert_eq!(out, [Osc::Prompt]);
    }

    #[test]
    fn an_osc_that_is_too_long_is_dropped() {
        let long = format!("\x1b]9;{}\x07\x1b]9;after\x07", "x".repeat(MAX_OSC + 10));
        assert_eq!(
            scan(&[long.as_bytes()]),
            [Osc::Notify {
                title: None,
                body: "after".into()
            }]
        );
    }

    #[test]
    fn an_escape_inside_an_osc_ends_it_and_starts_the_next() {
        // As alacritty reads it: ESC ends the string, `]` starts another OSC.
        assert_eq!(
            scan(&[b"\x1b]9;one\x1b\x1b]9;two\x07"]),
            [
                Osc::Notify {
                    title: None,
                    body: "one".into()
                },
                Osc::Notify {
                    title: None,
                    body: "two".into()
                }
            ]
        );
        // CAN cancels it.
        assert_eq!(scan(&[b"\x1b]9;gone\x18\x07"]), []);
    }

    fn report(id: &str, record: Record) -> Report {
        Report {
            id: id.into(),
            record,
        }
    }

    #[test]
    fn each_report_replaces_its_record_and_clear_removes_children() {
        let mut records = Records::default();
        let mut root = status(State::Working);
        root.app = Some("claude-code".into());
        assert!(records.apply(report("", root.clone())));
        assert!(!records.apply(report("", root)));
        records.apply(report("bg/one", status(State::Working)));
        records.apply(report("bg/one/sub", status(State::Working)));
        records.apply(report("bgx", status(State::Done)));
        assert!(records.apply(report("bg/one", Record::default())));
        assert_eq!(records.by_id.keys().collect::<Vec<_>>(), ["", "bgx"]);
        // A report leaves out what it does not repeat.
        records.apply(report("", status(State::Done)));
        assert_eq!(records.status(), Some(status(State::Done)));
        assert!(records.apply(report("", Record::default())));
        assert_eq!(records.status(), None);
    }

    #[test]
    fn without_a_root_the_most_urgent_part_shows_with_its_parents_app() {
        let mut records = Records::default();
        records.apply(report(
            "build",
            Record {
                app: Some("cargo".into()),
                ..status(State::Working)
            },
        ));
        records.apply(report("build/test", status(State::Blocked)));
        records.apply(report("lint", status(State::Done)));
        let shown = records.status().unwrap();
        assert_eq!(shown.state, Some(State::Blocked));
        assert_eq!(shown.app.as_deref(), Some("cargo"));
    }

    #[test]
    fn a_new_prompt_drops_working_and_blocked_but_keeps_done() {
        let mut records = Records::default();
        records.apply(report("", status(State::Blocked)));
        records.apply(report("a", status(State::Done)));
        assert!(records.live());
        assert!(records.settle());
        assert!(!records.live());
        assert_eq!(records.status(), Some(status(State::Done)));
        assert!(!records.settle());
    }

    #[test]
    fn after_a_program_ends_progress_speaks_again() {
        let mut records = Records::default();
        records.apply(report("", status(State::Done)));
        assert!(!records.progress(Some((State::Working, None))));
        records.settle();
        assert!(records.progress(Some((State::Working, Some(5)))));
        assert_eq!(records.status().unwrap().progress, Some(5));
    }

    #[test]
    fn progress_speaks_for_the_root_until_a_report_comes() {
        let mut records = Records::default();
        assert!(records.progress(Some((State::Working, Some(10)))));
        assert_eq!(records.status().unwrap().progress, Some(10));
        assert!(records.progress(None));
        assert_eq!(records.status(), None);
        records.apply(report("", status(State::Idle)));
        assert!(!records.progress(Some((State::Error, None))));
        assert_eq!(records.status(), Some(status(State::Idle)));
    }

    #[test]
    fn records_past_the_limit_are_dropped() {
        let mut records = Records::default();
        for i in 0..MAX_RECORDS + 5 {
            records.apply(report(&format!("t{i}"), status(State::Working)));
        }
        assert_eq!(records.by_id.len(), MAX_RECORDS);
    }
}
