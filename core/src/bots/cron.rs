//! A bot's schedule as a cron line, the one form every schedule is kept in:
//! "every weekday at 09:00" is `0 9 * * 1-5`. Times are this computer's local
//! time, as in [`crate::schedule`].

use serde::{Deserialize, Serialize};

use crate::platform::{from_local, local_time};
use crate::schedule::Schedule;

/// How far ahead the next run is looked for: past two leap days, even across
/// a century year that has none.
const HORIZON_DAYS: i32 = 366 * 9;

/// Five fields: minute, hour, day of the month, month, day of the week. Each
/// is a set of bits, bit `n` for the value `n`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Cron {
    text: String,
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    /// Sunday is 0.
    weekdays: u64,
    /// With both days given, either one matches, as cron has always done.
    either_day: bool,
}

impl From<Cron> for String {
    fn from(c: Cron) -> String {
        c.text
    }
}

impl TryFrom<String> for Cron {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Cron::parse(&s)
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

impl Cron {
    /// Reads `30 9 * * mon-fri`, or `@hourly`, `@daily`, `@weekly`, `@monthly`.
    pub fn parse(text: &str) -> Result<Cron, String> {
        let text = text.trim().to_lowercase();
        let line = match text.as_str() {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            other => other,
        };
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err(format!(
                "\"{text}\" is not a cron line: it has five fields (minute hour day month weekday)"
            ));
        };
        let mut weekdays = field(weekday, 0, 7, &DAYS, 0)?;
        // 7 is Sunday too.
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays | 1) & !(1 << 7);
        }
        let cron = Cron {
            text: fields.join(" "),
            minutes: field(minute, 0, 59, &[], 0)?,
            hours: field(hour, 0, 23, &[], 0)?,
            days: field(day, 1, 31, &[], 0)?,
            months: field(month, 1, 12, &MONTHS, 1)?,
            weekdays,
            either_day: !day.starts_with('*') && !weekday.starts_with('*'),
        };
        if !cron.has_a_day() {
            return Err(format!("\"{text}\" never comes: no month has that day"));
        }
        Ok(cron)
    }

    /// The cron line of one of the usual schedules; None when it runs only by
    /// hand, and for the ones a bot is not offered.
    pub fn from_schedule(s: Schedule) -> Option<Cron> {
        let line = match s {
            Schedule::Manual => return None,
            Schedule::Hourly { minute } => format!("{minute} * * * *"),
            Schedule::Daily { hour, minute } => format!("{minute} {hour} * * *"),
            Schedule::Weekdays { hour, minute } => format!("{minute} {hour} * * 1-5"),
            Schedule::Weekly { day, hour, minute } => format!("{minute} {hour} * * {day}"),
            Schedule::Minutes { .. }
            | Schedule::Hours { .. }
            | Schedule::Days { .. }
            | Schedule::Monthly { .. } => return None,
        };
        Cron::parse(&line).ok()
    }

    /// The usual schedule this line is, if it is one.
    pub fn schedule(&self) -> Option<Schedule> {
        const ALL_HOURS: u64 = (1 << 24) - 1;
        const ALL_DAYS: u64 = ((1 << 31) - 1) << 1;
        const ALL_MONTHS: u64 = ((1 << 12) - 1) << 1;
        if self.minutes.count_ones() != 1 || self.days != ALL_DAYS || self.months != ALL_MONTHS {
            return None;
        }
        let minute = self.minutes.trailing_zeros() as u8;
        if self.hours == ALL_HOURS {
            return (self.weekdays == 0x7f).then_some(Schedule::Hourly { minute });
        }
        if self.hours.count_ones() != 1 {
            return None;
        }
        let hour = self.hours.trailing_zeros() as u8;
        match self.weekdays {
            0x7f => Some(Schedule::Daily { hour, minute }),
            0b011_1110 => Some(Schedule::Weekdays { hour, minute }),
            d if d.count_ones() == 1 => Some(Schedule::Weekly {
                day: d.trailing_zeros() as u8,
                hour,
                minute,
            }),
            _ => None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// "Weekdays at 09:00", or the line itself when it is none of the usual
    /// ones.
    pub fn describe(&self) -> String {
        self.schedule()
            .map_or_else(|| self.text.clone(), |s| s.describe())
    }

    /// The first time strictly after `after` (unix seconds).
    pub fn next_after(&self, after: u64) -> Option<u64> {
        let now = local_time(after)?;
        (0..HORIZON_DAYS).find_map(|d| {
            // Noon exists on every day, whatever the clocks do at night.
            let noon = local_time(from_local(now.year, now.month, now.day + d, 12, 0)?)?;
            if !self.on_day(noon.month + 1, noon.day, noon.wday) {
                return None;
            }
            let from = if d == 0 { now.hour } else { 0 };
            bits(self.hours)
                .filter(|h| *h >= from)
                .flat_map(|h| bits(self.minutes).map(move |m| (h, m)))
                .filter_map(|(h, m)| from_local(noon.year, noon.month, noon.day, h, m))
                .find(|at| *at > after)
        })
    }

    fn on_day(&self, month: i32, day: i32, weekday: i32) -> bool {
        let in_month = self.months & (1 << month) != 0;
        let day = self.days & (1 << day) != 0;
        let weekday = self.weekdays & (1 << weekday) != 0;
        in_month
            && if self.either_day {
                day || weekday
            } else {
                day && weekday
            }
    }

    /// Whether any year has a day it runs on: `0 0 31 2 *` has none.
    fn has_a_day(&self) -> bool {
        const LONGEST: [i32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        self.either_day
            || bits(self.months).any(|m| bits(self.days).any(|d| d <= LONGEST[m as usize - 1]))
    }
}

fn bits(set: u64) -> impl Iterator<Item = i32> {
    (0..64).filter(move |n| set & (1u64 << n) != 0)
}

/// One field: `*`, `5`, `1-5`, `*/15`, `10-40/10`, `mon`, or a list of them.
/// `names` stand for the numbers from `first`.
fn field(text: &str, min: u32, max: u32, names: &[&str], first: u32) -> Result<u64, String> {
    let bad = || format!("\"{text}\" is not right in a cron line: it takes {min} to {max}");
    let value = |s: &str| -> Result<u32, String> {
        let n = match names.iter().position(|n| *n == s) {
            Some(i) => i as u32 + first,
            None => s.parse().map_err(|_| bad())?,
        };
        (min..=max).contains(&n).then_some(n).ok_or_else(bad)
    };
    let mut set = 0;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().map_err(|_| bad())?),
            None => (part, 1),
        };
        if step == 0 {
            return Err(bad());
        }
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (min, max),
            Some((a, b)) => (value(a)?, value(b)?),
            // `5/10` is from 5 on.
            None if part.contains('/') => (value(range)?, max),
            None => (value(range)?, value(range)?),
        };
        if from > to {
            return Err(bad());
        }
        for n in (from..=to).step_by(step as usize) {
            set |= 1 << n;
        }
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, month: i32, d: i32, h: i32, m: i32) -> u64 {
        from_local(y, month - 1, d, h, m).unwrap()
    }

    fn next(line: &str, after: u64) -> u64 {
        Cron::parse(line).unwrap().next_after(after).unwrap()
    }

    #[test]
    fn each_field_narrows_the_next_run() {
        // 2026-12-23 is a Wednesday.
        let now = at(2026, 12, 23, 10, 7);
        assert_eq!(next("*/15 * * * *", now), at(2026, 12, 23, 10, 15));
        assert_eq!(next("0 9 * * *", now), at(2026, 12, 24, 9, 0));
        assert_eq!(next("30 18 * * *", now), at(2026, 12, 23, 18, 30));
        assert_eq!(next("0 9 * * mon", now), at(2026, 12, 28, 9, 0));
        assert_eq!(next("0 9-17/4 * * 1-5", now), at(2026, 12, 23, 13, 0));
        assert_eq!(next("0 0 1 mar *", now), at(2027, 3, 1, 0, 0));
        assert_eq!(next("0 8 29 2 *", now), at(2028, 2, 29, 8, 0));
    }

    #[test]
    fn the_time_itself_is_not_after_it() {
        let nine = at(2026, 12, 23, 9, 0);
        assert_eq!(next("0 9 * * *", nine), at(2026, 12, 24, 9, 0));
        assert_eq!(next("0 9 * * *", nine - 1), nine);
    }

    #[test]
    fn both_days_given_means_either() {
        let now = at(2026, 12, 23, 10, 0);
        // The 1st, or any Friday: Friday the 25th comes first.
        assert_eq!(next("0 9 1 * 5", now), at(2026, 12, 25, 9, 0));
        // A step from `*` still counts as every day.
        assert_eq!(next("0 9 * * 5", now), at(2026, 12, 25, 9, 0));
    }

    #[test]
    fn sunday_is_0_and_7() {
        let now = at(2026, 12, 23, 10, 0);
        assert_eq!(next("0 9 * * 7", now), next("0 9 * * 0", now));
        assert_eq!(next("0 9 * * 5-7", now), at(2026, 12, 25, 9, 0));
    }

    #[test]
    fn wrong_lines_say_what_is_wrong() {
        for line in [
            "",
            "* * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "*/0 * * * *",
            "5-1 * * * *",
            "* * * * someday",
            "0 0 31 2 *",
            "0 0 30 feb *",
            "@sometimes",
        ] {
            assert!(Cron::parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn the_usual_schedules_go_to_cron_and_back() {
        for s in [
            Schedule::Hourly { minute: 15 },
            Schedule::Daily {
                hour: 9,
                minute: 30,
            },
            Schedule::Weekdays { hour: 8, minute: 0 },
            Schedule::Weekly {
                day: 0,
                hour: 18,
                minute: 45,
            },
        ] {
            assert_eq!(Cron::from_schedule(s).unwrap().schedule(), Some(s));
        }
        assert!(Cron::from_schedule(Schedule::Manual).is_none());
        assert_eq!(Cron::parse("*/5 * * * *").unwrap().schedule(), None);
        assert_eq!(Cron::parse("0 9 1 * *").unwrap().schedule(), None);
    }

    #[test]
    fn it_is_saved_as_its_line() {
        let c = Cron::parse("0  9 * * MON").unwrap();
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(json, "\"0 9 * * mon\"");
        assert_eq!(serde_json::from_str::<Cron>(&json).unwrap(), c);
        assert!(serde_json::from_str::<Cron>("\"nope\"").is_err());
    }

    #[test]
    fn a_year_of_runs_moves_forward_once_a_day() {
        // Whatever zone this runs in, its clock changes are in here.
        let mut t = at(2026, 1, 1, 0, 0);
        for _ in 0..365 {
            let n = next("30 2 * * *", t);
            assert!(n > t && n - t <= 27 * 3600, "{t} -> {n}");
            t = n;
        }
    }
}
