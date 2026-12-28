//! When automations run: every so many minutes or hours, hourly, daily, on
//! chosen days of the week or on a day of the month, in local time. Local time
//! comes from the system, which knows the user's zone and daylight saving.
//!
//! A time that a clock change skips runs at the next valid minute, and one it
//! repeats runs once. Schedules that count minutes or hours keep their pace
//! instead: every five minutes goes on through the hour that comes twice.

use serde::{Deserialize, Serialize};

use crate::platform::{civil_from_days, days_from_civil};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "lowercase")]
pub enum Schedule {
    /// Only when run by hand.
    #[default]
    Manual,
    Hourly {
        minute: u8,
    },
    Daily {
        hour: u8,
        minute: u8,
    },
    /// Monday to Friday.
    Weekdays {
        hour: u8,
        minute: u8,
    },
    /// `day` 0 is Sunday.
    Weekly {
        day: u8,
        hour: u8,
        minute: u8,
    },
    /// Every `count` minutes, counted from midnight where that divides the
    /// day. Fewer than [`LEAST_MINUTES`] can't be saved, and never runs.
    Minutes {
        count: u16,
    },
    /// Every `count` hours, on the hour.
    Hours {
        count: u8,
    },
    /// On the chosen days of the week.
    Days {
        days: Days,
        hour: u8,
        minute: u8,
    },
    /// On a day of the month, 1 to 31; the last day of a month without it.
    Monthly {
        day: u8,
        hour: u8,
        minute: u8,
    },
}

/// The shortest time between two runs of [`Schedule::Minutes`].
pub const LEAST_MINUTES: u16 = 5;

/// Days of the week, chosen in any combination. A day is its number, 0 for
/// Sunday, as in [`Schedule::Weekly`]; it is saved by name: `["mon","thu"]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<DayName>", into = "Vec<DayName>")]
pub struct Days(u8);

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DayName {
    Sun,
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
}

impl Days {
    pub const MONDAY_TO_FRIDAY: Self = Self(0b011_1110);
    pub const ALL: Self = Self(0b111_1111);

    pub fn contains(self, day: u8) -> bool {
        self.0 & (1 << (day % 7)) != 0
    }

    /// The same days with `day` chosen or not.
    pub fn with(self, day: u8, chosen: bool) -> Self {
        let bit = 1 << (day % 7);
        Self(if chosen { self.0 | bit } else { self.0 & !bit })
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The chosen days, Monday first.
    pub fn iter(self) -> impl Iterator<Item = u8> {
        (1..=7).map(|d| d % 7).filter(move |&d| self.contains(d))
    }
}

impl FromIterator<u8> for Days {
    fn from_iter<I: IntoIterator<Item = u8>>(days: I) -> Self {
        days.into_iter()
            .fold(Self::default(), |all, day| all.with(day, true))
    }
}

impl From<Vec<DayName>> for Days {
    fn from(names: Vec<DayName>) -> Self {
        names.into_iter().map(|n| n as u8).collect()
    }
}

impl From<Days> for Vec<DayName> {
    fn from(days: Days) -> Self {
        use DayName::*;
        let names = [Sun, Mon, Tue, Wed, Thu, Fri, Sat];
        days.iter().map(|d| names[d as usize]).collect()
    }
}

pub const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

impl Schedule {
    /// "Weekdays at 09:00", for lists.
    pub fn describe(&self) -> String {
        match *self {
            Self::Manual => crate::t!("automations-schedule-manual").to_string(),
            Self::Hourly { minute } => crate::t!(
                "automations-schedule-hourly",
                minute = format!("{minute:02}")
            )
            .to_string(),
            Self::Daily { hour, minute } => crate::t!(
                "automations-schedule-daily",
                time = format!("{hour:02}:{minute:02}")
            )
            .to_string(),
            Self::Weekdays { hour, minute } => crate::t!(
                "automations-schedule-weekdays",
                time = format!("{hour:02}:{minute:02}")
            )
            .to_string(),
            Self::Weekly { day, hour, minute } => crate::t!(
                "automations-schedule-weekly",
                day = WEEKDAYS[day as usize % 7].to_ascii_lowercase(),
                time = format!("{hour:02}:{minute:02}")
            )
            .to_string(),
            Self::Minutes { count } => {
                crate::t!("automations-schedule-minutes", count = count).to_string()
            }
            Self::Hours { count } => {
                crate::t!("automations-schedule-hours", count = count.max(1)).to_string()
            }
            Self::Days { days, hour, minute } => {
                let chosen: Vec<u8> = days.iter().collect();
                match chosen[..] {
                    [] => Self::Manual.describe(),
                    [day] => Self::Weekly { day, hour, minute }.describe(),
                    _ if days == Days::ALL => Self::Daily { hour, minute }.describe(),
                    _ if days == Days::MONDAY_TO_FRIDAY => {
                        Self::Weekdays { hour, minute }.describe()
                    }
                    _ => {
                        let names: Vec<String> = chosen.into_iter().map(short_day).collect();
                        crate::t!(
                            "automations-schedule-days",
                            days = names.join(", "),
                            time = format!("{hour:02}:{minute:02}")
                        )
                        .to_string()
                    }
                }
            }
            Self::Monthly { day, hour, minute } => crate::t!(
                "automations-schedule-monthly",
                day = day.clamp(1, 31),
                time = format!("{hour:02}:{minute:02}")
            )
            .to_string(),
        }
    }

    /// The first scheduled time strictly after `after` (unix seconds).
    pub fn next_after(&self, after: u64) -> Option<u64> {
        self.next_in(after, Zone(&local))
    }

    fn next_in(&self, after: u64, zone: Zone) -> Option<u64> {
        let after = i64::try_from(after).ok()?;
        let at = match *self {
            Self::Manual => None,
            // `validate` does not see a file changed by hand: such a count
            // must not start agents every minute, nor run at another pace
            // than it says.
            Self::Minutes { count } if count < LEAST_MINUTES => None,
            Self::Minutes { count } => zone.every(after, count.into(), 0),
            Self::Hours { count } => zone.every(after, i64::from(count.max(1)) * 60, 0),
            Self::Hourly { minute } => zone.every(after, 60, minute.min(59).into()),
            Self::Daily { hour, minute } => zone.on_days(after, Days::ALL, hour, minute),
            Self::Weekdays { hour, minute } => {
                zone.on_days(after, Days::MONDAY_TO_FRIDAY, hour, minute)
            }
            Self::Weekly { day, hour, minute } => {
                zone.on_days(after, Days::from_iter([day]), hour, minute)
            }
            Self::Days { days, hour, minute } => zone.on_days(after, days, hour, minute),
            Self::Monthly { day, hour, minute } => zone.monthly(after, day, hour, minute),
        };
        u64::try_from(at?).ok()
    }
}

/// `Mon`, for a list of days.
fn short_day(day: u8) -> String {
    let name = WEEKDAYS[day as usize % 7].to_ascii_lowercase();
    crate::t!("automations-schedule-day", day = name).to_string()
}

const DAY_MINUTES: i64 = 1440;
const DAY_SECS: i64 = 86_400;

/// A clock: unix seconds to the local time it shows. A reading is that time
/// in minutes since 1 January 1970, so a clock change shows as a jump.
struct Zone<'a>(&'a dyn Fn(u64) -> Option<Local>);

impl Zone<'_> {
    fn reading(&self, unix: i64) -> Option<i64> {
        // Nothing runs before 1970, but a time just after it looks back a day.
        let from = unix.max(0);
        let l = (self.0)(from as u64)?;
        let days = days_from_civil(l.year.into(), i64::from(l.month) + 1, l.day.into());
        let minutes = days * DAY_MINUTES + i64::from(l.hour) * 60 + i64::from(l.minute);
        Some(minutes + (unix - from).div_euclid(60))
    }

    /// Seconds the clock is ahead of UTC at a whole minute.
    fn ahead(&self, unix: i64) -> Option<i64> {
        Some(self.reading(unix)? * 60 - unix)
    }

    /// When the clock first shows `reading`, or the first minute after it
    /// when a clock change skips it.
    fn first(&self, reading: i64) -> Option<i64> {
        let near = reading * 60 - self.ahead(reading * 60)?;
        let (mut from, mut to) = (near - DAY_SECS, near + DAY_SECS);
        let (before, after) = (self.ahead(from)?, self.ahead(to)?);
        for ahead in [before.max(after), before.min(after)] {
            let at = reading * 60 - ahead;
            if self.reading(at)? == reading {
                return Some(at);
            }
        }
        // Skipped: look for the minute the clock changed.
        while to - from > 60 {
            let middle = from + (to - from) / 120 * 60;
            if self.ahead(middle)? == before {
                from = middle;
            } else {
                to = middle;
            }
        }
        Some(to)
    }

    fn on_days(&self, after: i64, days: Days, hour: u8, minute: u8) -> Option<i64> {
        let today = self.reading(after)?.div_euclid(DAY_MINUTES);
        (today..=today + 8)
            // 1 January 1970 was a Thursday.
            .filter(|day| days.contains((day + 4).rem_euclid(7) as u8))
            .find_map(|day| self.first_after(after, day, hour, minute))
    }

    fn monthly(&self, after: i64, day: u8, hour: u8, minute: u8) -> Option<i64> {
        let today = self.reading(after)?.div_euclid(DAY_MINUTES);
        let (year, month, _) = civil_from_days(today);
        let first_of = |months: i64| {
            let months = month - 1 + months;
            days_from_civil(year + months / 12, months % 12 + 1, 1)
        };
        (0..=1).find_map(|m| {
            let last = first_of(m + 1) - 1;
            let day = (first_of(m) + i64::from(day.max(1)) - 1).min(last);
            self.first_after(after, day, hour, minute)
        })
    }

    /// The time of day on `day` (days since 1970), if it is after `after`.
    fn first_after(&self, after: i64, day: i64, hour: u8, minute: u8) -> Option<i64> {
        let time = i64::from(hour.min(23)) * 60 + i64::from(minute.min(59));
        self.first(day * DAY_MINUTES + time)
            .filter(|&at| at > after)
    }

    /// The first time after `after` that the clock shows a multiple of
    /// `count` minutes, plus `offset`.
    fn every(&self, after: i64, count: i64, offset: i64) -> Option<i64> {
        let mut at = after - after.rem_euclid(60);
        loop {
            let from = self.reading(at)?;
            let left = count - (from - offset).rem_euclid(count);
            if self.reading(at + left * 60)? == from + left {
                at += left * 60;
            } else {
                // The clock changes on the way: go minute by minute.
                let mut last = from;
                loop {
                    at += 60;
                    let now = self.reading(at)?;
                    let skipped = now - last - 1;
                    let round = |reading: i64| (reading - offset).div_euclid(count);
                    // A skipped time counts only when waiting for the next
                    // one would take longer than `count`.
                    if (now - offset).rem_euclid(count) == 0
                        || (0 < skipped && skipped < count && round(now) != round(last))
                    {
                        break;
                    }
                    last = now;
                }
            }
            if !self.repeats(at, count)? {
                return Some(at);
            }
        }
    }

    /// Whether the clock showed the same time less than `count` minutes
    /// before `at`, because it was set back in between.
    fn repeats(&self, at: i64, count: i64) -> Option<bool> {
        let now = self.reading(at)?;
        let back = self.reading(at - DAY_SECS)? + DAY_MINUTES - now;
        Some(0 < back && back < count && self.reading(at - back * 60)? == now)
    }
}

pub use crate::platform::LocalTime as Local;

pub fn local(unix: u64) -> Option<Local> {
    crate::platform::local_time(unix)
}

/// "today 09:00", "tomorrow 09:00", "Mon 09:00" or "3 Mar 09:00", relative to `now`.
pub fn when(at: u64, now: u64) -> String {
    let (Some(a), Some(n)) = (local(at), local(now)) else {
        return String::new();
    };
    let time = format!("{:02}:{:02}", a.hour, a.minute);
    let days = day_number(a) - day_number(n);
    match days {
        0 => format!("today {time}"),
        1 => format!("tomorrow {time}"),
        -1 => format!("yesterday {time}"),
        2..=6 => format!("{} {time}", &WEEKDAYS[a.wday as usize][..3]),
        _ => {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            format!("{} {} {time}", a.day, MONTHS[a.month as usize % 12])
        }
    }
}

/// Days since an arbitrary epoch, for telling calendar days apart.
fn day_number(l: Local) -> i64 {
    // Days from civil (Howard Hinnant), with a 1-based month.
    let (y, m) = (
        l.year as i64 - if l.month < 2 { 1 } else { 0 },
        l.month as i64 + 1,
    );
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + l.day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe
}

/// "09:30" or "9:30" to (9, 30).
pub fn parse_time(text: &str) -> Option<(u8, u8)> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u8, u8) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_767_600_000; // early January 2026

    #[test]
    fn next_runs_land_on_the_schedule() {
        for sched in [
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
            let mut after = NOW;
            for _ in 0..20 {
                let next = sched.next_after(after).expect("a next run");
                assert!(next > after, "{sched:?}");
                let l = local(next).unwrap();
                match sched {
                    Schedule::Hourly { minute } => {
                        assert_eq!(l.minute, minute as i32);
                        assert!(next - after <= 3600);
                    }
                    Schedule::Daily { hour, minute } => {
                        assert_eq!((l.hour, l.minute), (hour as i32, minute as i32));
                        assert!(next - after <= 25 * 3600);
                    }
                    Schedule::Weekdays { hour, minute } => {
                        assert_eq!((l.hour, l.minute), (hour as i32, minute as i32));
                        assert!((1..=5).contains(&l.wday));
                    }
                    Schedule::Weekly { day, hour, minute } => {
                        assert_eq!(
                            (l.hour, l.minute, l.wday),
                            (hour as i32, minute as i32, day as i32)
                        );
                        assert!(next - after <= 7 * 86400 + 3600);
                    }
                    _ => unreachable!(),
                }
                after = next;
            }
        }
        assert_eq!(Schedule::Manual.next_after(NOW), None);
    }

    #[test]
    fn times_parse_and_describe() {
        assert_eq!(parse_time("9:05"), Some((9, 5)));
        assert_eq!(parse_time(" 23:59 "), Some((23, 59)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("nine"), None);
        assert_eq!(
            Schedule::Weekly {
                day: 1,
                hour: 9,
                minute: 0
            }
            .describe(),
            "Mondays at 09:00"
        );
        assert_eq!(when(NOW, NOW).split_once(' ').unwrap().0, "today");
        assert_eq!(
            when(NOW + 86400, NOW).split_once(' ').unwrap().0,
            "tomorrow"
        );
    }

    #[test]
    fn schedules_serialize_compactly() {
        let s = Schedule::Weekdays { hour: 9, minute: 0 };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"{"every":"weekdays","hour":9,"minute":0}"#);
        assert_eq!(serde_json::from_str::<Schedule>(&json).unwrap(), s);
    }

    /// Unix seconds of a UTC date and time.
    fn utc(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> u64 {
        let days = days_from_civil(year, month, day);
        (days * 86_400 + hour * 3600 + minute * 60) as u64
    }

    /// The clock `ahead` seconds ahead of UTC.
    fn clock(unix: u64, ahead: i64) -> Option<Local> {
        let t = unix as i64 + ahead;
        let days = t.div_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let second = t.rem_euclid(86_400);
        Some(Local {
            year: year as i32,
            month: month as i32 - 1,
            day: day as i32,
            hour: (second / 3600) as i32,
            minute: (second % 3600 / 60) as i32,
            wday: (days + 4).rem_euclid(7) as i32,
        })
    }

    /// Amsterdam in 2026: 02:00 becomes 03:00 on 29 March, and 03:00 becomes
    /// 02:00 on 25 October.
    fn amsterdam(unix: u64) -> Option<Local> {
        let summer = utc(2026, 3, 29, 1, 0)..utc(2026, 10, 25, 1, 0);
        clock(unix, if summer.contains(&unix) { 7200 } else { 3600 })
    }

    /// Santiago around 6 September 2026, when midnight becomes 01:00.
    fn santiago(unix: u64) -> Option<Local> {
        let summer = unix >= utc(2026, 9, 6, 4, 0);
        clock(unix, if summer { -3 * 3600 } else { -4 * 3600 })
    }

    /// The next `n` runs after `after`, in UTC as `day hour:minute`.
    fn runs(
        schedule: Schedule,
        zone: &dyn Fn(u64) -> Option<Local>,
        mut after: u64,
        n: usize,
    ) -> Vec<String> {
        (0..n)
            .map(|_| {
                after = schedule.next_in(after, Zone(zone)).expect("a next run");
                let t = clock(after, 0).unwrap();
                assert_eq!(after % 60, 0);
                format!("{}/{} {:02}:{:02}", t.day, t.month + 1, t.hour, t.minute)
            })
            .collect()
    }

    #[test]
    fn every_so_many_minutes_and_hours_run_on_round_times() {
        let after = utc(2026, 1, 15, 9, 7);
        let run = |s| runs(s, &amsterdam, after, 3);
        assert_eq!(
            run(Schedule::Minutes { count: 30 }),
            ["15/1 09:30", "15/1 10:00", "15/1 10:30"]
        );
        // 10:07 on the clock in Amsterdam: 12:00, 16:00 and 20:00 come next.
        assert_eq!(
            run(Schedule::Hours { count: 4 }),
            ["15/1 11:00", "15/1 15:00", "15/1 19:00"]
        );
        assert_eq!(
            run(Schedule::Minutes { count: 5 }),
            ["15/1 09:10", "15/1 09:15", "15/1 09:20"]
        );
        assert_eq!(
            run(Schedule::Hours { count: 0 }),
            ["15/1 10:00", "15/1 11:00", "15/1 12:00"]
        );
    }

    #[test]
    fn an_interval_too_short_to_save_says_so_and_never_runs() {
        for (count, text) in [
            (0, "Every 0 minutes"),
            (1, "Every minute"),
            (2, "Every 2 minutes"),
            (4, "Every 4 minutes"),
        ] {
            let short = Schedule::Minutes { count };
            assert_eq!(short.describe(), text);
            assert_eq!(short.next_after(NOW), None, "{text}");
        }
        let least = Schedule::Minutes { count: 5 };
        assert_eq!(least.describe(), "Every 5 minutes");
        assert!(least.next_after(NOW).is_some());
    }

    #[test]
    fn an_interval_that_does_not_divide_the_day_keeps_its_pace() {
        let mut after = utc(2026, 1, 15, 9, 7);
        let every = Schedule::Minutes { count: 45 };
        after = every.next_in(after, Zone(&amsterdam)).unwrap();
        for _ in 0..100 {
            let next = every.next_in(after, Zone(&amsterdam)).unwrap();
            assert_eq!(next - after, 45 * 60);
            after = next;
        }
    }

    #[test]
    fn chosen_days_run_on_those_days_only() {
        let s = Schedule::Days {
            days: Days::from_iter([1, 4]),
            hour: 9,
            minute: 0,
        };
        // From Thursday 15 January 2026, 08:30 in Amsterdam.
        assert_eq!(
            runs(s, &amsterdam, utc(2026, 1, 15, 7, 30), 4),
            ["15/1 08:00", "19/1 08:00", "22/1 08:00", "26/1 08:00"]
        );
        let none = Schedule::Days {
            days: Days::default(),
            hour: 9,
            minute: 0,
        };
        assert_eq!(none.next_after(NOW), None);
    }

    #[test]
    fn a_day_of_the_month_falls_back_to_the_last_one() {
        let s = Schedule::Monthly {
            day: 31,
            hour: 9,
            minute: 0,
        };
        assert_eq!(
            runs(s, &amsterdam, utc(2025, 12, 31, 12, 0), 5),
            [
                "31/1 08:00",
                "28/2 08:00",
                "31/3 07:00",
                "30/4 07:00",
                "31/5 07:00"
            ]
        );
        let first = Schedule::Monthly {
            day: 1,
            hour: 0,
            minute: 5,
        };
        assert_eq!(
            runs(first, &amsterdam, utc(2026, 11, 15, 0, 0), 2),
            ["30/11 23:05", "31/12 23:05"],
            "the 1st in Amsterdam, over the end of the year"
        );
    }

    #[test]
    fn a_skipped_time_runs_at_the_next_valid_minute() {
        let at = |hour, minute| Schedule::Daily { hour, minute };
        // 02:30 does not come on 29 March: 03:00 does, at 01:00 UTC.
        assert_eq!(
            runs(at(2, 30), &amsterdam, utc(2026, 3, 27, 12, 0), 3),
            ["28/3 01:30", "29/3 01:00", "30/3 00:30"]
        );
        // Santiago has no midnight on 6 September: 01:00 is the day's first minute.
        let sunday = Schedule::Weekly {
            day: 0,
            hour: 0,
            minute: 0,
        };
        assert_eq!(
            runs(sunday, &santiago, utc(2026, 9, 1, 0, 0), 2),
            ["6/9 04:00", "13/9 03:00"]
        );
        assert_eq!(
            runs(
                Schedule::Hours { count: 24 },
                &santiago,
                utc(2026, 9, 4, 12, 0),
                3
            ),
            ["5/9 04:00", "6/9 04:00", "7/9 03:00"]
        );
    }

    #[test]
    fn a_repeated_time_runs_once() {
        let s = Schedule::Daily {
            hour: 2,
            minute: 30,
        };
        // 02:30 comes at 00:30 and at 01:30 UTC on 25 October.
        assert_eq!(
            runs(s, &amsterdam, utc(2026, 10, 24, 12, 0), 2),
            ["25/10 00:30", "26/10 01:30"]
        );
        assert_eq!(
            runs(s, &amsterdam, utc(2026, 10, 25, 0, 45), 1),
            ["26/10 01:30"],
            "asked between the two"
        );
        assert_eq!(
            runs(
                Schedule::Hours { count: 2 },
                &amsterdam,
                utc(2026, 10, 24, 22, 30),
                3
            ),
            ["25/10 00:00", "25/10 03:00", "25/10 05:00"]
        );
    }

    #[test]
    fn short_intervals_keep_running_through_a_clock_change() {
        let hourly = Schedule::Hourly { minute: 15 };
        assert_eq!(
            runs(hourly, &amsterdam, utc(2026, 10, 24, 23, 30), 4),
            ["25/10 00:15", "25/10 01:15", "25/10 02:15", "25/10 03:15"]
        );
        assert_eq!(
            runs(hourly, &amsterdam, utc(2026, 3, 29, 0, 0), 3),
            ["29/3 00:15", "29/3 01:15", "29/3 02:15"]
        );
        for change in [utc(2026, 3, 29, 1, 0), utc(2026, 10, 25, 1, 0)] {
            let every = Schedule::Minutes { count: 5 };
            let mut after = change - 7200;
            for _ in 0..60 {
                let next = every.next_in(after, Zone(&amsterdam)).unwrap();
                assert_eq!(next - after, 300);
                after = next;
            }
        }
    }

    #[test]
    fn a_schedule_never_checked_is_due() {
        // An automation saved without the time it was checked up to has 0.
        for s in [
            Schedule::Daily { hour: 9, minute: 0 },
            Schedule::Hourly { minute: 0 },
            Schedule::Monthly {
                day: 1,
                hour: 9,
                minute: 0,
            },
        ] {
            assert!(s.next_after(0).unwrap() < 40 * 86_400, "{s:?}");
        }
    }

    #[test]
    fn new_schedules_read_as_sentences() {
        let days = |days: &[u8]| Schedule::Days {
            days: days.iter().copied().collect(),
            hour: 9,
            minute: 0,
        };
        for (s, text) in [
            (Schedule::Minutes { count: 30 }, "Every 30 minutes"),
            (Schedule::Hours { count: 1 }, "Every hour"),
            (Schedule::Hours { count: 4 }, "Every 4 hours"),
            (days(&[4, 1]), "Mon, Thu at 09:00"),
            (days(&[0, 6]), "Sat, Sun at 09:00"),
            (days(&[5]), "Fridays at 09:00"),
            (days(&[1, 2, 3, 4, 5]), "Weekdays at 09:00"),
            (days(&[0, 1, 2, 3, 4, 5, 6]), "Daily at 09:00"),
            (
                Schedule::Monthly {
                    day: 1,
                    hour: 9,
                    minute: 5,
                },
                "Monthly on day 1 at 09:05",
            ),
        ] {
            assert_eq!(s.describe(), text);
        }
    }

    #[test]
    fn schedules_saved_by_0_51_still_load() {
        for (json, s) in [
            (r#"{"every":"manual"}"#, Schedule::Manual),
            (
                r#"{"every":"hourly","minute":5}"#,
                Schedule::Hourly { minute: 5 },
            ),
            (
                r#"{"every":"daily","hour":9,"minute":30}"#,
                Schedule::Daily {
                    hour: 9,
                    minute: 30,
                },
            ),
            (
                r#"{"every":"weekdays","hour":8,"minute":0}"#,
                Schedule::Weekdays { hour: 8, minute: 0 },
            ),
            (
                r#"{"every":"weekly","day":0,"hour":18,"minute":45}"#,
                Schedule::Weekly {
                    day: 0,
                    hour: 18,
                    minute: 45,
                },
            ),
        ] {
            assert_eq!(serde_json::from_str::<Schedule>(json).unwrap(), s);
            assert_eq!(serde_json::to_string(&s).unwrap(), json);
        }
    }

    #[test]
    fn new_schedules_save_readably() {
        for (json, s) in [
            (
                r#"{"every":"minutes","count":30}"#,
                Schedule::Minutes { count: 30 },
            ),
            (
                r#"{"every":"hours","count":2}"#,
                Schedule::Hours { count: 2 },
            ),
            (
                r#"{"every":"days","days":["mon","thu","sun"],"hour":9,"minute":0}"#,
                Schedule::Days {
                    days: Days::from_iter([0, 1, 4]),
                    hour: 9,
                    minute: 0,
                },
            ),
            (
                r#"{"every":"monthly","day":31,"hour":9,"minute":0}"#,
                Schedule::Monthly {
                    day: 31,
                    hour: 9,
                    minute: 0,
                },
            ),
        ] {
            assert_eq!(serde_json::to_string(&s).unwrap(), json);
            assert_eq!(serde_json::from_str::<Schedule>(json).unwrap(), s);
        }
    }
}
