//! Plans drawn natively from ```` ```plan ```` blocks in agent replies, and the
//! cards of ```` ```connect ```` blocks that ask to connect a service.
//!
//! A plan is JSON: a title, a range of dates, an optional goal with
//! milestones, and tasks with a date and an owner (the user, the agent or
//! both). It draws as a card: the range, the goal's bar, a calendar with a dot
//! per task, the tasks with a checkbox and an unfolding "how", and the services
//! to connect. Which tasks are checked off is kept per block ([`state`]), and
//! the next prompt tells the agent what changed (`ThreadView`).
//!
//! Connect never asks for a secret itself: the button hands the service to the
//! window ([`BlockAction::Connect`]), which signs in to a connector, opens the
//! Marketplace or asks the agent to request the key (`shell::connect`).

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, relative,
};
use serde::Deserialize;

use super::markdown::{self, Block, MdStyle, copy_button};
use crate::logos;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

/// Longest plan the calendar draws, in days.
const MAX_DAYS: i32 = 366;
/// Weeks the calendar shows at once; ‹ › page through longer plans.
const PAGE_WEEKS: i32 = 6;
/// Tasks the list shows before "Show all".
const SHORT_LIST: usize = 6;
/// Dots under a day of the calendar, at most.
const MAX_DOTS: usize = 3;

// ---------------------------------------------------------------------------
// Days

/// A calendar day, as days since 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(i32);

impl Day {
    pub fn from_ymd(y: i32, m: u32, d: u32) -> Option<Day> {
        if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
            return None;
        }
        // Howard Hinnant's `days_from_civil`.
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = m as i32;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i32 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some(Day(era * 146_097 + doe - 719_468))
    }

    /// `2026-12-08`, or the date part of an ISO 8601 stamp.
    pub fn parse(s: &str) -> Option<Day> {
        let s = s.trim();
        let date = s.get(..10)?;
        let rest = &s[10..];
        if !(rest.is_empty() || rest.starts_with(['T', ' '])) {
            return None;
        }
        let mut parts = date.split('-');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        if y.len() != 4 || m.len() != 2 || d.len() != 2 {
            return None;
        }
        Day::from_ymd(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
    }

    /// (year, month 1–12, day 1–31).
    pub fn ymd(self) -> (i32, u32, u32) {
        let z = self.0 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let y = yoe + era * 400 + i32::from(m <= 2);
        (y, m, d)
    }

    /// 0 is Monday, 6 Sunday.
    pub fn weekday(self) -> u32 {
        // 1970-01-01 was a Thursday.
        (self.0 + 3).rem_euclid(7) as u32
    }

    pub fn plus(self, days: i32) -> Day {
        Day(self.0 + days)
    }

    pub fn since(self, earlier: Day) -> i32 {
        self.0 - earlier.0
    }

    /// The Monday of its week.
    pub fn week_start(self) -> Day {
        self.plus(-(self.weekday() as i32))
    }

    /// Today on this computer's clock.
    pub fn today() -> Day {
        let now = crate::model::unix_now();
        crate::platform::local_time(now)
            .and_then(|t| Day::from_ymd(t.year, (t.month + 1) as u32, t.day as u32))
            .unwrap_or(Day((now / 86_400) as i32))
    }
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// "Dec 8".
fn short_date(d: Day) -> String {
    let (_, m, day) = d.ymd();
    t!("plan-date", month = MONTHS[m as usize - 1], day = day).to_string()
}

/// "Wed 9", or "Today".
fn task_date(d: Day, today: Day) -> String {
    if d == today {
        return t!("plan-today").to_string();
    }
    t!(
        "plan-weekday-date",
        weekday = WEEKDAYS[d.weekday() as usize],
        day = d.ymd().2
    )
    .to_string()
}

/// "Dec 2026".
fn month_year(d: Day) -> String {
    let (y, m, _) = d.ymd();
    t!("plan-month-year", month = MONTHS[m as usize - 1], year = y).to_string()
}

// ---------------------------------------------------------------------------
// Parsing

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    User,
    Agent,
    Both,
}

impl Owner {
    fn of(s: &str) -> Option<Owner> {
        match s.trim().to_ascii_lowercase().as_str() {
            "user" => Some(Owner::User),
            "agent" => Some(Owner::Agent),
            "both" => Some(Owner::Both),
            _ => None,
        }
    }

    fn has_user(self) -> bool {
        matches!(self, Owner::User | Owner::Both)
    }

    fn has_agent(self) -> bool {
        matches!(self, Owner::Agent | Owner::Both)
    }
}

fn user_color() -> Hsla {
    gpui::rgb(theme::CATEGORY[1]).into()
}

fn agent_color() -> Hsla {
    gpui::rgb(theme::CATEGORY[0]).into()
}

pub struct Milestone {
    pub date: Day,
    pub value: f64,
}

pub struct Goal {
    pub label: String,
    pub current: f64,
    pub target: f64,
    pub milestones: Vec<Milestone>,
}

pub struct Item {
    pub id: String,
    pub date: Day,
    pub owner: Owner,
    pub text: String,
    pub how: Option<String>,
    how_blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Connect {
    pub service: String,
    #[serde(default)]
    pub why: String,
}

pub struct Plan {
    pub title: String,
    pub from: Day,
    pub to: Day,
    pub goal: Option<Goal>,
    /// By date; tasks of one day keep the agent's order.
    pub items: Vec<Item>,
    pub connect: Vec<Connect>,
    /// A line for the footer, such as a routine.
    pub note: Option<String>,
}

#[derive(Deserialize)]
struct RawPlan {
    title: String,
    from: String,
    to: String,
    #[serde(default)]
    goal: Option<RawGoal>,
    #[serde(default)]
    items: Vec<RawItem>,
    #[serde(default)]
    connect: Vec<Connect>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
struct RawGoal {
    label: String,
    #[serde(default)]
    current: f64,
    target: f64,
    #[serde(default)]
    milestones: Vec<RawMilestone>,
}

#[derive(Deserialize)]
struct RawMilestone {
    date: String,
    value: f64,
}

#[derive(Deserialize)]
struct RawItem {
    #[serde(default)]
    id: Option<serde_json::Value>,
    date: String,
    owner: String,
    text: String,
    #[serde(default)]
    how: Option<String>,
}

/// The plan a ```plan block draws, or `None` to show it as code.
pub fn parse_plan(text: &str) -> Option<Plan> {
    let raw: RawPlan = serde_json::from_str(text.trim()).ok()?;
    let title = raw.title.trim().to_string();
    let (from, to) = (Day::parse(&raw.from)?, Day::parse(&raw.to)?);
    if title.is_empty() || to < from || to.since(from) > MAX_DAYS {
        return None;
    }
    let goal = match raw.goal {
        None => None,
        Some(g) => {
            if !(g.target.is_finite() && g.target > 0. && g.current.is_finite()) {
                return None;
            }
            let mut milestones = Vec::with_capacity(g.milestones.len());
            for m in g.milestones {
                if !m.value.is_finite() {
                    return None;
                }
                milestones.push(Milestone {
                    date: Day::parse(&m.date)?,
                    value: m.value,
                });
            }
            milestones.sort_by_key(|m| m.date);
            Some(Goal {
                label: g.label.trim().to_string(),
                current: g.current,
                target: g.target,
                milestones,
            })
        }
    };
    let mut items = Vec::with_capacity(raw.items.len());
    let mut ids = HashSet::new();
    for (n, it) in raw.items.into_iter().enumerate() {
        // The checkbox is saved by id: without one, the task's place stands in.
        let id = match it.id {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            None | Some(serde_json::Value::Null) => format!("#{}", n + 1),
            Some(_) => return None,
        };
        let text = it.text.trim().to_string();
        if text.is_empty() || !ids.insert(id.clone()) {
            return None;
        }
        let how = it
            .how
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty());
        items.push(Item {
            id,
            date: Day::parse(&it.date)?,
            owner: Owner::of(&it.owner)?,
            text,
            how_blocks: how.as_deref().map(markdown::parse).unwrap_or_default(),
            how,
        });
    }
    if items.is_empty() && goal.is_none() {
        return None;
    }
    items.sort_by_key(|i| i.date);
    let connect = clean_connect(raw.connect)?;
    Some(Plan {
        title,
        from,
        to,
        goal,
        items,
        connect,
        note: raw
            .note
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
    })
}

/// The services a ```connect block asks for: a list, or one on its own.
pub fn parse_connect(text: &str) -> Option<Vec<Connect>> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        List(Vec<Connect>),
        One(Connect),
        Wrapped { connect: Vec<Connect> },
    }
    let list = match serde_json::from_str::<Raw>(text.trim()).ok()? {
        Raw::List(l) | Raw::Wrapped { connect: l } => l,
        Raw::One(c) => vec![c],
    };
    clean_connect(list).filter(|l| !l.is_empty())
}

fn clean_connect(list: Vec<Connect>) -> Option<Vec<Connect>> {
    let mut out: Vec<Connect> = Vec::with_capacity(list.len());
    for c in list {
        let service = c.service.trim().to_string();
        if service.is_empty() {
            return None;
        }
        if out.iter().any(|o| o.service.eq_ignore_ascii_case(&service)) {
            continue;
        }
        out.push(Connect {
            service,
            why: c.why.trim().to_string(),
        });
    }
    Some(out)
}

impl Plan {
    /// Where `d` falls between the first and last day, 0 to 1.
    fn at(&self, d: Day) -> f32 {
        let span = self.to.since(self.from).max(1) as f32;
        (d.since(self.from) as f32 / span).clamp(0., 1.)
    }

    fn milestone_on(&self, d: Day) -> bool {
        self.goal
            .as_ref()
            .is_some_and(|g| g.milestones.iter().any(|m| m.date == d))
    }
}

fn fmt_value(v: f64) -> String {
    if v.fract() == 0. && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:.1}")
    }
}

// ---------------------------------------------------------------------------
// What a click asks of the chat

/// What a block asks of the chat around it.
pub enum BlockAction {
    /// A task was checked or unchecked; `before` is what was checked off before.
    Toggled {
        block: String,
        title: String,
        before: BTreeSet<String>,
    },
    /// Connect on a service's card.
    Connect { service: String },
}

pub type OnAction = dyn Fn(BlockAction, &mut Window, &mut App);

/// The chat a block is drawn in. Without one (text other people wrote) a plan
/// draws read-only and its cards have no Connect.
#[derive(Clone)]
pub struct BlockHost {
    /// The message, unique and stable across restarts: `<session>/<entry>`.
    pub scope: String,
    pub on: Rc<OnAction>,
}

/// The key a block's checkboxes are saved under: its message and its text, so
/// a rewound and rewritten message starts with nothing checked.
pub fn block_key(scope: &str, source: &str) -> String {
    // FNV-1a: the key has to stay the same across builds.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in source.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{scope}/{h:016x}")
}

/// The note the next prompt carries after the user checked tasks on or off,
/// or `None` when they ended where they were.
// l10n: what the agent is told, in its prompt.
pub fn change_note(
    title: &str,
    before: &BTreeSet<String>,
    after: &BTreeSet<String>,
) -> Option<String> {
    let done: Vec<&str> = after.difference(before).map(String::as_str).collect();
    let undone: Vec<&str> = before.difference(after).map(String::as_str).collect();
    let mut parts = Vec::new();
    if !done.is_empty() {
        parts.push(format!("marked done: {}", done.join(", "))); // l10n: what the agent is told.
    }
    if !undone.is_empty() {
        parts.push(format!("marked not done: {}", undone.join(", "))); // l10n: what the agent is told.
    }
    if parts.is_empty() {
        return None;
    }
    let parts = parts.join("; ");
    Some(format!("(In the plan \"{title}\" the user {parts})")) // l10n: what the agent is told.
}

// ---------------------------------------------------------------------------
// Rendering

#[derive(Default)]
struct Ui {
    /// The day clicked in the calendar: the list shows only its tasks.
    day: Option<Day>,
    page: i32,
    open: HashSet<String>,
    all: bool,
}

pub fn render_plan(
    ix: usize,
    plan: Rc<Plan>,
    source: SharedString,
    host: Option<BlockHost>,
) -> AnyElement {
    PlanCard {
        ix,
        plan,
        source,
        host,
    }
    .into_any_element()
}

pub fn render_connect(ix: usize, list: &[Connect], host: Option<&BlockHost>) -> AnyElement {
    div()
        .id(("connect", ix))
        .child(connect_row(list, host))
        .into_any_element()
}

#[derive(IntoElement)]
struct PlanCard {
    ix: usize,
    plan: Rc<Plan>,
    source: SharedString,
    host: Option<BlockHost>,
}

impl RenderOnce for PlanCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = window.use_keyed_state(("plan-ui", self.ix), cx, |_, _| Ui::default());
        let key = self
            .host
            .as_ref()
            .map(|h| block_key(&h.scope, &self.source));
        let done = key.as_deref().map(state::done).unwrap_or_default();
        let today = Day::today();
        let p = &self.plan;
        let total = p.items.len();
        let checked = p.items.iter().filter(|i| done.contains(&i.id)).count();
        let (filter, all) = {
            let u = ui.read(cx);
            (u.day, u.all)
        };
        let shown: Vec<&Item> = p
            .items
            .iter()
            .filter(|i| filter.is_none_or(|d| i.date == d))
            .collect();
        let cut = filter.is_none() && !all && shown.len() > SHORT_LIST;
        let ctx = Ctx {
            plan: p.clone(),
            ui: ui.clone(),
            done: Rc::new(done),
            key,
            host: self.host.clone(),
            today,
        };

        div()
            .id(("plan", self.ix))
            .role(Role::Group)
            .aria_label(SharedString::from(p.title.clone()))
            .flex()
            .flex_col()
            .min_w_0()
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .overflow_hidden()
            .child(header(p, self.ix, self.source.clone()))
            .when_some(p.goal.as_ref(), |d, g| d.child(goal_row(p, g)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .min_w_0()
                    .child(ctx.calendar(cx))
                    .child(ctx.list(&shown, cut, cx)),
            )
            .when(!p.connect.is_empty(), |d| {
                d.child(
                    div()
                        .p(ui::sp(16.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .child(connect_row(&p.connect, self.host.as_ref())),
                )
            })
            .child(ctx.footer(checked, total, cut))
    }
}

fn header(p: &Plan, ix: usize, source: SharedString) -> impl IntoElement {
    let days = p.to.since(p.from);
    let range = t!(
        "plan-range",
        from = short_date(p.from),
        to = short_date(p.to),
        count = days
    );
    div()
        .flex()
        .items_center()
        .gap(ui::sp(12.))
        .min_h(px(44.))
        .pl(ui::sp(16.))
        .pr(ui::sp(8.))
        .py(ui::sp(8.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(ui::sp(12.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .ty(Type::Heading)
                        .text_color(theme::text())
                        .child(p.title.clone()),
                )
                .child(
                    div()
                        .ty(Type::Mono)
                        .text_color(theme::text_subtle())
                        .child(range),
                ),
        )
        .child(ui::tag(t!("plan-tag"), ui::Tone::Neutral))
        .child(copy_button(("plan-copy", ix), source))
}

fn goal_row(p: &Plan, g: &Goal) -> impl IntoElement {
    let fill = (g.current / g.target).clamp(0., 1.) as f32;
    let ticks = g.milestones.iter().map(|m| (p.at(m.date), m));
    div()
        .flex()
        .items_center()
        .gap(ui::sp(24.))
        .px(ui::sp(16.))
        .pt(ui::sp(12.))
        .pb(ui::sp(16.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(
                    div()
                        .ty(Type::Subtitle)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(format!(
                            "{} / {}",
                            fmt_value(g.current),
                            fmt_value(g.target)
                        )),
                )
                .when(!g.label.is_empty(), |d| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(g.label.clone()),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(160.))
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .child(
                    div()
                        .relative()
                        .h(px(6.))
                        .rounded(ui::rad(3.))
                        .bg(theme::fill_selected())
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(relative(fill))
                                .rounded(ui::rad(3.))
                                .bg(theme::accent()),
                        )
                        .children(ticks.clone().map(|(at, _)| {
                            div()
                                .absolute()
                                .top(px(-4.))
                                .left(relative(at))
                                .ml(px(-1.))
                                .w(px(2.))
                                .h(px(14.))
                                .rounded(ui::rad(1.))
                                .bg(theme::border_strong())
                        })),
                )
                .child(div().relative().h(px(16.)).children(ticks.map(|(at, m)| {
                    let label = div()
                        .absolute()
                        .top_0()
                        .ty(Type::Caption)
                        .whitespace_nowrap()
                        .text_color(theme::text_subtle())
                        .child(format!("{} · {}", short_date(m.date), fmt_value(m.value)));
                    // Near the end the label hangs left of its tick, so it stays inside.
                    if at > 0.8 {
                        label.right(relative(1. - at))
                    } else {
                        label.left(relative(at))
                    }
                }))),
        )
}

struct Ctx {
    plan: Rc<Plan>,
    ui: gpui::Entity<Ui>,
    done: Rc<BTreeSet<String>>,
    key: Option<String>,
    host: Option<BlockHost>,
    today: Day,
}

impl Ctx {
    fn calendar(&self, cx: &App) -> impl IntoElement {
        let p = &self.plan;
        let first = p.from.week_start();
        let weeks = p.to.week_start().since(first) / 7 + 1;
        let pages = (weeks + PAGE_WEEKS - 1) / PAGE_WEEKS;
        let page = self.ui.read(cx).page.clamp(0, pages - 1);
        let start = first.plus(page * PAGE_WEEKS * 7);
        let rows = (weeks - page * PAGE_WEEKS).min(PAGE_WEEKS);
        let end = start.plus(rows * 7 - 1);
        let (lo, hi) = (start.max(p.from), end.min(p.to));
        let months = if month_year(lo) == month_year(hi) {
            month_year(lo)
        } else {
            format!("{} – {}", month_year(lo), month_year(hi))
        };
        let selected = self.ui.read(cx).day;
        let nav = |id: &'static str, name: &'static str, label: SharedString, to: i32| {
            let ui = self.ui.clone();
            let on = to >= 0 && to < pages;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(ui::rad(ui::RADIUS_SM))
                .when(on, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(theme::fill_hover()))
                        // action: none, pages this block's calendar.
                        .on_click(move |_, _, cx| {
                            ui.update(cx, |u, cx| {
                                u.page = to;
                                cx.notify();
                            })
                        })
                })
                .child(icon(name, 14.).text_color(if on {
                    theme::text_muted()
                } else {
                    theme::text_faint()
                }))
        };

        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .flex_none()
            .w(px(280.))
            .p(ui::sp(16.))
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .ty(Type::Overline)
                            .text_color(theme::text_subtle())
                            .child(months.to_uppercase()),
                    )
                    .when(pages > 1, |d| {
                        d.child(nav(
                            "plan-prev",
                            "arrow-left01",
                            t!("plan-earlier-weeks"),
                            page - 1,
                        ))
                        .child(nav(
                            "plan-next",
                            "arrow-right01",
                            t!("plan-later-weeks"),
                            page + 1,
                        ))
                    }),
            )
            .child(div().flex().children(WEEKDAYS.iter().map(|w| {
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(t!("plan-weekday-initial", weekday = *w))
            })))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(2.))
                    .children((0..rows).map(|r| {
                        div().flex().gap(ui::sp(2.)).children(
                            (0..7).map(|c| self.day_cell(start.plus(r * 7 + c), selected)),
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap(ui::sp(12.))
                    .pt(ui::sp(4.))
                    .child(ui::legend(t!("plan-owner-user"), user_color()))
                    .child(ui::legend(t!("plan-owner-agent"), agent_color())),
            )
    }

    fn day_cell(&self, d: Day, selected: Option<Day>) -> impl IntoElement {
        let p = &self.plan;
        let inside = d >= p.from && d <= p.to;
        let today = d == self.today;
        let milestone = p.milestone_on(d);
        let picked = selected == Some(d);
        let tasks: Vec<&Item> = p.items.iter().filter(|i| i.date == d).collect();
        let mut dots: Vec<(Hsla, bool)> = Vec::new();
        for i in &tasks {
            let done = self.done.contains(&i.id);
            if i.owner.has_user() {
                dots.push((user_color(), done));
            }
            if i.owner.has_agent() {
                dots.push((agent_color(), done));
            }
        }
        dots.truncate(MAX_DOTS);
        let label = t!("plan-day-label", date = short_date(d), count = tasks.len());
        let ui = self.ui.clone();
        let color = if !inside {
            theme::text_faint()
        } else if milestone {
            theme::accent()
        } else if today || picked {
            theme::text()
        } else {
            theme::text_muted()
        };
        div()
            .id(("plan-day", d.0 as u64))
            .role(Role::Button)
            .aria_label(label)
            .aria_toggled(ui::toggled(picked))
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(ui::sp(2.))
            .h(px(34.))
            .rounded(ui::rad(ui::RADIUS))
            .ty(Type::Mono)
            .text_color(color)
            .when(milestone && inside, |s| s.bg(theme::accent().opacity(0.16)))
            .when(picked, |s| s.bg(theme::fill_selected()))
            .when(today, |s| s.border(px(1.5)).border_color(theme::accent()))
            .when(inside, |s| {
                s.cursor_pointer()
                    .hover(|s| s.bg(theme::fill_hover()))
                    // action: none, picks a day in this block's calendar.
                    .on_click(move |_, _, cx| {
                        ui.update(cx, |u, cx| {
                            u.day = if u.day == Some(d) { None } else { Some(d) };
                            cx.notify();
                        })
                    })
            })
            .child(d.ymd().2.to_string())
            .child(
                div()
                    .flex()
                    .gap(ui::sp(2.))
                    .h(px(4.))
                    .children(dots.into_iter().map(|(c, done)| {
                        div()
                            .size(px(4.))
                            .rounded_full()
                            .bg(if done { c.opacity(0.35) } else { c })
                    })),
            )
    }

    fn list(&self, shown: &[&Item], cut: bool, cx: &App) -> impl IntoElement {
        let u = self.ui.read(cx);
        let week = self.today.week_start();
        let next_week = week.plus(7);
        let group = |i: &Item| {
            if u.day.is_some() {
                0
            } else if i.date < week {
                1
            } else if i.date < next_week {
                2
            } else {
                3
            }
        };
        let visible = if cut { &shown[..SHORT_LIST] } else { shown };
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut last = None;
        for (n, item) in visible.iter().enumerate() {
            let g = group(item);
            if last != Some(g) {
                last = Some(g);
                let title = match g {
                    0 => u.day.map(short_date).unwrap_or_default().into(),
                    1 => t!("plan-group-earlier"),
                    2 => t!("plan-group-this-week"),
                    _ => t!("plan-group-later"),
                };
                rows.push(self.section(title, g == 0).into_any_element());
            }
            rows.push(
                self.row(n, item, u.open.contains(&item.id))
                    .into_any_element(),
            );
        }
        if visible.is_empty() {
            rows.push(
                div()
                    .py(ui::sp(8.))
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .child(t!("plan-day-empty"))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(260.))
            .px(ui::sp(16.))
            .pt(ui::sp(8.))
            .pb(ui::sp(12.))
            .children(rows)
    }

    fn section(&self, title: SharedString, filtered: bool) -> impl IntoElement {
        let ui = self.ui.clone();
        div()
            .flex()
            .items_center()
            .pt(ui::sp(12.))
            .pb(ui::sp(2.))
            .child(
                div()
                    .flex_1()
                    .ty(Type::Overline)
                    .text_color(theme::text_subtle())
                    .child(title.to_uppercase()),
            )
            .when(filtered, |d| {
                d.child(
                    ui::button(
                        "plan-clear-day",
                        t!("plan-show-every-day"),
                        ButtonKind::Ghost,
                        true,
                    )
                    // action: none, shows every day again in this block.
                    .on_click(move |_, _, cx| {
                        ui.update(cx, |u, cx| {
                            u.day = None;
                            cx.notify();
                        })
                    }),
                )
            })
    }

    fn row(&self, n: usize, item: &Item, open: bool) -> impl IntoElement {
        let done = self.done.contains(&item.id);
        let can_check = self.key.is_some();
        let toggle = self.key.clone().zip(self.host.clone()).map(|(key, host)| {
            let id = item.id.clone();
            let before = (*self.done).clone();
            let title = self.plan.title.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                state::set(&key, &id, !before.contains(&id));
                (host.on)(
                    BlockAction::Toggled {
                        block: key.clone(),
                        title: title.clone(),
                        before: before.clone(),
                    },
                    window,
                    cx,
                );
                window.refresh();
            }
        });
        let has_how = item.how.is_some();
        let ui = self.ui.clone();
        let item_id = item.id.clone();
        let chips = [
            (item.owner.has_user(), t!("plan-owner-user"), user_color()),
            (
                item.owner.has_agent(),
                t!("plan-owner-agent"),
                agent_color(),
            ),
        ];
        div()
            .id(("plan-item", n))
            .flex()
            .flex_col()
            .py(ui::sp(8.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .id(("plan-item-head", n))
                    .flex()
                    .items_start()
                    .gap(ui::sp(12.))
                    .when(has_how, |d| {
                        d.role(Role::Button)
                            .aria_label(SharedString::from(item.text.clone()))
                            .aria_expanded(open)
                            .cursor_pointer()
                            // action: none, unfolds this task's steps.
                            .on_click(move |_, _, cx| {
                                ui.update(cx, |u, cx| {
                                    if !u.open.remove(&item_id) {
                                        u.open.insert(item_id.clone());
                                    }
                                    cx.notify();
                                })
                            })
                    })
                    .child(
                        div()
                            .id(("plan-check", n))
                            .role(Role::CheckBox)
                            .aria_label(SharedString::from(item.text.clone()))
                            .aria_toggled(ui::toggled(done))
                            .mt(px(3.))
                            // action: none, checks a task off in this block; its chat hears through `BlockHost`.
                            .when_some(toggle, |d, f| d.cursor_pointer().on_click(f))
                            .when(!can_check, |d| d.opacity(0.6))
                            .child(ui::check_box(done)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(ui::sp(6.))
                            .gap_y(ui::sp(2.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .ty(Type::Body)
                                    .text_color(if done {
                                        theme::text_subtle()
                                    } else {
                                        theme::text()
                                    })
                                    .when(done, |d| d.line_through())
                                    .child(item.text.clone()),
                            )
                            .children(
                                chips
                                    .into_iter()
                                    .filter(|(on, ..)| *on)
                                    .map(|(_, name, color)| ui::tag(name, color)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(4.))
                            .flex_none()
                            .mt(px(2.))
                            .ty(Type::Mono)
                            .text_color(theme::text_subtle())
                            .child(task_date(item.date, self.today))
                            .when(has_how, |d| {
                                d.child(
                                    icon(if open { "arrow-up01" } else { "arrow-down01" }, 12.)
                                        .text_color(theme::text_subtle()),
                                )
                            }),
                    ),
            )
            .when(open && has_how, |d| {
                d.child(
                    div()
                        .mt(ui::sp(6.))
                        .ml(px(26.))
                        .px(ui::sp(12.))
                        .py(ui::sp(8.))
                        .rounded(ui::rad(ui::RADIUS))
                        .border_1()
                        .border_color(theme::border_subtle())
                        .bg(theme::fill_raised())
                        .child(markdown::render_untrusted(
                            ElementId::Name(format!("plan-how-{n}").into()),
                            &item.how_blocks,
                            MdStyle::muted(),
                        )),
                )
            })
    }

    fn footer(&self, checked: usize, total: usize, cut: bool) -> impl IntoElement {
        let mut line = t!("plan-done-count", done = checked, count = total).to_string();
        if let Some(note) = &self.plan.note {
            line.push_str(" · ");
            line.push_str(note);
        }
        let ui = self.ui.clone();
        div()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .min_h(px(36.))
            .px(ui::sp(16.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .ty(Type::Mono)
            .text_color(theme::text_subtle())
            .child(div().flex_1().min_w_0().child(line))
            .when(cut, |d| {
                d.child(
                    ui::button(
                        "plan-show-all",
                        t!("plan-show-all", count = total),
                        ButtonKind::Ghost,
                        true,
                    )
                    // action: none, shows every task of this block.
                    .on_click(move |_, _, cx| {
                        ui.update(cx, |u, cx| {
                            u.all = true;
                            cx.notify();
                        })
                    }),
                )
            })
    }
}

fn connect_row(list: &[Connect], host: Option<&BlockHost>) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .gap(ui::sp(12.))
        .children(list.iter().enumerate().map(|(n, c)| {
            let on = host.cloned().map(|h| {
                let service = c.service.clone();
                move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                    (h.on)(
                        BlockAction::Connect {
                            service: service.clone(),
                        },
                        window,
                        cx,
                    )
                }
            });
            div()
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .flex_1()
                .min_w(px(240.))
                .p(ui::sp(12.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border_subtle())
                .bg(theme::fill_raised())
                .child(logos::tile(logos::mark(&c.service, ""), 32.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .ty(Type::Label)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child(c.service.clone()),
                        )
                        .when(!c.why.is_empty(), |d| {
                            d.child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_muted())
                                    .child(c.why.clone()),
                            )
                        }),
                )
                .when_some(on, |d, on| {
                    d.child(
                        ui::button(
                            ("plan-connect", n),
                            t!("plan-connect"),
                            ButtonKind::Primary,
                            true,
                        )
                        .aria_label(t!("plan-connect-service", service = c.service.clone()))
                        // action: none, hands the service to the chat around the block, which runs the window's search.
                        .on_click(on),
                    )
                })
        }))
}

// ---------------------------------------------------------------------------
// What is checked off

/// Which tasks of each plan are checked off, saved in `plans.json` so they
/// survive a restart.
pub mod state {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{LazyLock, Mutex};

    use serde::{Deserialize, Serialize};

    #[derive(Default, Serialize, Deserialize, PartialEq, Debug)]
    pub struct Store {
        /// Block key ([`super::block_key`]) to the ids checked off.
        #[serde(default)]
        pub blocks: BTreeMap<String, BTreeSet<String>>,
    }

    impl Store {
        pub fn done(&self, key: &str) -> BTreeSet<String> {
            self.blocks.get(key).cloned().unwrap_or_default()
        }

        /// Checks `item` on or off; whether that changed anything.
        pub fn set(&mut self, key: &str, item: &str, on: bool) -> bool {
            let changed = if on {
                self.blocks
                    .entry(key.to_string())
                    .or_default()
                    .insert(item.to_string())
            } else {
                self.blocks.get_mut(key).is_some_and(|s| s.remove(item))
            };
            // A block with nothing checked leaves no line behind.
            self.blocks.retain(|_, s| !s.is_empty());
            changed
        }
    }

    static FILE: crate::stored::File<Store> = crate::stored::File::new(
        || crate::paths::store(crate::paths::PLANS),
        crate::stored::Keep::Yes,
        false,
    );
    static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(FILE.load()));

    pub fn done(key: &str) -> BTreeSet<String> {
        STORE.lock().map(|s| s.done(key)).unwrap_or_default()
    }

    pub fn set(key: &str, item: &str, on: bool) {
        let Ok(mut s) = STORE.lock() else {
            return;
        };
        if s.set(key, item, on) {
            FILE.save_soon(&s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = r#"{
        "title": "Habitae charging",
        "from": "2026-12-08", "to": "2027-01-08",
        "goal": {"label": "advisors paying", "current": 0, "target": 10,
                 "milestones": [{"date": "2027-01-08", "value": 10}, {"date": "2026-12-22", "value": 2}]},
        "items": [
            {"id": "keys", "date": "2026-12-09", "owner": "user", "text": "didit production keys",
             "how": "1. open didit\n2. copy the key"},
            {"id": "prs", "date": "2026-12-08", "owner": "agent", "text": "land PRs #1 and #2"},
            {"id": "domain", "date": "2026-12-19", "owner": "both", "text": "switch the domain"}
        ],
        "connect": [{"service": "Stripe", "why": "to read MRR"}],
        "note": "review on Sundays"
    }"#;

    #[test]
    fn days_round_trip() {
        let d = Day::parse("2026-12-08").unwrap();
        assert_eq!(d.ymd(), (2026, 12, 8));
        // A Tuesday.
        assert_eq!(d.weekday(), 1);
        assert_eq!(d.week_start().ymd(), (2026, 12, 7));
        assert_eq!(Day::parse("2027-01-08").unwrap().since(d), 31);
        assert_eq!(Day::parse("1970-01-01"), Some(Day(0)));
        assert_eq!(Day::parse("2028-02-29").unwrap().ymd(), (2028, 2, 29));
        assert_eq!(Day::parse("2026-12-08T10:00:00Z"), Some(d));
        for bad in [
            "2027-02-29",
            "2026-13-01",
            "2026-12-00",
            "12/08/2026",
            "2026-1-8",
            "2026-12-081",
            "",
        ] {
            assert_eq!(Day::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn parses_a_plan() {
        let p = parse_plan(PLAN).unwrap();
        assert_eq!(p.title, "Habitae charging");
        assert_eq!(p.to.since(p.from), 31);
        // Tasks by date, milestones by date.
        let ids: Vec<&str> = p.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["prs", "keys", "domain"]);
        assert_eq!(p.items[2].owner, Owner::Both);
        assert!(p.items[1].how.is_some() && !p.items[1].how_blocks.is_empty());
        let g = p.goal.as_ref().unwrap();
        assert_eq!(g.milestones[0].date, Day::parse("2026-12-22").unwrap());
        assert!(p.milestone_on(Day::parse("2027-01-08").unwrap()));
        assert_eq!(p.at(p.to), 1.);
        assert_eq!(p.connect[0].service, "Stripe");
        assert_eq!(p.note.as_deref(), Some("review on Sundays"));
    }

    #[test]
    fn a_plan_without_a_goal() {
        let p = parse_plan(
            r#"{"title": "Move", "from": "2026-12-01", "to": "2026-12-03",
                "items": [{"date": "2026-12-02", "owner": "user", "text": "pack"},
                          {"id": 7, "date": "2026-12-03", "owner": "agent", "text": "book"}]}"#,
        )
        .unwrap();
        assert!(p.goal.is_none() && p.connect.is_empty());
        // Without an id the task's place stands in.
        assert_eq!(p.items[0].id, "#1");
        assert_eq!(p.items[1].id, "7");
    }

    #[test]
    fn what_is_not_a_plan_stays_code() {
        let cases = [
            "not json",
            r#"{"title": "x", "from": "2026-12-01", "to": "2026-12-03"}"#,
            r#"{"title": "", "from": "2026-12-01", "to": "2026-12-03", "items": [{"date": "2026-12-02", "owner": "user", "text": "a"}]}"#,
            r#"{"title": "x", "from": "2026-12-05", "to": "2026-12-03", "items": [{"date": "2026-12-04", "owner": "user", "text": "a"}]}"#,
            r#"{"title": "x", "from": "2026-12-01", "to": "2028-12-03", "items": [{"date": "2026-12-04", "owner": "user", "text": "a"}]}"#,
            r#"{"title": "x", "from": "2026-12-01", "to": "2026-12-03", "items": [{"date": "Dec 2", "owner": "user", "text": "a"}]}"#,
            r#"{"title": "x", "from": "2026-12-01", "to": "2026-12-03", "items": [{"date": "2026-12-02", "owner": "team", "text": "a"}]}"#,
            r#"{"title": "x", "from": "2026-12-01", "to": "2026-12-03", "items": [{"id": "a", "date": "2026-12-02", "owner": "user", "text": "a"}, {"id": "a", "date": "2026-12-03", "owner": "user", "text": "b"}]}"#,
            r#"{"title": "x", "from": "2026-12-01", "to": "2026-12-03", "goal": {"label": "g", "target": 0}}"#,
        ];
        for c in cases {
            assert!(parse_plan(c).is_none(), "{c}");
        }
    }

    #[test]
    fn connect_blocks() {
        let one = parse_connect(r#"{"service": "Stripe", "why": "MRR"}"#).unwrap();
        assert_eq!(
            one,
            [Connect {
                service: "Stripe".into(),
                why: "MRR".into()
            }]
        );
        let list = parse_connect(
            r#"[{"service": "Stripe"}, {"service": "stripe", "why": "again"}, {"service": "Didit", "why": "KYC"}]"#,
        )
        .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].why, "");
        assert!(parse_connect(r#"{"connect": [{"service": "Linear"}]}"#).is_some());
        assert!(parse_connect("[]").is_none());
        assert!(parse_connect(r#"[{"service": " "}]"#).is_none());
        assert!(parse_connect("Stripe").is_none());
    }

    #[test]
    fn keys_tell_blocks_apart() {
        assert_eq!(block_key("s/3", "a"), block_key("s/3", "a"));
        assert_ne!(block_key("s/3", "a"), block_key("s/3", "b"));
        assert_ne!(block_key("s/3", "a"), block_key("s/4", "a"));
        // The same across builds: it is saved.
        assert_eq!(block_key("s/1", ""), "s/1/cbf29ce484222325");
    }

    #[test]
    fn the_store_keeps_what_is_checked() {
        let mut s = state::Store::default();
        assert!(s.set("k", "a", true));
        assert!(!s.set("k", "a", true));
        assert!(s.set("k", "b", true));
        assert_eq!(s.done("k").len(), 2);
        assert!(s.done("other").is_empty());
        assert!(s.set("k", "a", false));
        assert!(!s.set("k", "zz", false));
        let saved = serde_json::to_string(&s).unwrap();
        let back: state::Store = serde_json::from_str(&saved).unwrap();
        assert_eq!(back, s);
        // Nothing checked: no entry left.
        s.set("k", "b", false);
        assert!(s.blocks.is_empty());
        assert_eq!(
            serde_json::from_str::<state::Store>("{}").unwrap(),
            state::Store::default()
        );
    }

    #[test]
    fn the_note_says_what_changed() {
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(
            change_note("Ship", &set(&["a"]), &set(&["b", "c"])).as_deref(),
            Some("(In the plan \"Ship\" the user marked done: b, c; marked not done: a)")
        );
        assert_eq!(
            change_note("Ship", &set(&[]), &set(&["didit"])).as_deref(),
            Some("(In the plan \"Ship\" the user marked done: didit)")
        );
        // Checked and unchecked again: nothing to tell.
        assert_eq!(change_note("Ship", &set(&["a"]), &set(&["a"])), None);
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release_as::<state::Store>("plans.json");
    }
}
