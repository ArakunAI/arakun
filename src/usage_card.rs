//! The usage card at the bottom of the rail, and the bars it shares with the
//! Usage tab.

use crate::ui::{Type, Typography as _};
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};

use crate::account::{self, Account, Bucket, UsageMode};
use crate::agent::AgentKind;
use crate::agent::plan::{PlanUsage, Seats};
use crate::t;
use crate::theme;
use crate::ui::{self, icon};

pub fn bar_color(pct: f32) -> Hsla {
    if pct >= 100. {
        theme::danger().into()
    } else if pct >= 70. {
        theme::warn().into()
    } else {
        theme::diff_add().into()
    }
}

pub fn bar(pct: f32, height: f32) -> impl IntoElement {
    let fill = (pct / 100.).clamp(0., 1.);
    div()
        .flex_1()
        .h(px(height))
        .rounded_full()
        .bg(theme::fill_selected())
        .child(
            div()
                .h_full()
                .rounded_full()
                .w(relative(fill))
                .when(fill > 0., |d| d.min_w(px(height)))
                .bg(bar_color(pct)),
        )
}

pub fn reset_label(b: &Bucket, now: u64) -> String {
    match b.window_end {
        Some(end) if end > now => {
            t!("usage-window-resets", when = account::when(end, now)).to_string()
        }
        _ => t!("usage-window-not-started").to_string(),
    }
}

/// A window's short name where rows are narrow, in the reader's language.
/// Core keeps its window names English because code matches on them, so the
/// known ones are translated here, as they show.
fn short_label(w: &crate::agent::plan::Window) -> String {
    match w.label.as_str() {
        "5-hour limit" => t!("usage-window-short-five-hour").to_string(), // l10n: core's name, matched
        "Weekly limit" => t!("usage-window-short-week").to_string(), // l10n: core's name, matched
        "Monthly limit" => t!("usage-window-short-month").to_string(), // l10n: core's name, matched
        "Daily limit" => t!("usage-window-short-day").to_string(),   // l10n: core's name, matched
        _ => w.short_label(),
    }
}

// ---- the rail's usage card ----------------------------------------------------

static RAIL_CLAUDE: AtomicBool = AtomicBool::new(true);
static RAIL_DROID: AtomicBool = AtomicBool::new(true);
static RAIL_OPENCODE: AtomicBool = AtomicBool::new(true);
static RAIL_DEVIN: AtomicBool = AtomicBool::new(true);

/// Whether the rail's usage card shows this provider. The Usage tab always
/// shows them all; the card is for a glance, so a plan that is used up or not
/// used can leave it. OpenCode shows its Go plan, only when a Go key exists,
/// and Devin its quota, only on a plan that has one.
pub fn rail_shows(agent: AgentKind) -> bool {
    match agent {
        AgentKind::Claude => RAIL_CLAUDE.load(Ordering::Relaxed),
        AgentKind::Droid => RAIL_DROID.load(Ordering::Relaxed),
        AgentKind::OpenCode => RAIL_OPENCODE.load(Ordering::Relaxed),
        AgentKind::Devin => RAIL_DEVIN.load(Ordering::Relaxed),
        // Pay as you go: no plan to keep an eye on. Codex's ChatGPT limits and
        // Grok Build's and Antigravity's plans are not read yet.
        AgentKind::Codex
        | AgentKind::GrokBuild
        | AgentKind::Antigravity
        | AgentKind::WorkersAi
        | AgentKind::Registry(_)
        | AgentKind::Unknown(_) => false,
    }
}

pub fn set_rail_shows(agent: AgentKind, on: bool) {
    match agent {
        AgentKind::Claude => RAIL_CLAUDE.store(on, Ordering::Relaxed),
        AgentKind::Droid => RAIL_DROID.store(on, Ordering::Relaxed),
        AgentKind::OpenCode => RAIL_OPENCODE.store(on, Ordering::Relaxed),
        AgentKind::Devin => RAIL_DEVIN.store(on, Ordering::Relaxed),
        AgentKind::Codex
        | AgentKind::GrokBuild
        | AgentKind::Antigravity
        | AgentKind::WorkersAi
        | AgentKind::Registry(_)
        | AgentKind::Unknown(_) => {}
    }
}

/// Which limits the rail shows, picked in the piece's popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub five_hour: bool,
    pub weekly: bool,
}

impl Limits {
    /// Whether it shows the window called `name`, as the plan names it or as
    /// the rail shortens it. A limit that is neither always shows.
    fn shows(self, name: &str) -> bool {
        // l10n: the windows' names, which are data.
        if name == "5-hour limit" || name == "5h" {
            self.five_hour
        } else if name.starts_with("Weekly") || name == "7d" {
            self.weekly
        } else {
            true
        }
    }
}

/// What the line shows, each as a short name and its percentage: one limit,
/// or two when both are asked for. A plan with none of them shows its first.
fn line_windows(
    account: &Account,
    seats: Option<&Seats>,
    go: Option<&PlanUsage>,
    devin: Option<&PlanUsage>,
    limits: Limits,
    now: u64,
) -> Vec<(String, f32)> {
    let Some((_, all)) = usage_windows(account, seats, go, devin, now) else {
        return Vec::new();
    };
    let most = if limits.five_hour && limits.weekly {
        2
    } else {
        1
    };
    let mut shown: Vec<&PlanWindow> = all.iter().filter(|w| limits.shows(&w.name)).collect();
    if shown.is_empty() {
        shown.extend(all.first());
    }
    shown
        .into_iter()
        .take(most)
        .map(|w| (w.label.clone(), w.percent))
        .collect()
}

/// A plan limit: its short name, how full it is, and when it starts over.
#[derive(Clone, Debug)]
struct PlanWindow {
    /// As the plan names it.
    name: String,
    label: String,
    percent: f32,
    resets: Option<u64>,
}

/// The first provider the usage card would show, and every window of it.
fn usage_windows(
    account: &Account,
    seats: Option<&Seats>,
    go: Option<&PlanUsage>,
    devin: Option<&PlanUsage>,
    now: u64,
) -> Option<(AgentKind, Vec<PlanWindow>)> {
    let plan_windows = |p: &PlanUsage| {
        let ws: Vec<_> = p
            .windows
            .iter()
            .map(|w| PlanWindow {
                name: w.label.clone(),
                label: short_label(w),
                percent: w.percent as f32,
                resets: w.resets_at,
            })
            .collect();
        (!ws.is_empty()).then_some(ws)
    };
    let claude = || {
        rail_shows(AgentKind::Claude)
            .then(|| seats.and_then(Seats::active).and_then(plan_windows))
            .flatten()
            .map(|ws| (AgentKind::Claude, ws))
    };
    let droid = || {
        let limits = account.limits().filter(|_| rail_shows(AgentKind::Droid))?;
        let pool = match limits.mode(now) {
            UsageMode::DroidCore => limits.core.or(limits.standard),
            _ => limits.standard,
        }?;
        let ws: Vec<_> = pool
            .buckets()
            .into_iter()
            .map(|(label, b)| PlanWindow {
                name: label.to_string(),
                label: label.to_string(),
                percent: b.current(now),
                resets: b.window_end,
            })
            .collect();
        (!ws.is_empty()).then_some((AgentKind::Droid, ws))
    };
    let other = |agent, p: Option<&PlanUsage>| {
        rail_shows(agent)
            .then(|| p.and_then(plan_windows))
            .flatten()
            .map(|ws| (agent, ws))
    };
    claude()
        .or_else(droid)
        .or_else(|| other(AgentKind::OpenCode, go))
        .or_else(|| other(AgentKind::Devin, devin))
}

/// The plan the sidebar shows now: whose it is, and its windows.
#[derive(Clone, Debug)]
pub struct Now {
    agent: AgentKind,
    windows: Vec<PlanWindow>,
    at: u64,
}

pub fn now(
    account: &Account,
    seats: Option<&Seats>,
    go: Option<&PlanUsage>,
    devin: Option<&PlanUsage>,
) -> Option<Now> {
    let at = account::unix_now();
    let (agent, windows) = usage_windows(account, seats, go, devin, at)?;
    Some(Now { agent, windows, at })
}

impl Now {
    /// The first window's percentage, for a tile with room for one number.
    pub fn first_percent(&self) -> f32 {
        self.windows.first().map_or(0., |w| w.percent)
    }

    /// In a few words, for a plain tooltip: "5h 46% · 7d 21%".
    pub fn summary(&self) -> String {
        self.windows
            .iter()
            .map(|w| format!("{} {:.0}%", w.label, w.percent.ceil()))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Marks in a tooltip's bar.
const TICKS: usize = 20;

/// How many of a bar's marks are filled. Any use fills one, and only a
/// window used up fills them all.
fn ticks(percent: f32) -> usize {
    if percent <= 0. {
        return 0;
    }
    if percent >= 100. {
        return TICKS;
    }
    ((percent / 100. * TICKS as f32).round() as usize).clamp(1, TICKS - 1)
}

/// Plan usage in a tooltip: whose plan, then for each window a bar, its
/// percentage and when it starts over.
pub fn tip(now: &Now) -> gpui::Div {
    // Longer names than "Week" set the column for all of them.
    let longest = now
        .windows
        .iter()
        .map(|w| w.label.chars().count())
        .max()
        .unwrap_or(0);
    let label_w = (longest as f32 * 7.).clamp(32., 112.);
    let row = |w: &PlanWindow| {
        let color: Hsla = if w.percent >= 90. {
            theme::error().into()
        } else if w.percent >= 70. {
            theme::warn().into()
        } else {
            theme::content()
        };
        let filled = ticks(w.percent);
        let left = w.resets.filter(|&at| at > now.at);
        div()
            .flex()
            .items_center()
            .h(px(20.))
            .gap(crate::ui::sp(8.))
            .font_weight(FontWeight::NORMAL)
            .child(
                div()
                    .flex_none()
                    .w(px(label_w))
                    .truncate()
                    .text_color(theme::text_subtle())
                    .child(w.label.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(crate::ui::sp(2.))
                    .children((0..TICKS).map(|i| {
                        div().w(px(2.)).h(px(9.)).rounded_full().bg(if i < filled {
                            color
                        } else {
                            theme::fill_selected()
                        })
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(px(34.))
                    .font_family(theme::FONT_MONO)
                    .ty(Type::Caption)
                    .text_color(color)
                    .child(format!("{:.0}%", w.percent.ceil())),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .justify_end()
                    .min_w(px(56.))
                    .font_family(theme::FONT_MONO)
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .children(left.map(|at| reset_in(at, now.at))),
            )
    };
    let resets = now
        .windows
        .iter()
        .any(|w| w.resets.is_some_and(|at| at > now.at));
    div()
        .flex()
        .flex_col()
        .px(crate::ui::sp(12.))
        .pt(crate::ui::sp(8.))
        .pb(crate::ui::sp(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .h(px(18.))
                .mb(crate::ui::sp(4.))
                .child(now.agent.icon(13.))
                .child(div().flex_1().child(now.agent.label()))
                .when(resets, |d| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .font_weight(FontWeight::NORMAL)
                            .text_color(theme::text_faint())
                            .child(t!("usage-tip-resets-in")),
                    )
                }),
        )
        .children(now.windows.iter().map(row))
}

/// Plan usage as one rail row: the first window's name, a bar and the
/// percentage. Clicking opens the Usage tab; right-click picks the providers.
pub fn rail_line(
    account: &Account,
    seats: Option<&Seats>,
    go: Option<&PlanUsage>,
    devin: Option<&PlanUsage>,
    limits: Limits,
    row_h: f32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_options: impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    // With every provider hidden the line still shows, so its menu can bring
    // them back.
    let windows = line_windows(account, seats, go, devin, limits, account::unix_now());
    if windows.is_empty() && !has_plan(account, seats, go, devin) {
        return None;
    }
    let name = match windows.first() {
        Some((label, pct)) => t!(
            "usage-rail-name",
            window = label,
            percent = format!("{:.0}", pct.ceil())
        ),
        None => t!("usage-rail"),
    };
    let both = windows.len() > 1;
    Some(
        div()
            .id("rail-usage-line")
            .map(|d| ui::labelled(d, gpui::Role::Button, name))
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(px(row_h))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .w_full()
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .cursor_pointer()
            .hover(|s| s.bg(theme::fill_selected()))
            .tooltip(ui::tip_text(t!("usage-rail")))
            .child(icon("gauge", 15.).text_color(theme::text_faint()))
            .when(windows.is_empty(), |d| {
                d.child(div().flex_1().truncate().child("Usage"))
            })
            .children(windows.into_iter().map(|(label, pct)| {
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(crate::ui::sp(if both { 4. } else { 8. }))
                    .child(div().flex_none().font_family(theme::FONT_MONO).child(label))
                    .child(bar(pct, 4.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(if both { 26. } else { 30. }))
                            .flex()
                            .justify_end()
                            .font_family(theme::FONT_MONO)
                            .text_color(if pct >= 70. {
                                bar_color(pct)
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("{:.0}%", pct.ceil())),
                    )
            }))
            .on_click(on_click)
            .on_mouse_down(gpui::MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                on_options(ev.position, window, cx);
            })
            .into_any_element(),
    )
}

/// Time left until a window resets, short enough for the rail: "42m", "2h 14m", "3d 4h".
fn reset_in(at: u64, now: u64) -> String {
    let left = at.saturating_sub(now).div_ceil(60) * 60;
    if left < 3600 {
        format!("{}m", left / 60)
    } else if left < 86_400 {
        format!("{}h {:02}m", left / 3600, left % 3600 / 60)
    } else {
        format!("{}d {}h", left / 86_400, left % 86_400 / 3600)
    }
}

/// Whether any plan is known, shown on the card or not: without one the
/// card and the line stay away.
fn has_plan(
    account: &Account,
    seats: Option<&Seats>,
    go: Option<&PlanUsage>,
    devin: Option<&PlanUsage>,
) -> bool {
    account.connected() || seats.is_some() || go.is_some() || devin.is_some()
}

/// The usage card at the foot of the rail: each shown provider under its own
/// name, its windows as short bars. Clicking opens the Usage tab; right-click
/// or the ⋯ button picks which providers it shows.
pub fn rail_card(
    account: &Account,
    seats: Option<&Seats>,
    go: Option<&PlanUsage>,
    devin: Option<&PlanUsage>,
    limits: Limits,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    on_options: impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let plan = seats.and_then(Seats::active);
    if !has_plan(account, seats, go, devin) {
        return None;
    }
    let now = account::unix_now();
    let on_options = std::rc::Rc::new(on_options);
    let right_click = on_options.clone();
    let base = div()
        .id("rail-usage")
        .group("rail-usage")
        .w_full()
        .rounded(crate::ui::rad(ui::RADIUS))
        .cursor_pointer()
        .on_click(on_click)
        .on_mouse_down(gpui::MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            right_click(ev.position, window, cx);
        });
    let show_claude = rail_shows(AgentKind::Claude);
    // Without a Factory key there is nothing of Droid's to show.
    let show_droid = rail_shows(AgentKind::Droid) && account.connected();
    let show_go = rail_shows(AgentKind::OpenCode);
    let show_devin = rail_shows(AgentKind::Devin);
    #[cfg(feature = "coderlabs")]
    let (own, borrowed) = (
        seats.and_then(|s| s.own.as_ref()),
        seats.and_then(|s| s.borrowed.as_ref()),
    );
    // One seat: the one Claude Code runs on.
    #[cfg(not(feature = "coderlabs"))]
    let (own, borrowed) = (plan, None::<&PlanUsage>);
    // Three providers under their own names make the pinned footer tall:
    // then each provider's icon leads its first row instead, and a name only
    // shows when it says something (Droid's extra usage, Go's status, the
    // borrowed seat's own name).
    let compact = [
        show_claude && (own.is_some() || borrowed.is_some()),
        show_droid,
        show_go && go.is_some(),
        show_devin && devin.is_some(),
    ]
    .iter()
    .filter(|b| **b)
    .count()
        >= 3;

    let options = div()
        .id("rail-usage-options")
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded(crate::ui::rad(ui::RADIUS_SM))
        .invisible()
        .group_hover("rail-usage", |s| s.visible())
        .hover(|s| s.bg(theme::fill_selected()))
        .child(icon("more-horizontal", 12.).text_color(theme::text_subtle()))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            on_options(ev.position(), window, cx);
        });
    let header = div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .h(px(22.))
        .ty(Type::Label)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_subtle())
        .child(icon("gauge", 14.).text_color(theme::text_faint()))
        .child(div().flex_1().truncate().child("Usage"))
        .when(account.busy() && show_droid, |d| {
            d.child(ui::spinner(10., theme::text_faint()))
        })
        .when(
            account.error().is_some() && !account.busy() && show_droid,
            |d| d.child(icon("alert-circle", 12.).text_color(theme::warn())),
        )
        .child(options);

    let lead = move |agent: AgentKind, first: bool| {
        compact.then(|| {
            div()
                .w(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .when(first, |d| d.child(agent.icon(9.)))
        })
    };
    let row =
        |agent: AgentKind, i: usize, label: String, pct: f32, dim: bool, resets: Option<u64>| {
            div()
                .id((agent.id(), i))
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .h(px(14.))
                .ty(Type::Caption)
                .text_color(if dim {
                    theme::text_faint()
                } else {
                    theme::text_subtle()
                })
                .when(compact && i == 0, |d| d.mt(px(3.)))
                .child(
                    div()
                        .w(px(if compact { 56. } else { 46. }))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(4.))
                        .children(lead(agent, i == 0))
                        .child(div().min_w_0().truncate().child(label)),
                )
                .child(bar(pct, 4.))
                .child(
                    div()
                        .w(px(30.))
                        .flex()
                        .justify_end()
                        .font_family(theme::FONT_MONO)
                        .text_color(if !dim && pct >= 70. {
                            bar_color(pct)
                        } else {
                            theme::text_muted()
                        })
                        .child(format!("{:.0}%", pct.ceil())),
                )
                .child(
                    div()
                        .w(px(44.))
                        .flex_none()
                        .ml(px(2.))
                        .flex()
                        .justify_end()
                        .font_family(theme::FONT_MONO)
                        .text_color(theme::text_faint())
                        .child(resets.map(|at| reset_in(at, now)).unwrap_or_default()),
                )
        };
    // A provider's name over its rows.
    let provider = |agent: AgentKind, name: String| {
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(5.))
            .h(px(16.))
            .mt(px(3.))
            .ty(Type::Caption)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_muted())
            .child(agent.icon(10.))
            .child(div().truncate().child(name))
    };
    let note = |agent: AgentKind, text: String| {
        div()
            .flex()
            .gap(crate::ui::sp(4.))
            .when(compact, |d| d.mt(px(3.)))
            .children(lead(agent, true).map(|d| d.h(px(14.))))
            .ty(Type::Caption)
            .line_height(px(14.))
            .text_color(theme::text_faint())
            .child(div().flex_1().min_w_0().child(text))
    };

    let mut card = base
        .hover(|s| s.bg(theme::fill_hover()))
        .flex()
        .flex_col()
        .gap(crate::ui::sp(3.))
        .px(crate::ui::sp(8.))
        .pt(crate::ui::sp(4.))
        .pb(crate::ui::sp(6.))
        .child(header);
    if show_claude {
        // The machine's own sign-in, then a borrowed seat under its own name:
        // two accounts, each with its own 5-hour and weekly windows.
        if let Some(plan) = own {
            if !compact {
                // l10n: a product name.
                card = card.child(provider(AgentKind::Claude, "Claude Code".into()));
            }
            let shown = plan.windows.iter().take(3);
            for (i, w) in shown.filter(|w| limits.shows(&w.label)).enumerate() {
                card = card.child(row(
                    AgentKind::Claude,
                    i,
                    short_label(w),
                    w.percent as f32,
                    !w.active,
                    w.resets_at,
                ));
            }
        }
        #[cfg(feature = "coderlabs")]
        if let Some(plan) = borrowed {
            let in_use = crate::agent::plan::active_is_borrowed();
            let name = if in_use {
                "Claude Code · borrowed, in use"
            } else {
                "Claude Code · borrowed"
            };
            card = card.child(provider(AgentKind::Claude, name.into()));
            for (i, w) in plan.windows.iter().take(3).enumerate() {
                card = card.child(row(
                    AgentKind::Claude,
                    i + 10,
                    short_label(w),
                    w.percent as f32,
                    !w.active,
                    w.resets_at,
                ));
            }
        }
    }
    if show_droid {
        let mode = account.limits().map(|l| l.mode(now));
        let name = match mode {
            Some(UsageMode::DroidCore) => t!("usage-rail-droid-core"),
            Some(UsageMode::ExtraUsage) => t!("usage-rail-droid-extra"),
            Some(UsageMode::Blocked) => t!("usage-rail-droid-blocked"),
            _ => "Droid".into(),
        };
        if !compact || matches!(mode, Some(UsageMode::ExtraUsage | UsageMode::Blocked)) {
            card = card.child(provider(AgentKind::Droid, name.to_string()));
        }
        let pool = account.limits().and_then(|l| match l.mode(now) {
            UsageMode::DroidCore => l.core.or(l.standard),
            _ => l.standard,
        });
        if let Some(pool) = pool {
            let shown = pool.buckets().into_iter();
            for (i, (label, b)) in shown.filter(|(l, _)| limits.shows(l)).enumerate() {
                card = card.child(row(
                    AgentKind::Droid,
                    i,
                    label.to_string(),
                    b.current(now),
                    false,
                    b.window_end.filter(|_| b.active(now)),
                ));
            }
        } else if let Some(e) = account.error() {
            card = card.child(note(AgentKind::Droid, e.to_string()));
        }
    }
    if show_go && let Some(go) = go {
        // A status other than "ok" is the endpoint's own word; say it as is.
        let status = go
            .windows
            .iter()
            .find_map(crate::agent::opencode_plan::status);
        if !compact || status.is_some() {
            let name = match status {
                // l10n: a product name, with the status its endpoint gives.
                Some(s) => format!("OpenCode Go · {s}"),
                // l10n: a product name.
                None => "OpenCode Go".into(),
            };
            card = card.child(provider(AgentKind::OpenCode, name));
        }
        let shown = go.windows.iter();
        for (i, w) in shown.filter(|w| limits.shows(&w.label)).enumerate() {
            card = card.child(row(
                AgentKind::OpenCode,
                i,
                short_label(w),
                w.percent as f32,
                false,
                w.resets_at,
            ));
        }
    }
    if show_devin && let Some(devin) = devin {
        if !compact {
            let name = match devin.subscription.as_str() {
                "" => "Devin".to_string(),
                plan => format!("Devin · {plan}"),
            };
            card = card.child(provider(AgentKind::Devin, name));
        }
        let shown = devin.windows.iter();
        for (i, w) in shown.filter(|w| limits.shows(&w.label)).enumerate() {
            card = card.child(row(
                AgentKind::Devin,
                i,
                short_label(w),
                w.percent as f32,
                false,
                w.resets_at,
            ));
        }
    }
    if !show_claude && !show_droid && !show_go && !show_devin {
        card = card.child(
            div()
                .ty(Type::Caption)
                .line_height(px(14.))
                .text_color(theme::text_faint())
                .child(t!("usage-rail-all-hidden")),
        );
    }
    Some(card.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usage_summary_lists_each_window() {
        let window = |label: &str, percent| PlanWindow {
            name: label.into(),
            label: label.into(),
            percent,
            resets: None,
        };
        let now = Now {
            agent: AgentKind::Claude,
            windows: vec![window("5h", 45.2), window("7d", 21.)],
            at: 0,
        };
        assert_eq!(now.summary(), "5h 46% · 7d 21%");
        assert_eq!(now.first_percent(), 45.2);
    }

    #[test]
    fn a_bar_is_full_only_when_the_window_is_used_up() {
        assert_eq!(ticks(0.), 0);
        assert_eq!(ticks(0.4), 1);
        assert_eq!(ticks(50.), 10);
        assert_eq!(ticks(99.6), 19);
        assert_eq!(ticks(100.), 20);
    }
}
