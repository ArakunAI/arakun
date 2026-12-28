//! `arakun automation`: from its flags to an [`Automation`] and back. The
//! window reads the same words the command checked, so everything here is a
//! plain function of them; what it prints is in `cli_text.rs`.

use std::path::{Path, PathBuf};

use super::sentence::Clock;
use super::{Automation, Repeat, RunsIn, Step, Trigger};
use crate::agent::AgentKind;
use crate::schedule::{self, Days, Schedule, parse_time};

/// How many runs `history` prints unless told otherwise.
const HISTORY: usize = 20;

/// What `arakun automation` was asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    List {
        /// A folder of the project; None is the folder it ran in.
        project: Option<String>,
        json: bool,
    },
    Show {
        which: String,
        json: bool,
    },
    History {
        which: String,
        count: usize,
        json: bool,
    },
    Run {
        which: String,
        /// The pull request it runs on, for a trigger that names none.
        pull: Option<u64>,
        wait: bool,
    },
    /// How run `0` stands: what `run --wait` asks until it ended. Not in the
    /// help, as only the command itself sends it.
    RunState(u64),
    Switch {
        which: String,
        on: bool,
    },
    Add {
        project: Option<String>,
        flags: Flags,
    },
    Edit {
        which: String,
        flags: Flags,
    },
    Remove {
        which: String,
    },
}

/// Why the words after `arakun automation` stop it before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    Help,
    /// A flag it doesn't take.
    Flag(String),
    Usage,
    Says(String),
}

fn says<T>(text: impl Into<String>) -> Result<T, Wrong> {
    Err(Wrong::Says(text.into()))
}

/// What `add` and `edit` were given. None, or empty, was not given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flags {
    name: Option<String>,
    start: Option<Start>,
    at: Option<String>,
    pull: Option<u64>,
    branch: Option<String>,
    steps: Vec<Step>,
    runs_in: Option<String>,
    on: Option<String>,
    once: bool,
    off: bool,
}

/// The flag that says what starts it. `--at` is apart: on its own it is a
/// moment, and with `--days` or `--monthly` it is their time.
#[derive(Clone, Debug, PartialEq)]
enum Start {
    ByHand,
    Every(Schedule),
    Daily(u8, u8),
    Days(Days),
    Monthly(u8),
    When(When),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    ChecksPass,
    Merged,
    Opened,
    ChecksFail,
    CiFails,
    BranchMoves,
}

impl When {
    /// The names an event has in `ARAKUN_EVENT` too (`EventKind::name`).
    const ALL: [(&'static str, Self); 6] = [
        ("checks-pass", Self::ChecksPass),
        ("merged", Self::Merged),
        ("opened", Self::Opened),
        ("checks-fail", Self::ChecksFail),
        ("ci-fails", Self::CiFails),
        ("branch-moves", Self::BranchMoves),
    ];

    fn name(self) -> &'static str {
        let named = Self::ALL.iter().find(|(_, w)| *w == self);
        named.map_or("", |(name, _)| name)
    }

    fn of(trigger: &Trigger) -> Option<Self> {
        Some(match trigger {
            Trigger::PrChecksPass { .. } => Self::ChecksPass,
            Trigger::PrMerged { .. } => Self::Merged,
            Trigger::PrOpened { .. } => Self::Opened,
            Trigger::ChecksFailOnMine { .. } => Self::ChecksFail,
            Trigger::CiFailed { .. } => Self::CiFails,
            Trigger::BranchMoves { .. } => Self::BranchMoves,
            Trigger::ByHand
            | Trigger::Schedule(_)
            | Trigger::At { .. }
            | Trigger::SessionDone { .. } => return None,
        })
    }

    fn takes_pull(self) -> bool {
        matches!(self, Self::ChecksPass | Self::Merged)
    }

    fn takes_branch(self) -> bool {
        matches!(self, Self::CiFails | Self::BranchMoves)
    }
}

/// `list --json` and so on: the words after `arakun automation`.
pub fn parse(args: &[String]) -> Result<Cmd, Wrong> {
    let (sub, rest) = args.split_first().ok_or(Wrong::Usage)?;
    if crate::cli::is_help(sub) {
        return Err(Wrong::Help);
    }
    // A name of more words needs no quotes: it ends at the first flag.
    let named = rest.iter().take_while(|w| !w.starts_with('-')).count();
    let (which, flags) = rest.split_at(named);
    let which = (named > 0).then(|| which.join(" "));
    let need = || which.clone().ok_or(Wrong::Usage);
    let mut words = Words(flags.iter());
    let (mut project, mut json, mut wait, mut pull) = (None, false, false, None);
    let (mut count, mut given) = (HISTORY, Flags::default());
    let sub = sub.as_str();
    while let Some(flag) = words.0.next() {
        match (sub, flag.as_str()) {
            (_, flag) if crate::cli::is_help(flag) => return Err(Wrong::Help),
            ("list" | "show" | "history", "--json") => json = true,
            ("list" | "add", "--project") => project = Some(words.value(flag)?),
            ("history", "-n") => count = words.number(flag)?,
            ("run", "--wait") => wait = true,
            ("run", "--pr") => pull = Some(words.number(flag)?),
            ("add" | "edit", flag) => given.take(flag, &mut words)?,
            _ => return Err(Wrong::Flag(flag.clone())),
        }
    }
    Ok(match sub {
        "list" | "add" if which.is_some() => return Err(Wrong::Usage),
        "list" => Cmd::List { project, json },
        "add" => Cmd::Add {
            project,
            flags: given,
        },
        "show" => Cmd::Show {
            which: need()?,
            json,
        },
        "history" => Cmd::History {
            which: need()?,
            count,
            json,
        },
        "run" => Cmd::Run {
            which: need()?,
            pull,
            wait,
        },
        "run-state" => Cmd::RunState(need()?.parse().map_err(|_| Wrong::Usage)?),
        "on" | "off" => Cmd::Switch {
            which: need()?,
            on: sub == "on",
        },
        "edit" => {
            let which = need()?;
            if given == Flags::default() {
                return says("say what to change, such as --name or --daily");
            }
            Cmd::Edit {
                which,
                flags: given,
            }
        }
        "remove" => Cmd::Remove { which: need()? },
        _ => return Err(Wrong::Usage),
    })
}

/// Whether a command can run an automation with this trigger on pull request
/// `pull`, or on what the trigger itself names; else what to say.
pub fn run_about(trigger: &Trigger, pull: Option<u64>) -> Result<(), String> {
    let named = trigger.pull().map(|(_, number)| number);
    match (pull, named) {
        (None, None) if trigger.from_pull() => Err(
            "say which pull request to run it on: arakun automation run <name or id> --pr <number>"
                .into(),
        ),
        (Some(_), None) if !trigger.from_pull() => {
            Err("no pull request starts it: leave out --pr".into())
        }
        (Some(given), Some(named)) if given != named => Err(format!(
            "it is about #{named}, not #{given}: leave out --pr"
        )),
        _ => Ok(()),
    }
}

/// The flags still to read.
struct Words<'a>(std::slice::Iter<'a, String>);

impl Words<'_> {
    /// What follows `flag`. Another flag there means it was left out; a text
    /// may start with a dash of its own.
    fn value(&mut self, flag: &str) -> Result<String, Wrong> {
        match self.0.next() {
            Some(v) if !v.trim().is_empty() && !FLAGS.contains(&v.as_str()) => Ok(v.clone()),
            _ => says(format!("{flag} needs a value")),
        }
    }

    fn number<T: std::str::FromStr>(&mut self, flag: &str) -> Result<T, Wrong> {
        let v = self.value(flag)?;
        let number = v.trim_start_matches('#').parse();
        number.or_else(|_| says(format!("{flag} takes a number, not `{v}`")))
    }

    fn time(&mut self, flag: &str) -> Result<(u8, u8), Wrong> {
        let v = self.value(flag)?;
        parse_time(&v).map_or_else(
            || says(format!("{flag} takes a time such as 09:00, not `{v}`")),
            Ok,
        )
    }
}

/// What `--on` calls the computer the command runs on.
pub const HERE: &str = "this-computer";

/// Every flag, so that one is never taken for another's value.
const FLAGS: &[&str] = &[
    "--project",
    "--json",
    "--wait",
    "--name",
    "--by-hand",
    "--every",
    "--daily",
    "--days",
    "--monthly",
    "--at",
    "--when",
    "--pr",
    "--branch",
    "--agent",
    "--prompt",
    "--run",
    "--notice",
    "--merge",
    "--in",
    "--on",
    "--once",
    "--off",
    "--help",
];

impl Flags {
    fn take(&mut self, flag: &str, words: &mut Words) -> Result<(), Wrong> {
        match flag {
            "--name" => self.name = Some(words.value(flag)?),
            "--by-hand" => self.start(Start::ByHand)?,
            "--every" => {
                let v = words.value(flag)?;
                let every = every(&v).map_or_else(
                    || says(format!("--every takes minutes or hours up to a day, such as 30m or 2h, not `{v}`")),
                    Ok,
                )?;
                self.start(Start::Every(every))?;
            }
            "--daily" => {
                let (hour, minute) = words.time(flag)?;
                self.start(Start::Daily(hour, minute))?;
            }
            "--days" => {
                let v = words.value(flag)?;
                let days = days(&v).map_or_else(
                    || says(format!("--days takes days such as mon,thu, not `{v}`")),
                    Ok,
                )?;
                self.start(Start::Days(days))?;
            }
            "--monthly" => match words.number(flag)? {
                day @ 1..=31 => self.start(Start::Monthly(day))?,
                day => return says(format!("--monthly takes a day from 1 to 31, not {day}")),
            },
            "--at" => self.at = Some(words.value(flag)?),
            "--when" => {
                let v = words.value(flag)?;
                let Some((_, when)) = When::ALL.iter().find(|(name, _)| *name == v) else {
                    let known: Vec<&str> = When::ALL.iter().map(|(name, _)| *name).collect();
                    return says(format!("--when takes {}, not `{v}`", known.join(", ")));
                };
                self.start(Start::When(*when))?;
            }
            "--pr" => self.pull = Some(words.number(flag)?),
            "--branch" => self.branch = Some(words.value(flag)?),
            "--agent" => {
                let named = words.0.as_slice().first().filter(|w| !w.starts_with('-'));
                let agent = match named {
                    Some(id) => match AgentKind::parse(id) {
                        Some(kind) => Some(kind.id().to_string()),
                        None => return says(format!("no agent is called `{id}`")),
                    },
                    None => None,
                };
                if agent.is_some() {
                    words.0.next();
                }
                self.steps.push(Step::Agent {
                    prompt: String::new(),
                    agent,
                    model: None,
                });
            }
            "--prompt" => match self.steps.last_mut() {
                Some(Step::Agent { prompt, .. }) if prompt.is_empty() => {
                    *prompt = words.value(flag)?;
                }
                _ => return says("--prompt goes after the --agent it is for"),
            },
            "--run" => self.steps.push(Step::Run {
                command: words.value(flag)?,
            }),
            "--notice" => self.steps.push(Step::Notify {
                text: words.value(flag)?,
            }),
            "--merge" => self.steps.push(Step::Merge {
                method: "squash".into(),
            }),
            "--in" => self.runs_in = Some(words.value(flag)?),
            "--on" => self.on = Some(words.value(flag)?),
            "--once" => self.once = true,
            "--off" => self.off = true,
            _ => return Err(Wrong::Flag(flag.into())),
        }
        Ok(())
    }

    fn start(&mut self, start: Start) -> Result<(), Wrong> {
        if self.start.replace(start).is_some() {
            return says(
                "it has one trigger: give only one of --by-hand, --every, --daily, --days, --monthly, --when",
            );
        }
        Ok(())
    }

    /// Whether the flags need [`Place::repo`], which takes a while to read.
    pub fn needs_repo(&self) -> bool {
        matches!(self.start, Some(Start::When(_))) || self.pull.is_some() || self.branch.is_some()
    }

    /// The computer it goes on: [`HERE`] or a server's name. None: not given.
    pub fn on(&self) -> Option<&str> {
        self.on.as_deref().map(str::trim)
    }

    /// A new automation from the flags.
    pub fn add(&self, place: &Place, clock: &Clock) -> Result<Automation, String> {
        if self.start.is_none() && self.at.is_none() {
            return Err("say what starts it: --by-hand, --every, --daily, --days, --monthly, --at or --when".into());
        }
        let new = Automation {
            project: place.project.clone(),
            ..Default::default()
        };
        self.over(new, true, place, clock)
    }

    /// `old` with what the flags give changed, and the rest as it was.
    pub fn edit(
        &self,
        old: Automation,
        place: &Place,
        clock: &Clock,
    ) -> Result<Automation, String> {
        self.over(old, false, place, clock)
    }

    fn over(
        &self,
        mut a: Automation,
        new: bool,
        place: &Place,
        clock: &Clock,
    ) -> Result<Automation, String> {
        if let Some(name) = &self.name {
            a.name = name.trim().into();
        }
        if let Some(trigger) = self.trigger(&a.trigger, place, clock)? {
            // An edit of a part, such as its branch, leaves how often as it was.
            if new || std::mem::discriminant(&trigger) != std::mem::discriminant(&a.trigger) {
                a.repeat = trigger.default_repeat();
                // One that is not the usual was the person's choice.
                if a.if_missed == a.trigger.default_if_missed() {
                    a.if_missed = trigger.default_if_missed();
                }
            }
            a.trigger = trigger;
        }
        if self.once {
            a.repeat = Repeat::Once;
        }
        if !self.steps.is_empty() {
            a.steps = self.steps.clone();
        }
        if let Some(on) = &place.on
            && a.place != *on
        {
            let there = matches!(a.runs_in, RunsIn::Environment(_));
            if there && self.runs_in.is_none() {
                return Err(
                    "the environment it runs in is not on that computer: say where it runs there with --in"
                        .into(),
                );
            }
            a.place = on.clone();
        }
        if let Some(place_name) = &self.runs_in {
            a.runs_in = place.runs_in(place_name)?;
        }
        if self.off {
            a.on = false;
        }
        a.validate().map_err(|why| why.describe())?;
        Ok(a)
    }

    /// The trigger the flags make of `old`; None leaves it.
    fn trigger(
        &self,
        old: &Trigger,
        place: &Place,
        clock: &Clock,
    ) -> Result<Option<Trigger>, String> {
        let about_event = self.pull.is_some() || self.branch.is_some();
        let when = match self.start {
            Some(Start::When(when)) => Some(when),
            None if about_event => When::of(old),
            _ => None,
        };
        if let Some(when) = when {
            if self.at.is_some() {
                return Err("--at is for a time, not for --when".into());
            }
            return self.event(when, old, place).map(Some);
        }
        if about_event {
            return Err("--pr and --branch go with --when".into());
        }
        // A schedule's own time, for an edit that gives only its days.
        let old_time = match old {
            Trigger::Schedule(s) => time_of(s),
            _ => None,
        };
        let time = || match &self.at {
            Some(at) => parse_time(at)
                .ok_or_else(|| format!("--at takes a time such as 09:00 here, not `{at}`")),
            None => old_time.ok_or_else(|| "say when with --at, such as --at 09:00".to_string()),
        };
        let schedule = match self.start {
            Some(Start::Days(days)) => {
                let (hour, minute) = time()?;
                Schedule::Days { days, hour, minute }
            }
            Some(Start::Monthly(day)) => {
                let (hour, minute) = time()?;
                Schedule::Monthly { day, hour, minute }
            }
            Some(_) if self.at.is_some() => {
                return Err("--at goes with --days or --monthly, or on its own".into());
            }
            Some(Start::ByHand) => return Ok(Some(Trigger::ByHand)),
            Some(Start::Every(every)) => every,
            Some(Start::Daily(hour, minute)) => Schedule::Daily { hour, minute },
            Some(Start::When(_)) => unreachable!("an event returned above"),
            None => {
                let Some(at) = &self.at else {
                    return Ok(None);
                };
                match (old, parse_time(at)) {
                    // Another time of day for the schedule it has.
                    (Trigger::Schedule(s), Some(time)) if old_time.is_some() => at_time(*s, time),
                    _ => return moment(at, clock).map(|at| Some(Trigger::At { at })),
                }
            }
        };
        Ok(Some(Trigger::Schedule(schedule)))
    }

    fn event(&self, when: When, old: &Trigger, place: &Place) -> Result<Trigger, String> {
        if self.pull.is_some() && !when.takes_pull() {
            return Err(format!(
                "--when {} is not about one pull request: leave out --pr",
                when.name()
            ));
        }
        if self.branch.is_some() && !when.takes_branch() {
            return Err(format!(
                "--when {} is not about a branch: leave out --branch",
                when.name()
            ));
        }
        let repo = || {
            place
                .repo
                .clone()
                .ok_or_else(|| "this project has no GitHub repository".to_string())
        };
        let number = || {
            self.pull
                .or(old.pull().map(|(_, n)| n).filter(|_| self.start.is_none()))
                .ok_or_else(|| {
                    format!(
                        "say which pull request: --when {} --pr <number>",
                        when.name()
                    )
                })
        };
        Ok(match when {
            When::ChecksPass => Trigger::PrChecksPass {
                repo: repo()?,
                number: number()?,
            },
            When::Merged => Trigger::PrMerged {
                repo: repo()?,
                number: number()?,
            },
            When::Opened => Trigger::PrOpened {
                repo: repo()?,
                by_others: true,
            },
            When::ChecksFail => Trigger::ChecksFailOnMine { repo: repo()? },
            When::CiFails => Trigger::CiFailed {
                branch: self
                    .branch
                    .clone()
                    .ok_or("say which branch: --when ci-fails --branch <branch>")?,
                project: place.project.clone(),
            },
            When::BranchMoves => Trigger::BranchMoves {
                repo: repo()?,
                branch: self.branch.clone(),
            },
        })
    }
}

/// The project a command is about.
#[derive(Clone, Debug, Default)]
pub struct Place {
    /// None outside every project, where only notices can be added.
    pub project: Option<PathBuf>,
    /// `owner/name` on GitHub.
    pub repo: Option<String>,
    /// Its environments but the main checkout: folder, name and branch.
    pub environments: Vec<(PathBuf, String, String)>,
    /// The computer `--on` names. The environments are those of this one.
    pub on: Option<super::Place>,
}

impl Place {
    fn runs_in(&self, name: &str) -> Result<RunsIn, String> {
        Ok(match name {
            "main" => RunsIn::Main,
            "new" => RunsIn::NewEachTime,
            "pull" => RunsIn::PullRequest,
            _ => {
                let is = |(path, env, branch): &&(PathBuf, String, String)| {
                    env == name || branch == name || path == Path::new(name)
                };
                let Some((path, ..)) = self.environments.iter().find(is) else {
                    let names = self.environments.iter().map(|(_, name, _)| name.as_str());
                    let known: Vec<&str> =
                        ["main", "new", "pull"].into_iter().chain(names).collect();
                    return Err(format!(
                        "no environment is called `{name}`; --in takes {}",
                        known.join(", ")
                    ));
                };
                RunsIn::Environment(path.clone())
            }
        })
    }
}

/// `30m` or `2h`. Too often is for [`Automation::validate`] to say.
fn every(text: &str) -> Option<Schedule> {
    let text = text.trim();
    if let Some(n) = text.strip_suffix('m') {
        let count = n.trim().parse().ok().filter(|n| (1..=1440).contains(n))?;
        return Some(Schedule::Minutes { count });
    }
    let count = text.strip_suffix('h')?.trim().parse().ok()?;
    (1..=24)
        .contains(&count)
        .then_some(Schedule::Hours { count })
}

/// `mon,thu`, also with whole names.
fn days(text: &str) -> Option<Days> {
    text.split(',').map(day).collect()
}

fn day(name: &str) -> Option<u8> {
    let name = name.trim().to_lowercase();
    let at = schedule::WEEKDAYS.iter().position(|day| {
        let day = day.to_lowercase();
        name == day || name == day[..3]
    });
    at.map(|at| at as u8)
}

/// The time of day a schedule has; none for one that counts minutes or hours.
fn time_of(s: &Schedule) -> Option<(u8, u8)> {
    match *s {
        Schedule::Daily { hour, minute }
        | Schedule::Weekdays { hour, minute }
        | Schedule::Weekly { hour, minute, .. }
        | Schedule::Days { hour, minute, .. }
        | Schedule::Monthly { hour, minute, .. } => Some((hour, minute)),
        Schedule::Manual
        | Schedule::Hourly { .. }
        | Schedule::Minutes { .. }
        | Schedule::Hours { .. } => None,
    }
}

fn at_time(mut s: Schedule, time: (u8, u8)) -> Schedule {
    match &mut s {
        Schedule::Daily { hour, minute }
        | Schedule::Weekdays { hour, minute }
        | Schedule::Weekly { hour, minute, .. }
        | Schedule::Days { hour, minute, .. }
        | Schedule::Monthly { hour, minute, .. } => (*hour, *minute) = time,
        Schedule::Manual
        | Schedule::Hourly { .. }
        | Schedule::Minutes { .. }
        | Schedule::Hours { .. } => {}
    }
    s
}

/// The moment `--at` names: `09:00` (the next one), `tomorrow 09:00`,
/// `mon 09:00` or `2027-01-31 09:00`.
fn moment(text: &str, clock: &Clock) -> Result<u64, String> {
    let bad = || {
        format!(
            "--at takes a moment such as \"09:00\", \"tomorrow 09:00\", \"mon 09:00\" or \
             \"2027-01-31 09:00\", not `{text}`"
        )
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    let (on, time) = match words[..] {
        [time] => (None, time),
        [on, time] => (Some(on.to_lowercase()), time),
        _ => return Err(bad()),
    };
    let (hour, minute) = parse_time(time).ok_or_else(bad)?;
    let now = (clock.to_local)(clock.now).ok_or_else(bad)?;
    let at = |year: i32, month: i32, day: i32| {
        (clock.from_local)(year, month, day, hour.into(), minute.into())
    };
    let in_days = |days: i32| at(now.year, now.month, now.day + days);
    let coming = |days: i32, again: i32| {
        in_days(days)
            .filter(|t| *t > clock.now)
            .or_else(|| in_days(days + again))
    };
    let moment = match on.as_deref() {
        None => coming(0, 1),
        Some("today") => in_days(0),
        Some("tomorrow") => in_days(1),
        Some(on) => match day(on) {
            Some(day) => coming((i32::from(day) - now.wday).rem_euclid(7), 7),
            None => {
                let date: Option<Vec<i32>> = on.split('-').map(|n| n.parse().ok()).collect();
                let Some([year, month, day]) = date.as_deref() else {
                    return Err(bad());
                };
                let (year, month, day) = (*year, *month, *day);
                // The 31st of February would become a day in March.
                at(year, month - 1, day).filter(|t| {
                    (clock.to_local)(*t)
                        .is_some_and(|l| (l.year, l.month + 1, l.day) == (year, month, day))
                })
            }
        },
    };
    let moment = moment.ok_or_else(bad)?;
    if moment <= clock.now {
        return Err(format!("{text} has passed already"));
    }
    Ok(moment)
}

#[cfg(test)]
mod tests {
    use super::super::{IfMissed, Place as On};
    use super::*;
    use crate::platform::{LocalTime, civil_from_days, days_from_civil};

    fn utc_to_local(unix: u64) -> Option<LocalTime> {
        let days = unix as i64 / 86_400;
        let secs = unix as i64 % 86_400;
        let (year, month, day) = civil_from_days(days);
        Some(LocalTime {
            year: year as i32,
            month: month as i32 - 1,
            day: day as i32,
            hour: (secs / 3600) as i32,
            minute: (secs % 3600 / 60) as i32,
            wday: (days + 4).rem_euclid(7) as i32,
        })
    }

    fn utc_from_local(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> Option<u64> {
        let days = days_from_civil(y.into(), (mo + 1).into(), 1) + i64::from(d) - 1;
        u64::try_from(days * 86_400 + i64::from(h * 3600 + mi * 60)).ok()
    }

    fn utc(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> u64 {
        utc_from_local(y, mo - 1, d, h, mi).unwrap()
    }

    /// Thursday 15 January 2026, 10:00.
    fn clock() -> Clock {
        Clock {
            now: utc(2026, 1, 15, 10, 0),
            to_local: utc_to_local,
            from_local: utc_from_local,
        }
    }

    fn place() -> Place {
        Place {
            project: Some("/code/arakun".into()),
            repo: Some("ArakunAI/arakun".into()),
            environments: vec![(
                "/envs/teal".into(),
                "teal-compass".into(),
                "feat/search".into(),
            )],
            on: None,
        }
    }

    /// The words of a command line, `|` standing in for a space in a value.
    fn words(line: &str) -> Vec<String> {
        line.split_whitespace()
            .map(|w| w.replace('|', " "))
            .collect()
    }

    fn flags(line: &str) -> Flags {
        match parse(&words(&format!("add {line}"))) {
            Ok(Cmd::Add { flags, .. }) => flags,
            other => panic!("{line}: {other:?}"),
        }
    }

    /// An automation added with the trigger flags in `line` and one command.
    fn added(line: &str) -> Result<Automation, String> {
        flags(&format!("--name Tests --run make|test {line}")).add(&place(), &clock())
    }

    fn trigger(line: &str) -> Trigger {
        added(line)
            .unwrap_or_else(|e| panic!("{line}: {e}"))
            .trigger
    }

    fn wrong(line: &str) -> String {
        match parse(&words(line)) {
            Err(Wrong::Says(why)) => why,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn each_way_to_start_is_read() {
        let schedule = |line: &str| match trigger(line) {
            Trigger::Schedule(s) => s,
            other => panic!("{line}: {other:?}"),
        };
        let (hour, minute) = (9, 0);
        assert_eq!(trigger("--by-hand"), Trigger::ByHand);
        assert_eq!(schedule("--every 30m"), Schedule::Minutes { count: 30 });
        assert_eq!(schedule("--every 2h"), Schedule::Hours { count: 2 });
        assert_eq!(schedule("--daily 09:00"), Schedule::Daily { hour, minute });
        let days = [1, 4].into_iter().collect();
        for line in ["--days mon,thu --at 09:00", "--at 09:00 --days Monday,THU"] {
            assert_eq!(schedule(line), Schedule::Days { days, hour, minute });
        }
        let day = 1;
        assert_eq!(
            schedule("--monthly 1 --at 09:00"),
            Schedule::Monthly { day, hour, minute }
        );
    }

    #[test]
    fn each_event_is_read() {
        let repo = || "ArakunAI/arakun".to_string();
        let project = place().project;
        for (line, want) in [
            (
                "--when checks-pass --pr 12",
                Trigger::PrChecksPass {
                    repo: repo(),
                    number: 12,
                },
            ),
            (
                "--when merged --pr #12",
                Trigger::PrMerged {
                    repo: repo(),
                    number: 12,
                },
            ),
            (
                "--when opened",
                Trigger::PrOpened {
                    repo: repo(),
                    by_others: true,
                },
            ),
            (
                "--when checks-fail",
                Trigger::ChecksFailOnMine { repo: repo() },
            ),
            (
                "--when ci-fails --branch main",
                Trigger::CiFailed {
                    branch: "main".into(),
                    project,
                },
            ),
            (
                "--when branch-moves",
                Trigger::BranchMoves {
                    repo: repo(),
                    branch: None,
                },
            ),
            (
                "--when branch-moves --branch next",
                Trigger::BranchMoves {
                    repo: repo(),
                    branch: Some("next".into()),
                },
            ),
        ] {
            assert_eq!(trigger(line), want, "{line}");
        }
    }

    #[test]
    fn a_moment_is_the_next_one_it_names() {
        for (at, want) in [
            ("11:00", utc(2026, 1, 15, 11, 0)),
            ("09:00", utc(2026, 1, 16, 9, 0)),
            ("tomorrow|09:00", utc(2026, 1, 16, 9, 0)),
            ("thu|09:00", utc(2026, 1, 22, 9, 0)),
            ("thu|11:00", utc(2026, 1, 15, 11, 0)),
            ("monday|09:00", utc(2026, 1, 19, 9, 0)),
            ("2027-01-31|09:00", utc(2027, 1, 31, 9, 0)),
        ] {
            let a = added(&format!("--at {at}")).unwrap();
            assert_eq!(a.trigger, Trigger::At { at: want }, "{at}");
            assert_eq!(a.repeat, Repeat::Once);
        }
        assert!(added("--at today|09:00").unwrap_err().contains("passed"));
        assert!(
            added("--at 2025-01-31|09:00")
                .unwrap_err()
                .contains("passed")
        );
        for at in ["soon", "2027-02-31|09:00", "2027-x-1-31|09:00", "a|b|c"] {
            let why = added(&format!("--at {at}")).unwrap_err();
            assert!(why.contains("--at takes a moment"), "{at}: {why}");
        }
    }

    #[test]
    fn a_moment_that_was_missed_still_comes() {
        let missed = |line: &str| added(line).unwrap().if_missed;
        assert_eq!(missed("--at 11:00"), IfMissed::RunOnce);
        assert_eq!(missed("--daily 09:00"), IfMissed::Skip);
        // On a server too: it can be off at that moment as well.
        let there = Place {
            on: Some(On::Server("a1".into())),
            ..place()
        };
        let line = flags("--name Ring --notice Hi --at 11:00 --on build-box");
        let ring = line.add(&there, &clock()).unwrap();
        assert_eq!(ring.place, On::Server("a1".into()));
        assert_eq!(ring.if_missed, IfMissed::RunOnce);
        // An edit that makes it a moment, or a schedule again, changes this
        // too, but not a choice of the person's.
        let daily = added("--daily 09:00").unwrap();
        let once = edited(&daily, "--at mon|11:00").unwrap();
        assert_eq!(once.if_missed, IfMissed::RunOnce);
        let again = edited(&once, "--daily 09:00").unwrap();
        assert_eq!(again.if_missed, IfMissed::Skip);
        let mut chosen = once;
        chosen.if_missed = IfMissed::Skip;
        let later = edited(&chosen, "--at 12:00").unwrap();
        assert_eq!(later.if_missed, IfMissed::Skip);
        let mut chosen = daily;
        chosen.if_missed = IfMissed::RunOnce;
        let other = edited(&chosen, "--by-hand").unwrap();
        assert_eq!(other.if_missed, IfMissed::RunOnce);
    }

    #[test]
    fn steps_run_in_the_order_given() {
        let a = flags(
            "--name Fix --when checks-pass --pr 3 --agent claude --prompt Fix|it. --run make|check \
             --agent --prompt Again. --notice Done. --merge",
        )
        .add(&place(), &clock())
        .unwrap();
        let agent = |prompt: &str, agent: Option<&str>| Step::Agent {
            prompt: prompt.into(),
            agent: agent.map(Into::into),
            model: None,
        };
        assert_eq!(
            a.steps,
            [
                agent("Fix it.", Some("claude")),
                Step::Run {
                    command: "make check".into()
                },
                agent("Again.", None),
                Step::Notify {
                    text: "Done.".into()
                },
                Step::Merge {
                    method: "squash".into()
                },
            ]
        );
        assert_eq!(a.project, place().project);
        assert!(a.on);
    }

    #[test]
    fn where_it_runs_is_a_word_or_an_environment() {
        let runs_in = |line: &str| added(line).map(|a| a.runs_in);
        assert_eq!(runs_in("--by-hand"), Ok(RunsIn::Main));
        assert_eq!(runs_in("--by-hand --in new"), Ok(RunsIn::NewEachTime));
        assert_eq!(runs_in("--when opened --in pull"), Ok(RunsIn::PullRequest));
        for name in ["teal-compass", "feat/search", "/envs/teal"] {
            let env = runs_in(&format!("--by-hand --in {name}"));
            assert_eq!(env, Ok(RunsIn::Environment("/envs/teal".into())), "{name}");
        }
        let why = runs_in("--by-hand --in nope").unwrap_err();
        assert!(why.contains("main, new, pull, teal-compass"), "{why}");
    }

    #[test]
    fn once_and_off_are_read() {
        let a = added("--when ci-fails --branch main --once --off").unwrap();
        assert_eq!((a.repeat, a.on), (Repeat::Once, false));
        let again = added("--when ci-fails --branch main").unwrap();
        assert_eq!(again.repeat, Repeat::EveryTime);
        assert!(added("--daily 09:00 --once").is_err(), "a schedule repeats");
    }

    #[test]
    fn what_cannot_be_saved_says_why() {
        let no_name = flags("--by-hand --run make").add(&place(), &clock());
        assert_eq!(no_name, Err(super::super::Invalid::NoName.describe()));
        let no_steps = flags("--name A --by-hand").add(&place(), &clock());
        assert_eq!(no_steps, Err(super::super::Invalid::NoSteps.describe()));
        let no_prompt = flags("--name A --by-hand --agent").add(&place(), &clock());
        assert_eq!(
            no_prompt,
            Err(super::super::Invalid::EmptyStep(0).describe())
        );
        for (line, part) in [
            ("--every 1m", "minutes"),
            ("", "say what starts it"),
            ("--when merged", "--pr <number>"),
            ("--when ci-fails", "--branch <branch>"),
            ("--when opened --pr 3", "leave out --pr"),
            ("--when merged --pr 3 --branch a", "leave out --branch"),
            ("--when opened --at 09:00", "not for --when"),
            ("--daily 09:00 --pr 3", "go with --when"),
            ("--daily 09:00 --at 10:00", "--at goes with"),
            ("--days mon", "--at 09:00"),
            ("--days mon --at noon", "`noon`"),
        ] {
            let why = added(line).unwrap_err();
            assert!(why.contains(part), "{line}: {why}");
        }
        let nowhere = Place::default();
        let run = flags("--name A --by-hand --run make").add(&nowhere, &clock());
        assert_eq!(run, Err(super::super::Invalid::NoProject.describe()));
        let event = flags("--name A --when opened --notice Hi").add(&nowhere, &clock());
        assert!(event.unwrap_err().contains("no GitHub repository"));
        let notice = flags("--name A --by-hand --notice Hi").add(&nowhere, &clock());
        assert_eq!(notice.unwrap().project, None);
    }

    fn edited(old: &Automation, line: &str) -> Result<Automation, String> {
        match parse(&words(&format!("edit 7 {line}"))) {
            Ok(Cmd::Edit { which, flags }) if which == "7" => {
                flags.edit(old.clone(), &place(), &clock())
            }
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn an_edit_changes_only_what_is_given() {
        let mut old = added("--days mon,thu --at 09:00 --in new").unwrap();
        old.id = 7;
        let with = |change: fn(&mut Automation)| {
            let mut a = old.clone();
            change(&mut a);
            Ok(a)
        };
        assert_eq!(edited(&old, "--name New"), with(|a| a.name = "New".into()));
        assert_eq!(edited(&old, "--off"), with(|a| a.on = false));
        let days = |days: &[u8], hour| {
            Trigger::Schedule(Schedule::Days {
                days: days.iter().copied().collect(),
                hour,
                minute: 0,
            })
        };
        assert_eq!(
            edited(&old, "--at 10:00").unwrap().trigger,
            days(&[1, 4], 10)
        );
        assert_eq!(edited(&old, "--days fri").unwrap().trigger, days(&[5], 9));
        let steps = edited(&old, "--notice Hi").unwrap().steps;
        assert_eq!(steps, [Step::Notify { text: "Hi".into() }]);
        assert_eq!(edited(&old, "--in main").unwrap().runs_in, RunsIn::Main);
    }

    #[test]
    fn an_edit_of_an_event_keeps_its_other_part() {
        let old = added("--when merged --pr 3").unwrap();
        let new = edited(&old, "--pr 4").unwrap();
        assert_eq!(new.trigger.pull().map(|(_, n)| n), Some(4));
        assert!(edited(&old, "--when merged").is_err(), "a trigger is whole");
        assert!(edited(&old, "--branch a").is_err());
        // A repeat the new trigger can't have goes with the old one.
        let daily = edited(&old, "--daily 09:00").unwrap();
        assert_eq!(daily.repeat, Repeat::EveryTime);
        let fails = added("--when ci-fails --branch a --once").unwrap();
        assert_eq!(edited(&fails, "--branch b").unwrap().repeat, Repeat::Once);
    }

    #[test]
    fn a_name_needs_no_quotes() {
        let show = |line: &str| parse(&words(line));
        let morning = |json| {
            Ok(Cmd::Show {
                which: "Morning brief".into(),
                json,
            })
        };
        assert_eq!(show("show Morning brief"), morning(false));
        assert_eq!(show("show Morning|brief --json"), morning(true));
        assert_eq!(
            show("history 7 -n 3"),
            Ok(Cmd::History {
                which: "7".into(),
                count: 3,
                json: false
            })
        );
        let run = |pull, wait| {
            Ok(Cmd::Run {
                which: "Look over".into(),
                pull,
                wait,
            })
        };
        assert_eq!(show("run Look over --wait"), run(None, true));
        assert_eq!(show("run Look over --pr 12"), run(Some(12), false));
        assert_eq!(show("run Look|over --wait --pr #12"), run(Some(12), true));
        assert_eq!(
            show("off Tests"),
            Ok(Cmd::Switch {
                which: "Tests".into(),
                on: false
            })
        );
        assert_eq!(show("run-state 12"), Ok(Cmd::RunState(12)));
    }

    #[test]
    fn a_run_is_about_the_pull_request_its_trigger_can_have() {
        let about = |line: &str, pull| run_about(&trigger(line), pull);
        for line in ["--when opened", "--when checks-fail"] {
            assert_eq!(about(line, Some(12)), Ok(()), "{line}");
            let why = about(line, None).unwrap_err();
            assert!(why.contains("--pr <number>"), "{line}: {why}");
        }
        for line in ["--when merged --pr 3", "--when checks-pass --pr 3"] {
            assert_eq!(about(line, None), Ok(()), "{line}");
            assert_eq!(about(line, Some(3)), Ok(()), "{line}");
            // Running it on #3 anyway would look as if it ran on #12.
            let why = about(line, Some(12)).unwrap_err();
            assert!(why.contains("#3"), "{line}: {why}");
        }
        for line in [
            "--by-hand",
            "--daily 09:00",
            "--when branch-moves",
            "--when ci-fails --branch main",
        ] {
            assert_eq!(about(line, None), Ok(()), "{line}");
            let why = about(line, Some(12)).unwrap_err();
            assert!(why.contains("leave out --pr"), "{line}: {why}");
        }
    }

    #[test]
    fn mistakes_are_told_before_anything_runs() {
        for line in [
            "show",
            "add Tests",
            "list all",
            "remove",
            "nope",
            "run-state x",
        ] {
            assert_eq!(parse(&words(line)), Err(Wrong::Usage), "{line}");
        }
        assert_eq!(parse(&[]), Err(Wrong::Usage));
        assert_eq!(parse(&words("add --help")), Err(Wrong::Help));
        assert_eq!(
            parse(&words("list --wait")),
            Err(Wrong::Flag("--wait".into()))
        );
        assert_eq!(
            parse(&words("add --name A --nope")),
            Err(Wrong::Flag("--nope".into()))
        );
        assert!(wrong("add --name --by-hand").contains("--name needs a value"));
        assert!(wrong("add --by-hand --daily 09:00").contains("one trigger"));
        assert!(wrong("add --every soon").contains("30m or 2h"));
        assert!(wrong("add --every 25h").contains("up to a day"));
        assert!(wrong("add --days mon,x").contains("mon,thu"));
        assert!(wrong("add --monthly 32 --at 09:00").contains("1 to 31"));
        assert!(wrong("add --when never").contains("checks-pass, merged"));
        assert!(wrong("add --prompt Hi").contains("after the --agent"));
        assert!(wrong("add --agent nobody --prompt Hi").contains("`nobody`"));
        assert!(wrong("edit 7").contains("what to change"));
        assert!(wrong("history 7 -n few").contains("a number"));
        assert!(wrong("run 7 --pr").contains("--pr needs a value"));
        assert!(wrong("run 7 --pr x").contains("a number"));
    }

    #[test]
    fn an_event_goes_by_its_name_in_a_step() {
        use super::super::EventKind;
        for (name, when) in When::ALL {
            assert_eq!(when.name(), name);
        }
        assert_eq!(EventKind::ChecksPass.name(), When::ChecksPass.name());
        assert_eq!(EventKind::BranchMoves.name(), When::BranchMoves.name());
    }

    #[test]
    fn one_goes_on_a_server_or_back() {
        assert_eq!(flags("--on build-box").on(), Some("build-box"));
        assert_eq!(flags("--daily 09:00").on(), None);
        assert!(wrong("add --on --daily 09:00").contains("--on needs a value"));
        let server = On::Server("s1".into());
        let there = Place {
            on: Some(server.clone()),
            ..place()
        };
        let new = |line: &str| {
            let flags = flags(&format!(
                "--name Tests --run make|test --on build-box {line}"
            ));
            flags.add(&there, &clock())
        };
        let a = new("--daily 09:00").unwrap();
        assert_eq!(a.place, server);
        // What a server can't do is said as the editor says it.
        let why = new("--when ci-fails --branch main").unwrap_err();
        assert_eq!(why, crate::automation::Invalid::ServerWatchesCi.describe());

        // An edit moves it, and an environment does not come along.
        let mut old = added("--daily 09:00").unwrap();
        let moved = flags("--on build-box").edit(old.clone(), &there, &clock());
        assert_eq!(moved.unwrap().place, server);
        old.runs_in = RunsIn::Environment("/code/arakun-2".into());
        let why = flags("--on build-box").edit(old.clone(), &there, &clock());
        assert!(why.unwrap_err().contains("--in"));
        let moved = flags("--on build-box --in new").edit(old, &there, &clock());
        assert_eq!(moved.unwrap().runs_in, RunsIn::NewEachTime);
        // Any other edit leaves it where it is.
        let kept = flags("--off").edit(a, &place(), &clock()).unwrap();
        assert_eq!(kept.place, server);
    }
}
