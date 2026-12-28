//! The editor's fields as plain data, and the automation they make.

use std::path::{Path, PathBuf};

use crate::automation::sentence::Draft;
use crate::automation::{
    Automation, IfMissed, IfRunning, Invalid, Place, Repeat, RunsIn, Step, TellMe, Trigger,
};
use crate::platform;
use crate::schedule::{self, Days, LEAST_MINUTES, Schedule};
use crate::t;

use super::ProjectInfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    ByHand,
    Schedule,
    Event,
}

impl When {
    pub const EACH: [Self; 3] = [Self::ByHand, Self::Schedule, Self::Event];
}

/// How often a schedule runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Every {
    /// One moment.
    Once,
    Minutes,
    Hours,
    Day,
    Week,
    Month,
}

impl Every {
    pub const EACH: [Self; 6] = [
        Self::Once,
        Self::Minutes,
        Self::Hours,
        Self::Day,
        Self::Week,
        Self::Month,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Happening {
    Opened,
    ChecksFail,
    ChecksPass,
    Merged,
    CiFails,
    Commits,
    SessionDone,
}

impl Happening {
    pub const EACH: [Self; 7] = [
        Self::Opened,
        Self::ChecksFail,
        Self::ChecksPass,
        Self::Merged,
        Self::CiFails,
        Self::Commits,
        Self::SessionDone,
    ];

    /// Whether it is about one pull request, which the editor asks for.
    pub fn one_pull(self) -> bool {
        matches!(self, Self::ChecksPass | Self::Merged)
    }

    fn about_pull(self) -> bool {
        self.one_pull() || matches!(self, Self::Opened | Self::ChecksFail)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Agent,
    Command,
    Notice,
    Merge,
}

impl Kind {
    pub const EACH: [Self; 4] = [Self::Agent, Self::Command, Self::Notice, Self::Merge];
}

/// A step in the editor. What another kind of step had stays, so switching
/// back loses nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepForm {
    /// Tells its fields from another step's, whatever its place.
    pub key: u64,
    pub kind: Kind,
    /// The prompt, the command or the notice's text.
    pub text: String,
    /// An agent's id; None takes the environment's.
    pub agent: Option<String>,
    pub model: Option<String>,
    /// `squash`, `merge` or `rebase`.
    pub method: String,
}

impl StepForm {
    pub fn new(key: u64, kind: Kind) -> Self {
        Self {
            key,
            kind,
            text: String::new(),
            agent: None,
            model: None,
            method: "squash".into(),
        }
    }

    fn from_step(key: u64, step: &Step) -> Self {
        match step {
            Step::Agent {
                prompt,
                agent,
                model,
            } => Self {
                text: prompt.clone(),
                agent: agent.clone(),
                model: model.clone(),
                ..Self::new(key, Kind::Agent)
            },
            Step::Run { command } => Self {
                text: command.clone(),
                ..Self::new(key, Kind::Command)
            },
            Step::Notify { text } => Self {
                text: text.clone(),
                ..Self::new(key, Kind::Notice)
            },
            Step::Merge { method } => Self {
                method: method.clone(),
                ..Self::new(key, Kind::Merge)
            },
        }
    }

    fn step(&self) -> Step {
        let text = self.text.trim().to_string();
        match self.kind {
            Kind::Agent => Step::Agent {
                prompt: text,
                agent: self.agent.clone(),
                model: self.model.clone(),
            },
            Kind::Command => Step::Run { command: text },
            Kind::Notice => Step::Notify { text },
            Kind::Merge => Step::Merge {
                method: self.method.clone(),
            },
        }
    }
}

/// When it stops waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Never,
    /// Unix seconds, as it was saved.
    At(u64),
    /// From when it is saved.
    Days(u64),
}

impl Ends {
    pub const DAYS: [u64; 4] = [1, 3, 7, 30];
}

/// Why the editor can't save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Invalid(Invalid),
    NoDate,
    Past,
    NoTime,
    NoMinute,
    NoCount,
    NoDayOfMonth,
    NoEvent,
    NoNumber,
    NoBranch,
    NoSession,
    NoRepository,
}

impl Problem {
    pub fn describe(&self) -> String {
        match self {
            Self::Invalid(why) => return why.describe(),
            Self::NoDate => t!("automations-date-invalid"),
            Self::Past => t!("automations-date-past"),
            Self::NoTime => t!("automations-time-invalid"),
            Self::NoMinute => t!("automations-minute-invalid"),
            Self::NoCount => t!("automations-count-invalid"),
            Self::NoDayOfMonth => t!("automations-month-day-invalid"),
            Self::NoEvent => t!("automations-event-needed"),
            Self::NoNumber => t!("automations-number-needed"),
            Self::NoBranch => t!("automations-branch-needed"),
            Self::NoSession => t!("automations-session-needed"),
            Self::NoRepository => t!("automations-repository-needed"),
        }
        .to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    /// The automation as it was: what the editor has no field for is kept.
    base: Automation,
    pub name: String,
    pub when: When,
    pub every: Every,
    /// `2026-12-29`.
    pub date: String,
    /// `09:00`.
    pub time: String,
    pub minutes: String,
    pub hours: String,
    pub minute: String,
    pub days: Days,
    pub month_day: String,
    pub event: Option<Happening>,
    pub number: String,
    /// Empty is the default branch, where the event takes that.
    pub branch: String,
    pub by_others: bool,
    /// Id and title.
    pub session: Option<(String, String)>,
    pub repeat: Repeat,
    pub steps: Vec<StepForm>,
    next_key: u64,
    pub project: Option<PathBuf>,
    pub runs_in: RunsIn,
    /// The computer it runs on.
    pub place: Place,
    /// The person chose where it runs, so nothing else changes it.
    pub place_chosen: bool,
    pub if_running: IfRunning,
    /// What the person chose; None follows the trigger.
    missed: Option<IfMissed>,
    pub tell_me: TellMe,
    pub ends: Ends,
}

impl Form {
    /// A new one with one empty agent step.
    pub fn empty(project: Option<&Path>, now: u64) -> Self {
        let a = Automation {
            project: project.map(Into::into),
            steps: vec![StepForm::new(0, Kind::Agent).step()],
            ..Default::default()
        };
        Self {
            place_chosen: false,
            ..Self::from_automation(&a, now)
        }
    }

    pub fn from_automation(a: &Automation, now: u64) -> Self {
        let mut form = Self {
            base: a.clone(),
            name: a.name.clone(),
            when: When::Event,
            every: Every::Day,
            date: date_of(now + 86_400),
            time: "09:00".into(),
            minutes: "15".into(),
            hours: "1".into(),
            minute: "00".into(),
            days: Days::MONDAY_TO_FRIDAY,
            month_day: "1".into(),
            event: None,
            number: String::new(),
            branch: String::new(),
            by_others: false,
            session: None,
            repeat: a.repeat,
            next_key: a.steps.len() as u64,
            steps: (0..)
                .zip(&a.steps)
                .map(|(key, s)| StepForm::from_step(key, s))
                .collect(),
            project: a.project.clone(),
            runs_in: a.runs_in.clone(),
            place: a.place.clone(),
            place_chosen: true,
            if_running: a.if_running,
            missed: Some(a.if_missed).filter(|v| *v != a.trigger.default_if_missed()),
            tell_me: a.tell_me,
            ends: a.ends.map_or(Ends::Never, Ends::At),
        };
        form.set_trigger(&a.trigger);
        form
    }

    /// The fields a sentence was read as. They are checked before a save, so
    /// it may be read wrong.
    pub fn from_draft(draft: &Draft, project: Option<&Path>, now: u64) -> Self {
        let a = Automation {
            name: draft.title.clone(),
            repeat: draft.repeat,
            trigger: draft.trigger.clone(),
            steps: draft.steps.clone(),
            project: project.map(Into::into),
            if_missed: draft.trigger.default_if_missed(),
            ends: (draft.hours > 0).then(|| now + draft.hours * 3600),
            ..Default::default()
        };
        let mut form = Self {
            place_chosen: false,
            ..Self::from_automation(&a, now)
        };
        form.suggest_place();
        form
    }

    /// A template's fields. Where it runs still follows the trigger.
    pub fn from_template(a: &Automation, now: u64) -> Self {
        Self {
            place_chosen: false,
            ..Self::from_automation(a, now)
        }
    }

    /// The same as `a`, but new.
    pub fn copy_of(a: &Automation, now: u64) -> Self {
        let copy = Automation {
            id: 0,
            name: t!("automations-copy-name", name = a.name.clone()).to_string(),
            made_by: Default::default(),
            made: 0,
            on: true,
            ..a.clone()
        };
        Self::from_automation(&copy, now)
    }

    /// The automation's id; 0 for a new one.
    pub fn id(&self) -> u64 {
        self.base.id
    }

    /// The computer it is on until it is saved; for a new one, where it goes.
    pub fn was_at(&self) -> &Place {
        match self.id() {
            0 => &self.place,
            _ => &self.base.place,
        }
    }

    pub fn set_place(&mut self, place: Place) {
        if self.place != place {
            self.place = place;
            // The other computer's environments are not there.
            if matches!(self.runs_in, RunsIn::Environment(_)) {
                self.runs_in = RunsIn::Main;
            }
        }
    }

    /// Why no server can run it, whatever else it says.
    pub fn fits_server(&self) -> Result<(), Invalid> {
        let trigger = match self.event.filter(|_| self.when == When::Event) {
            Some(Happening::CiFails) => Trigger::CiFailed {
                branch: String::new(),
                project: None,
            },
            Some(Happening::SessionDone) => Trigger::SessionDone {
                id: String::new(),
                title: String::new(),
            },
            _ => Trigger::ByHand,
        };
        let a = Automation {
            trigger,
            steps: self.steps.iter().map(StepForm::step).collect(),
            ..Default::default()
        };
        a.fits_server()
    }

    fn set_trigger(&mut self, trigger: &Trigger) {
        let mut happens = |event| self.event = Some(event);
        match trigger {
            Trigger::ByHand | Trigger::Schedule(Schedule::Manual) => self.when = When::ByHand,
            Trigger::Schedule(schedule) => self.set_schedule(schedule),
            Trigger::At { at } => {
                self.when = When::Schedule;
                self.every = Every::Once;
                self.date = date_of(*at);
                if let Some(l) = schedule::local(*at) {
                    self.time = clock(l.hour as u8, l.minute as u8);
                }
            }
            Trigger::PrChecksPass { number, .. } => {
                happens(Happening::ChecksPass);
                self.number = number.to_string();
            }
            Trigger::PrMerged { number, .. } => {
                happens(Happening::Merged);
                self.number = number.to_string();
            }
            Trigger::SessionDone { id, title } => {
                happens(Happening::SessionDone);
                self.session = Some((id.clone(), title.clone()));
            }
            Trigger::CiFailed { branch, .. } => {
                happens(Happening::CiFails);
                self.branch = branch.clone();
            }
            Trigger::PrOpened { by_others, .. } => {
                happens(Happening::Opened);
                self.by_others = *by_others;
            }
            Trigger::ChecksFailOnMine { .. } => happens(Happening::ChecksFail),
            Trigger::BranchMoves { branch, .. } => {
                happens(Happening::Commits);
                self.branch = branch.clone().unwrap_or_default();
            }
        }
    }

    fn set_schedule(&mut self, schedule: &Schedule) {
        self.when = When::Schedule;
        let (every, at) = match *schedule {
            Schedule::Manual => return,
            Schedule::Minutes { count } => {
                self.minutes = count.to_string();
                (Every::Minutes, None)
            }
            Schedule::Hours { count } => {
                self.hours = count.to_string();
                (Every::Hours, None)
            }
            Schedule::Hourly { minute } => {
                self.minute = format!("{minute:02}");
                (Every::Hours, None)
            }
            Schedule::Daily { hour, minute } => (Every::Day, Some((hour, minute))),
            Schedule::Weekdays { hour, minute } => {
                self.days = Days::MONDAY_TO_FRIDAY;
                (Every::Week, Some((hour, minute)))
            }
            Schedule::Weekly { day, hour, minute } => {
                self.days = Days::from_iter([day]);
                (Every::Week, Some((hour, minute)))
            }
            Schedule::Days { days, hour, minute } => {
                self.days = days;
                (Every::Week, Some((hour, minute)))
            }
            Schedule::Monthly { day, hour, minute } => {
                self.month_day = day.to_string();
                (Every::Month, Some((hour, minute)))
            }
        };
        self.every = every;
        if let Some((hour, minute)) = at {
            self.time = clock(hour, minute);
        }
    }

    // ---- changes that change other fields ----

    pub fn set_when(&mut self, when: When) {
        self.when = when;
        self.settle();
    }

    pub fn set_every(&mut self, every: Every) {
        self.every = every;
        self.settle();
    }

    pub fn set_event(&mut self, event: Happening) {
        self.event = Some(event);
        if event == Happening::CiFails && self.branch.is_empty() {
            self.branch = "main".into();
        }
        self.settle();
    }

    pub fn set_project(&mut self, project: &Path) {
        if self.project.as_deref() != Some(project) {
            self.project = Some(project.into());
            // The other project's environments are not here.
            if matches!(self.runs_in, RunsIn::Environment(_)) {
                self.runs_in = RunsIn::Main;
            }
        }
    }

    pub fn add_step(&mut self) {
        // The next thing to do is a new thing: an agent again is rarely it.
        self.steps.push(StepForm::new(self.next_key, Kind::Command));
        self.next_key += 1;
        self.settle();
    }

    pub fn remove_step(&mut self, key: u64) {
        if self.steps.len() > 1 {
            self.steps.retain(|s| s.key != key);
            self.settle();
        }
    }

    pub fn step(&mut self, key: u64) -> Option<&mut StepForm> {
        self.steps.iter_mut().find(|s| s.key == key)
    }

    pub fn set_kind(&mut self, key: u64, kind: Kind) {
        if let Some(step) = self.step(key) {
            step.kind = kind;
        }
        self.settle();
    }

    /// Keeps the fields that depend on the trigger and the steps in line with
    /// them.
    fn settle(&mut self) {
        let repeats = self.repeats();
        if !repeats.contains(&self.repeat) {
            self.repeat = repeats[0];
        }
        self.suggest_place();
    }

    /// Where it runs unless the person chose: work an agent does on its own
    /// stays out of the main checkout.
    fn suggest_place(&mut self) {
        let event = self.event.filter(|_| self.when == When::Event);
        let about_pull = event.is_some_and(Happening::about_pull);
        if self.place_chosen && (self.runs_in != RunsIn::PullRequest || about_pull) {
            return;
        }
        let agent = self.steps.iter().any(|s| s.kind == Kind::Agent);
        self.runs_in = match event {
            Some(_) if agent && about_pull => RunsIn::PullRequest,
            Some(_) if agent => RunsIn::NewEachTime,
            _ => RunsIn::Main,
        };
    }

    pub fn set_if_missed(&mut self, v: IfMissed) {
        self.missed = Some(v);
    }

    /// What the person chose, else what is usual for the trigger.
    pub fn if_missed(&self) -> IfMissed {
        let once = self.when == When::Schedule && self.every == Every::Once;
        let usual = if once {
            IfMissed::RunOnce
        } else {
            IfMissed::Skip
        };
        self.missed.unwrap_or(usual)
    }

    // ---- what the fields allow ----

    /// Whether a merge step has a pull request to merge.
    pub fn can_merge(&self) -> bool {
        self.when == When::Event && self.event == Some(Happening::ChecksPass)
    }

    /// Whether it can run in the pull request's environment.
    pub fn about_pull(&self) -> bool {
        self.when == When::Event && self.event.is_some_and(Happening::about_pull)
    }

    /// The repeats that make sense, the usual one first.
    pub fn repeats(&self) -> &'static [Repeat] {
        match (self.when, self.every, self.event) {
            (When::Schedule, Every::Once, _) => &[Repeat::Once],
            (When::Event, _, Some(Happening::CiFails)) => &[Repeat::EveryTime, Repeat::Once],
            (When::Event, _, Some(e)) if e.one_pull() || e == Happening::SessionDone => {
                &[Repeat::Once]
            }
            _ => &[Repeat::EveryTime],
        }
    }

    /// Whether it waits for something, and so can stop waiting.
    pub fn waits(&self) -> bool {
        match self.when {
            When::ByHand => false,
            When::Schedule => self.every != Every::Once,
            When::Event => true,
        }
    }

    // ---- what they make ----

    fn schedule(&self) -> Result<Schedule, Problem> {
        let time = || schedule::parse_time(self.time.trim()).ok_or(Problem::NoTime);
        Ok(match self.every {
            Every::Once => return Err(Problem::NoDate),
            Every::Minutes => Schedule::Minutes {
                count: number(&self.minutes, 1..=1440).ok_or(Problem::NoCount)? as u16,
            },
            Every::Hours => match number(&self.hours, 1..=24).ok_or(Problem::NoCount)? {
                1 => Schedule::Hourly {
                    minute: number(self.minute.trim_start_matches(':'), 0..=59)
                        .ok_or(Problem::NoMinute)? as u8,
                },
                count => Schedule::Hours { count: count as u8 },
            },
            Every::Day => {
                let (hour, minute) = time()?;
                Schedule::Daily { hour, minute }
            }
            Every::Week => {
                let (hour, minute) = time()?;
                let days = self.days;
                match days.iter().collect::<Vec<_>>()[..] {
                    [day] => Schedule::Weekly { day, hour, minute },
                    _ if days == Days::MONDAY_TO_FRIDAY => Schedule::Weekdays { hour, minute },
                    _ => Schedule::Days { days, hour, minute },
                }
            }
            Every::Month => {
                let day = number(&self.month_day, 1..=31).ok_or(Problem::NoDayOfMonth)? as u8;
                let (hour, minute) = time()?;
                Schedule::Monthly { day, hour, minute }
            }
        })
    }

    fn moment(&self) -> Result<u64, Problem> {
        let (hour, minute) = schedule::parse_time(self.time.trim()).ok_or(Problem::NoTime)?;
        moment(self.date.trim(), hour, minute).ok_or(Problem::NoDate)
    }

    /// The trigger the fields say. `repo` is the project's on GitHub.
    pub fn trigger(&self, repo: Option<&str>) -> Result<Trigger, Problem> {
        match self.when {
            When::ByHand => return Ok(Trigger::ByHand),
            When::Schedule if self.every == Every::Once => {
                let at = self.moment()?;
                // The fields leave out the seconds of the moment they came from.
                return Ok(match self.base.trigger {
                    Trigger::At { at: was } if was / 60 == at / 60 => Trigger::At { at: was },
                    _ => Trigger::At { at },
                });
            }
            When::Schedule => return Ok(Trigger::Schedule(self.schedule()?)),
            When::Event => {}
        }
        let event = self.event.ok_or(Problem::NoEvent)?;
        let repo = || {
            // A sentence may have named a repository no project is of.
            let kept = match &self.base.trigger {
                Trigger::PrChecksPass { repo, .. }
                | Trigger::PrMerged { repo, .. }
                | Trigger::PrOpened { repo, .. }
                | Trigger::ChecksFailOnMine { repo }
                | Trigger::BranchMoves { repo, .. } => Some(repo.clone()),
                _ => None,
            };
            kept.filter(|r| !r.is_empty() && self.project == self.base.project)
                .or_else(|| repo.map(Into::into))
                .ok_or(Problem::NoRepository)
        };
        let pull = || number(self.number.trim_start_matches('#'), 1..=u64::MAX);
        let branch = self.branch.trim();
        Ok(match event {
            Happening::Opened => Trigger::PrOpened {
                repo: repo()?,
                by_others: self.by_others,
            },
            Happening::ChecksFail => Trigger::ChecksFailOnMine { repo: repo()? },
            Happening::ChecksPass => Trigger::PrChecksPass {
                number: pull().ok_or(Problem::NoNumber)?,
                repo: repo()?,
            },
            Happening::Merged => Trigger::PrMerged {
                number: pull().ok_or(Problem::NoNumber)?,
                repo: repo()?,
            },
            Happening::CiFails if branch.is_empty() => return Err(Problem::NoBranch),
            Happening::CiFails => Trigger::CiFailed {
                branch: branch.into(),
                project: self.project.clone(),
            },
            Happening::Commits => Trigger::BranchMoves {
                repo: repo()?,
                branch: (!branch.is_empty()).then(|| branch.into()),
            },
            Happening::SessionDone => {
                let (id, title) = self.session.clone().ok_or(Problem::NoSession)?;
                Trigger::SessionDone { id, title }
            }
        })
    }

    /// The automation to save, or the first thing in the way.
    pub fn automation(&self, projects: &[ProjectInfo], now: u64) -> Result<Automation, Problem> {
        let project = projects
            .iter()
            .find(|p| Some(&p.path) == self.project.as_ref());
        let named = !self.name.trim().is_empty();
        let trigger = match self.trigger(project.and_then(|p| p.repo.as_deref())) {
            Ok(trigger) => trigger,
            // The fields are read from the top.
            Err(_) if !named => return Err(Problem::Invalid(Invalid::NoName)),
            Err(why) => return Err(why),
        };
        let a = Automation {
            name: self.name.trim().to_string(),
            repeat: self.repeat,
            steps: self.steps.iter().map(StepForm::step).collect(),
            project: self.project.clone(),
            runs_in: self.runs_in.clone(),
            place: self.place.clone(),
            if_running: self.if_running,
            if_missed: self.if_missed(),
            tell_me: self.tell_me,
            ends: match self.ends {
                _ if !self.waits() => None,
                Ends::Never => None,
                Ends::At(at) => Some(at),
                Ends::Days(days) => Some(now + days * 86_400),
            },
            trigger,
            ..self.base.clone()
        };
        a.validate().map_err(Problem::Invalid)?;
        if let Trigger::At { at } = a.trigger
            && at <= now
            && a.trigger != self.base.trigger
        {
            return Err(Problem::Past);
        }
        Ok(a)
    }

    /// `Weekdays at 09:00 · next tomorrow 09:00`, under the schedule's fields.
    pub fn schedule_line(&self, now: u64) -> Option<String> {
        if self.when != When::Schedule {
            return None;
        }
        let trigger = self.trigger(None).ok()?;
        let next = match &trigger {
            Trigger::Schedule(Schedule::Minutes { count }) if *count < LEAST_MINUTES => {
                return Some(Invalid::TooOften.describe());
            }
            Trigger::Schedule(Schedule::Days { days, .. }) if days.is_empty() => return None,
            Trigger::Schedule(schedule) => schedule.next_after(now)?,
            _ => return Some(trigger.describe()),
        };
        Some(format!(
            "{} · {}",
            trigger.describe(),
            t!("automations-next", when = schedule::when(next, now))
        ))
    }
}

fn number(text: &str, range: std::ops::RangeInclusive<u64>) -> Option<u64> {
    text.trim().parse().ok().filter(|n| range.contains(n))
}

fn clock(hour: u8, minute: u8) -> String {
    format!("{hour:02}:{minute:02}")
}

fn date_of(at: u64) -> String {
    schedule::local(at).map_or_else(String::new, |l| {
        format!("{:04}-{:02}-{:02}", l.year, l.month + 1, l.day)
    })
}

/// Unix seconds of `date` (`2026-12-29`) at a time here. None for a day that
/// is not in the calendar.
fn moment(date: &str, hour: u8, minute: u8) -> Option<u64> {
    let mut parts = date.splitn(3, '-').map(|p| p.trim().parse::<i32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let at = platform::from_local(year, month - 1, day, hour.into(), minute.into())?;
    let l = schedule::local(at)?;
    // A day past the month's end rolls over.
    let same = (l.year as i32, l.month as i32 + 1, l.day as i32) == (year, month, day);
    same.then_some(at)
}

#[cfg(test)]
mod tests {
    use super::super::tests::project;
    use super::*;
    use crate::automation::{MadeBy, sentence};

    const NOW: u64 = 1_800_000_000;

    fn projects() -> Vec<ProjectInfo> {
        vec![project("/code/arakun"), project("/code/web")]
    }

    fn agent(prompt: &str) -> Step {
        Step::Agent {
            prompt: prompt.into(),
            agent: Some("claude".into()),
            model: Some("opus".into()),
        }
    }

    fn saved(trigger: Trigger) -> Automation {
        Automation {
            id: 7,
            name: "Morning brief".into(),
            repeat: trigger.default_repeat(),
            trigger,
            steps: vec![
                agent("What waits on me?"),
                Step::Run {
                    command: "make".into(),
                },
                Step::Notify { text: "Up".into() },
            ],
            project: Some("/code/arakun".into()),
            runs_in: RunsIn::NewEachTime,
            on: false,
            if_running: IfRunning::Wait,
            if_missed: IfMissed::RunOnce,
            tell_me: TellMe::Always,
            made_by: MadeBy::Session("1a2b".into()),
            made: 5,
            ..Default::default()
        }
    }

    fn repo() -> String {
        "acme/arakun".into()
    }

    #[test]
    fn an_automation_opened_and_saved_stays_the_same() {
        let day = |hour, minute| Schedule::Daily { hour, minute };
        let schedules = [
            day(9, 5),
            Schedule::Weekdays { hour: 9, minute: 0 },
            Schedule::Weekly {
                day: 0,
                hour: 23,
                minute: 59,
            },
            Schedule::Days {
                days: Days::from_iter([1, 4]),
                hour: 8,
                minute: 30,
            },
            Schedule::Hourly { minute: 7 },
            Schedule::Hours { count: 6 },
            Schedule::Minutes { count: 20 },
            Schedule::Monthly {
                day: 31,
                hour: 1,
                minute: 0,
            },
        ];
        let mut triggers: Vec<Trigger> = schedules.into_iter().map(Trigger::Schedule).collect();
        triggers.extend([
            Trigger::ByHand,
            // The seconds have no field, and stay.
            Trigger::At { at: NOW + 7243 },
            Trigger::PrChecksPass {
                repo: repo(),
                number: 64,
            },
            Trigger::PrMerged {
                repo: repo(),
                number: 64,
            },
            Trigger::SessionDone {
                id: "9f".into(),
                title: "Fix the tests".into(),
            },
            Trigger::CiFailed {
                branch: "main".into(),
                project: Some("/code/arakun".into()),
            },
            Trigger::PrOpened {
                repo: repo(),
                by_others: true,
            },
            Trigger::ChecksFailOnMine { repo: repo() },
            Trigger::BranchMoves {
                repo: repo(),
                branch: None,
            },
            Trigger::BranchMoves {
                repo: repo(),
                branch: Some("release".into()),
            },
        ]);
        for trigger in triggers {
            let mut a = saved(trigger);
            if !matches!(a.trigger, Trigger::ByHand | Trigger::At { .. }) {
                a.ends = Some(NOW + 9);
            }
            let form = Form::from_automation(&a, NOW);
            assert_eq!(form.automation(&projects(), NOW), Ok(a));
        }
    }

    #[test]
    fn an_empty_one_says_what_it_needs_from_the_top() {
        let mut form = Form::empty(Some(Path::new("/code/arakun")), NOW);
        let why = |form: &Form| form.automation(&projects(), NOW).unwrap_err().describe();
        assert_eq!(form.when, When::ByHand);
        assert_eq!(why(&form), "Give it a name");
        form.name = "Tidy".into();
        assert_eq!(why(&form), "Step 1 is empty");
        form.steps[0].text = "Tidy up".into();
        assert!(form.automation(&projects(), NOW).is_ok());

        form.set_when(When::Event);
        assert_eq!(why(&form), "Choose what it waits for");
        form.name.clear();
        assert_eq!(why(&form), "Give it a name");
    }

    #[test]
    fn a_schedules_fields_are_checked() {
        let mut form = Form::empty(Some(Path::new("/code/arakun")), NOW);
        form.set_when(When::Schedule);
        let mut problem = |every, set: fn(&mut Form)| {
            form.set_every(every);
            set(&mut form);
            form.trigger(None).err()
        };
        assert_eq!(
            problem(Every::Day, |f| f.time = "25:00".into()),
            Some(Problem::NoTime)
        );
        assert_eq!(problem(Every::Day, |f| f.time = "9:30".into()), None);
        assert_eq!(
            problem(Every::Minutes, |f| f.minutes = "0".into()),
            Some(Problem::NoCount)
        );
        assert_eq!(
            problem(Every::Hours, |f| f.minute = "60".into()),
            Some(Problem::NoMinute)
        );
        // Every two hours has no minute to get wrong.
        assert_eq!(problem(Every::Hours, |f| f.hours = "2".into()), None);
        assert_eq!(
            problem(Every::Month, |f| f.month_day = "32".into()),
            Some(Problem::NoDayOfMonth)
        );
        assert_eq!(
            problem(Every::Once, |f| f.date = "2027-02-30".into()),
            Some(Problem::NoDate)
        );
        assert_eq!(problem(Every::Once, |f| f.date = "2027-02-28".into()), None);
    }

    #[test]
    fn a_moment_that_was_missed_still_comes_unless_the_person_says_otherwise() {
        let mut form = Form::empty(Some(Path::new("/code/arakun")), NOW);
        form.name = "Ring".into();
        form.steps[0].text = "Ring".into();
        form.set_when(When::Schedule);
        let missed = |f: &Form| f.automation(&projects(), NOW).unwrap().if_missed;
        assert_eq!(missed(&form), IfMissed::Skip);
        form.set_every(Every::Once);
        assert_eq!(missed(&form), IfMissed::RunOnce);
        form.set_place(Place::Server("a1".into()));
        assert_eq!(missed(&form), IfMissed::RunOnce, "a server's too");
        form.set_every(Every::Day);
        assert_eq!(missed(&form), IfMissed::Skip);

        form.set_if_missed(IfMissed::Skip);
        form.set_every(Every::Once);
        assert_eq!(missed(&form), IfMissed::Skip, "chosen under More");
        // It stays chosen once it is saved.
        let old = form.automation(&projects(), NOW).unwrap();
        assert_eq!(missed(&Form::from_automation(&old, NOW)), IfMissed::Skip);
        form.set_if_missed(IfMissed::RunOnce);
        form.set_every(Every::Day);
        assert_eq!(missed(&form), IfMissed::RunOnce);
    }

    #[test]
    fn a_moment_that_passed_can_not_be_saved() {
        let mut form = Form::empty(Some(Path::new("/code/arakun")), NOW);
        form.name = "Ring".into();
        form.steps[0].text = "Ring".into();
        form.set_when(When::Schedule);
        form.set_every(Every::Once);
        assert_eq!(form.repeat, Repeat::Once);
        assert!(
            form.automation(&projects(), NOW).is_ok(),
            "tomorrow by default"
        );
        form.date = "2020-01-01".into();
        assert_eq!(form.automation(&projects(), NOW), Err(Problem::Past));
        // One that rang already can still get another name.
        let mut old = saved(Trigger::At {
            at: NOW / 60 * 60 - 60,
        });
        old.ends = None;
        let form = Form::from_automation(&old, NOW);
        assert!(form.automation(&projects(), NOW).is_ok());
    }

    #[test]
    fn a_pull_request_trigger_needs_its_number_and_a_repository() {
        let mut form = Form::empty(Some(Path::new("/code/arakun")), NOW);
        form.name = "Ship".into();
        form.steps[0].text = "Ship".into();
        form.set_when(When::Event);
        form.set_event(Happening::ChecksPass);
        assert_eq!(form.trigger(Some("a/b")), Err(Problem::NoNumber));
        form.number = "#64".into();
        assert_eq!(form.trigger(None), Err(Problem::NoRepository));
        let trigger = Trigger::PrChecksPass {
            repo: repo(),
            number: 64,
        };
        assert_eq!(form.automation(&projects(), NOW).unwrap().trigger, trigger);
        // Another project watches its own repository.
        form.set_project(Path::new("/code/web"));
        let a = form.automation(&projects(), NOW).unwrap();
        assert_eq!(a.trigger.pull(), Some(("acme/web", 64)));
    }

    #[test]
    fn an_agent_started_by_an_event_stays_out_of_the_main_checkout() {
        let mut form = Form::empty(Some(Path::new("/code/arakun")), NOW);
        assert_eq!(form.runs_in, RunsIn::Main);
        form.set_when(When::Event);
        form.set_event(Happening::ChecksFail);
        assert_eq!(form.runs_in, RunsIn::PullRequest);
        form.set_event(Happening::CiFails);
        assert_eq!(form.runs_in, RunsIn::NewEachTime);
        form.set_kind(0, Kind::Command);
        assert_eq!(form.runs_in, RunsIn::Main);
        // What the person chose stays, as long as it can.
        form.set_kind(0, Kind::Agent);
        form.runs_in = RunsIn::Main;
        form.place_chosen = true;
        form.set_event(Happening::Opened);
        assert_eq!(form.runs_in, RunsIn::Main);
        form.runs_in = RunsIn::PullRequest;
        form.set_event(Happening::Commits);
        assert_eq!(form.runs_in, RunsIn::NewEachTime);
    }

    #[test]
    fn it_repeats_as_the_trigger_allows() {
        let mut form = Form::empty(None, NOW);
        form.set_when(When::Event);
        form.set_event(Happening::CiFails);
        assert_eq!(form.repeat, Repeat::EveryTime);
        assert_eq!(form.repeats().len(), 2);
        assert_eq!(form.branch, "main");
        form.repeat = Repeat::Once;
        form.set_event(Happening::Merged);
        assert_eq!(form.repeat, Repeat::Once);
        form.set_event(Happening::Opened);
        assert_eq!(form.repeat, Repeat::EveryTime);
        assert!(!form.can_merge());
        form.set_event(Happening::ChecksPass);
        assert!(form.can_merge());
    }

    #[test]
    fn steps_come_and_go_down_to_one() {
        let mut form = Form::empty(None, NOW);
        form.add_step();
        form.add_step();
        let keys: Vec<u64> = form.steps.iter().map(|s| s.key).collect();
        assert_eq!(keys, [0, 1, 2]);
        form.remove_step(1);
        form.add_step();
        let keys: Vec<u64> = form.steps.iter().map(|s| s.key).collect();
        assert_eq!(keys, [0, 2, 3], "a key is never given again");
        form.remove_step(0);
        form.remove_step(2);
        form.remove_step(3);
        assert_eq!(form.steps.len(), 1);
    }

    #[test]
    fn a_sentence_fills_in_the_fields() {
        let d = sentence::parse("when checks pass on #64, merge it", Some("a/b"), &[]).unwrap();
        let form = Form::from_draft(&d, Some(Path::new("/code/arakun")), NOW);
        assert_eq!(form.event, Some(Happening::ChecksPass));
        assert_eq!((form.number.as_str(), form.repeat), ("64", Repeat::Once));
        assert_eq!(form.steps[0].kind, Kind::Merge);
        assert!(matches!(form.ends, Ends::At(at) if at > NOW));
        let a = form.automation(&projects(), NOW).unwrap();
        // The sentence's repository is the one the person was in.
        assert_eq!(a.trigger.pull(), Some(("a/b", 64)));
    }

    #[test]
    fn a_sentence_fills_in_its_schedule_and_how_often() {
        let read = |text: &str| {
            let d = sentence::parse(text, Some("a/b"), &[]).unwrap();
            Form::from_draft(&d, Some(Path::new("/code/arakun")), NOW)
        };
        let form = read("Every weekday at 9, review yesterday's commits");
        assert_eq!(
            (form.when, form.repeat),
            (When::Schedule, Repeat::EveryTime)
        );
        let a = form.automation(&projects(), NOW).unwrap();
        assert_eq!(
            a.trigger,
            Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 })
        );

        let form = read("When someone opens a pull request, review it");
        assert_eq!(form.event, Some(Happening::Opened));
        assert_eq!(form.repeat, Repeat::EveryTime);

        // This one may stop after the first time, and only does when told to.
        let failed = |repeat| {
            let mut d = sentence::parse("when CI fails on main, fix it", Some("a/b"), &[]).unwrap();
            d.repeat = repeat;
            Form::from_draft(&d, None, NOW).repeat
        };
        assert_eq!(failed(Repeat::EveryTime), Repeat::EveryTime);
        assert_eq!(failed(Repeat::Once), Repeat::Once);

        let form = read("Every 2 minutes, run make check");
        assert_eq!(form.minutes, "2");
        assert_eq!(
            form.schedule_line(NOW).unwrap(),
            Invalid::TooOften.describe()
        );
        assert!(form.automation(&projects(), NOW).is_err());
    }

    #[test]
    fn a_copy_is_new_and_yours() {
        let a = saved(Trigger::ByHand);
        let copy = Form::copy_of(&a, NOW).automation(&projects(), NOW).unwrap();
        assert_eq!((copy.id, copy.made, copy.on), (0, 0, true));
        assert_eq!(copy.made_by, MadeBy::You);
        assert_eq!(copy.name, "Morning brief copy");
        assert_eq!(copy.steps, a.steps);
    }

    #[test]
    fn a_schedule_says_when_it_runs_next() {
        let a = saved(Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }));
        let mut form = Form::from_automation(&a, NOW);
        let line = form.schedule_line(NOW).unwrap();
        assert!(line.starts_with("Weekdays at 09:00 · next "), "{line}");
        form.days = Days::default();
        assert_eq!(form.schedule_line(NOW), None);
        form.set_every(Every::Minutes);
        form.minutes = "2".into();
        assert_eq!(
            form.schedule_line(NOW).unwrap(),
            "Every 5 minutes is the most often"
        );
    }
}
