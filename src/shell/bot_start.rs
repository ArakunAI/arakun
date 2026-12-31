//! What an empty chat with a bot shows in place of the start screen: whose
//! chat it is, where it works and what it asks before, and ways to begin.
//! Nothing here sends: a suggestion is written in the message field.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, TransformationMatrix, Window, canvas, div, linear_color_stop, linear_gradient,
    point, px, radians,
};

use super::Shell;
use super::bot_look::{avatar, avatar_bare, hex, on_color};
use super::bot_talk::names;
use super::bots::Listed;
use crate::bots::Bot;
use crate::bots::autonomy::{Level, Preset};
use crate::bots::look::Show;
use crate::bots::store;
use crate::github::pr::ItemKind;
use crate::logos::{self, Mark};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

/// The cover in a pane with room, and in a short or a narrow one.
const TALL: f32 = 250.;
const SHORT: f32 = 160.;
/// A pane smaller than this gets the short one.
const ROOMY: (f32, f32) = (620., 640.);
/// The column under the cover.
const COLUMN: f32 = 692.;

/// The tiles behind the name, at the tall cover's size.
const TILE: f32 = 76.;
const STEP: f32 = 92.;
const LEAN: f32 = -0.21;
/// How many different icons they repeat.
const ICONS: usize = 7;

/// A way to begin.
struct Start {
    icon: &'static str,
    title: SharedString,
    line: SharedString,
    /// What it writes in the message field.
    prompt: SharedString,
}

/// What Arakun already knows that a first message can be about.
#[derive(Default)]
struct Known {
    /// The bots of the group it leads.
    team: Vec<String>,
    /// The person's open pull request in one of its repositories: where, its
    /// number and its title.
    pull: Option<(String, u64, String)>,
    repo: Option<String>,
    /// An automation it runs by the clock: its name and what it does.
    routine: Option<(String, String)>,
    service: Option<String>,
}

/// Three ways to begin, what is really there first.
fn starts(known: &Known) -> Vec<Start> {
    let team = names(&known.team);
    let mut out = Vec::new();
    if let Some((repo, number, title)) = &known.pull {
        let (title, line) = (
            title.as_str(),
            t!("bots-start-pull-line", repo = repo.as_str()),
        );
        let item = format!("{repo}#{number}");
        out.push(if known.team.is_empty() {
            Start {
                icon: "git-pull-request",
                title: t!("bots-start-pull", title = title),
                line,
                prompt: t!("bots-start-pull-ask", item = item, title = title),
            }
        } else {
            Start {
                icon: "git-pull-request",
                title: t!("bots-start-pull-team", title = title),
                line,
                prompt: t!("bots-start-pull-team-ask", item = item, title = title),
            }
        });
    }
    if !known.team.is_empty() {
        out.push(Start {
            icon: "user",
            title: t!("bots-start-team"),
            line: t!("bots-start-team-line"),
            prompt: t!("bots-start-team-ask", names = &*team),
        });
    }
    if let Some((name, prompt)) = &known.routine {
        out.push(Start {
            icon: "alarm-clock",
            title: t!("bots-start-routine", name = name.as_str()),
            line: t!("bots-start-routine-line"),
            prompt: prompt.clone().into(),
        });
    }
    if let Some(repo) = known.repo.as_deref() {
        out.push(Start {
            icon: "search01",
            title: t!("bots-start-failing", repo = repo),
            line: t!("bots-start-failing-line"),
            prompt: t!("bots-start-failing-ask", repo = repo),
        });
    }
    if let Some(service) = known.service.as_deref() {
        out.push(Start {
            icon: "link01",
            title: t!("bots-start-service", service = service),
            line: t!("bots-start-service-line"),
            prompt: t!("bots-start-service-ask", service = service),
        });
    }
    out.truncate(2);
    if out.is_empty() {
        out.push(Start {
            icon: "globe",
            title: t!("bots-start-search"),
            line: t!("bots-start-search-line"),
            prompt: t!("bots-start-search-ask"),
        });
    }
    out.push(Start {
        icon: "message-multiple01",
        title: t!("bots-start-job"),
        line: t!("bots-start-job-line"),
        prompt: t!("bots-start-job-ask"),
    });
    if out.len() < 3 {
        out.push(Start {
            icon: "alarm-clock",
            title: t!("bots-start-morning"),
            line: t!("bots-start-morning-line"),
            prompt: t!("bots-start-morning-ask"),
        });
    }
    out
}

/// The files of the icons behind the name: what the bot works with, then
/// ones that suit any.
fn uses(l: &Listed, leads: bool) -> Vec<SharedString> {
    let file = |name: &str| SharedString::from(format!("icons/{name}.svg"));
    let mut out: Vec<SharedString> = Vec::new();
    if leads {
        out.push(file("user"));
    }
    for c in &l.bot.connections {
        if let Mark::Logo { slug, .. } = logos::mark(crate::bots::service::label(&c.service), "") {
            out.push(format!("logos/{slug}.svg").into());
        }
    }
    let autos = &l.automations.list;
    if works_on_code(l) {
        out.extend(["github", "git-pull-request", "file-code", "git-branch"].map(file));
    }
    if autos.iter().any(|a| a.schedule.is_some()) {
        out.push(file("alarm-clock"));
    }
    if autos.iter().any(|a| !a.on.is_empty()) {
        out.push(file("notification01"));
    }
    let any = [
        "message-multiple01",
        "check-list",
        "note01",
        "sparkles",
        "folder01",
        "flash",
        "search01",
    ];
    out.extend(any.map(file));
    let mut seen = std::collections::HashSet::new();
    out.retain(|f| seen.insert(f.clone()));
    out.truncate(ICONS);
    out
}

fn joined(all: &[String]) -> String {
    names(all).to_string()
}

/// Whether it has to do with repositories: it has some, or wakes with what
/// happens in them.
fn works_on_code(l: &Listed) -> bool {
    let mut on = l.automations.list.iter().flat_map(|a| &a.on);
    !l.bot.repos.is_empty() || on.any(|t| !t.event.is_linear())
}

/// What the bot asks before it does.
fn asks(bot: &Bot) -> SharedString {
    match bot.autonomy.preset() {
        Some(Preset::OnlyTell) => t!("bots-start-tells"),
        Some(Preset::OnItsOwn) => t!("bots-start-asks-merge"),
        Some(Preset::AskFirst) => t!("bots-start-asks"),
        None if bot.autonomy.push == Level::Alone => t!("bots-start-asks-some"),
        None => t!("bots-start-asks"),
    }
}

/// The colors of a cover, from the bot's background.
struct Cover {
    top: Hsla,
    bottom: Hsla,
    glow: Hsla,
    ink: Hsla,
    /// The background is a light one: words and icons are ink on it.
    light: bool,
}

fn blend(a: Hsla, b: Hsla, share: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let mix = |a: f32, b: f32| a + (b - a) * share;
    gpui::Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: 1.,
    }
    .into()
}

/// Shadows drift to violet and light away from it, as in daylight.
fn cover(background: &str) -> Cover {
    let base = hex(background, gpui::rgb(0x3a3a3a).into());
    let ink = on_color(background);
    if ink != gpui::white() {
        return Cover {
            top: blend(base, gpui::white(), 0.1),
            bottom: blend(base, gpui::rgb(0xc8_78_1e).into(), 0.22),
            glow: gpui::white(),
            ink,
            light: true,
        };
    }
    let hue = base.h * 360.;
    let off = (hue - 265. + 540.).rem_euclid(360.) - 180.;
    let cold = -(off.abs() * 0.22).min(26.) * off.signum();
    let mut warm = -cold * 0.7;
    // Orange and ochre glow amber, never lime.
    if (8. ..70.).contains(&hue) {
        warm = warm.min((42. - hue) / 1.5);
    }
    let at = |l: f32, turn: f32, more: f32| {
        let s = if base.s > 0.12 {
            (base.s * more).min(0.78)
        } else {
            base.s
        };
        gpui::hsla((base.h + turn / 360.).rem_euclid(1.), s, l, 1.)
    };
    let (mid, low) = (at(0.27, cold * 0.4, 1.05), at(0.5, warm, 1.15));
    let (mut top, mut bottom) = (blend(mid, low, 0.2), blend(mid, low, 0.72));
    // The words sit around the middle. Each turn takes some light away, so a
    // color picked by hand reads too.
    while theme::contrast(blend(top, bottom, 0.5), ink) < 4.5 {
        top = blend(top, gpui::black(), 0.04);
        bottom = blend(bottom, gpui::black(), 0.04);
    }
    Cover {
        top,
        bottom,
        glow: at(0.7, warm * 1.5, 1.25),
        ink,
        light: false,
    }
}

/// A tile's outline: a square of `side` with round corners, leaning.
fn tile_path(center: gpui::Point<Pixels>, side: f32) -> Option<gpui::Path> {
    let (sin, cos) = LEAN.sin_cos();
    let at = |x: f32, y: f32| center + point(px(x * cos - y * sin), px(x * sin + y * cos));
    let (h, r) = (side / 2., side * 0.26);
    let mut p = PathBuilder::fill();
    p.move_to(at(-h + r, -h));
    p.line_to(at(h - r, -h));
    p.curve_to(at(h, -h + r), at(h, -h));
    p.line_to(at(h, h - r));
    p.curve_to(at(h - r, h), at(h, h));
    p.line_to(at(-h + r, h));
    p.curve_to(at(-h, h - r), at(-h, h));
    p.line_to(at(-h, -h + r));
    p.curve_to(at(-h + r, -h), at(-h, -h));
    p.close();
    p.build().ok()
}

/// Where the tiles go in a cover of `width` by `height`, at the tall one's
/// size: each one's center and which icon it has.
fn tiles(width: f32, height: f32) -> Vec<(f32, f32, usize)> {
    let (sin, cos) = LEAN.sin_cos();
    let rows = ((height - width * sin) / STEP) as i32 + 1;
    let columns = (width / STEP) as i32 + 4;
    let mut out = Vec::new();
    for row in -2..rows {
        for column in -4..columns {
            let shift = if row.rem_euclid(2) == 1 {
                STEP / 2.
            } else {
                0.
            };
            let x = column as f32 * STEP + shift + TILE / 2.;
            let y = row as f32 * STEP + TILE / 2.;
            let (x, y) = (x * cos - y * sin, x * sin + y * cos + 70.);
            // Off the round corners, which clip nothing.
            let reach = TILE * 0.62;
            let corner = y < reach && (x < reach || x > width - reach);
            let shows =
                (-reach..width + reach).contains(&x) && (-reach..height + reach).contains(&y);
            if shows && !corner {
                out.push((
                    x,
                    y,
                    (column * 3 + row * 2).rem_euclid(ICONS as i32) as usize,
                ));
            }
        }
    }
    out
}

fn paint_tiles(
    bounds: Bounds<Pixels>,
    words: Bounds<Pixels>,
    icons: &[SharedString],
    (scale, ink, light): (f32, Hsla, bool),
    window: &mut Window,
    cx: &App,
) {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let from = f32::from(words.origin.x - bounds.origin.x);
    let ground = if light { ink } else { gpui::white() };
    let zoom = window.scale_factor();
    for (x, y, i) in tiles(w / scale, h / scale) {
        let (x, y) = (x * scale, y * scale);
        let center = bounds.origin + point(px(x), px(y));
        // Louder to the right, and nearly gone behind the words.
        let far = ((x - from) / (w - from).max(1.)).clamp(0., 1.);
        let quiet = if words.dilate(px(30.)).contains(&center) {
            0.3
        } else {
            1.
        };
        if let Some(path) = tile_path(center, TILE * scale) {
            window.paint_path(path, ground.opacity((0.05 + 0.05 * far) * quiet));
        }
        let side = px(TILE / 2. * scale);
        let at = Bounds::centered_at(center, gpui::size(side, side));
        let middle = center.scale(zoom);
        let lean = TransformationMatrix::unit()
            .translate(middle)
            .rotate(radians(LEAN))
            .translate(center.scale(-zoom));
        let loud = if light { 0.2 } else { 0.4 } + 0.24 * far;
        let _ = window.paint_svg(
            at,
            icons[i % icons.len()].clone(),
            None,
            lean,
            ink.opacity(loud * quiet),
            cx,
        );
    }
}

impl Shell {
    /// The bot whose folder `env` is, from the list on screen.
    fn listed_at(&self, env: &std::path::Path) -> Option<&Listed> {
        let root = store::root();
        self.bots
            .iter()
            .find(|l| store::dir(&root, &l.bot.id) == env)
    }

    /// The bot a message typed in `env` goes to.
    pub(super) fn bot_written_to(&self, env: &std::path::Path) -> Option<SharedString> {
        self.listed_at(env).map(|l| l.bot.name.clone().into())
    }

    /// The name on the tab of a chat not started yet: the bot's, until it has
    /// the Home Chat that goes by it.
    pub(super) fn bot_start_title(&self, env: &std::path::Path) -> Option<SharedString> {
        let bot = &self.listed_at(env)?.bot;
        Some(match bot.home_chat {
            None => bot.name.clone().into(),
            Some(_) => t!("bots-new-chat"),
        })
    }

    /// The face, for a tab, of the bot whose folder `env` is.
    pub(super) fn bot_face(&self, env: &std::path::Path) -> Option<AnyElement> {
        let bot = &self.listed_at(env)?.bot;
        Some(avatar(&bot.picture, 14.).into_any_element())
    }

    /// The start of a chat with the bot of the space on screen; None in any
    /// other space.
    pub(super) fn render_bot_start(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.listed_at(&self.env().path)?;
        let bot = &l.bot;
        let team = self.groups.led_by(&bot.id);
        let size = self.bot_start_size.get();
        let roomy = size == (0., 0.) || (size.0 >= ROOMY.0 && size.1 >= ROOMY.1);
        let measured = self.bot_start_size.clone();
        let purpose = bot.identity.trim();
        let under = match purpose.lines().next() {
            Some(line) => SharedString::from(line.to_string()),
            None => t!("bots-start-no-purpose"),
        };
        let body = if purpose.is_empty() {
            self.render_no_purpose(bot, cx).into_any_element()
        } else {
            self.render_starts(l, cx).into_any_element()
        };
        let column = || div().w_full().max_w(px(COLUMN)).mx_auto().px(ui::sp(16.));
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .child(
                    // Draws nothing: the cover follows the pane's size.
                    canvas(
                        move |bounds, window, _| {
                            let now = (bounds.size.width.into(), bounds.size.height.into());
                            if measured.replace(now) != now {
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .id("bot-start")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(render_cover(bot, under, uses(l, team.is_some()), roomy))
                        .child(
                            column()
                                .flex()
                                .flex_col()
                                .py(ui::sp(24.))
                                .gap(ui::sp(24.))
                                .child(self.render_facts(l, cx))
                                .child(body),
                        ),
                )
                .child(
                    column()
                        .flex_none()
                        .pb(ui::sp(16.))
                        .child(self.render_composer(false, cx)),
                )
                .into_any_element(),
        )
    }

    /// Where it works and what it asks before; each opens its settings.
    fn render_facts(&self, l: &Listed, cx: &mut Context<Self>) -> gpui::Div {
        let bot = &l.bot;
        let team = self.team_names(&bot.id);
        let services: Vec<String> = bot
            .connections
            .iter()
            .map(|c| crate::bots::service::label(&c.service).to_string())
            .collect();
        let mut facts: Vec<(&'static str, SharedString)> = Vec::new();
        if !team.is_empty() {
            facts.push(("user", t!("bots-start-leads", names = joined(&team))));
        } else if !bot.repos.is_empty() {
            let short = |r: String| r.rsplit('/').next().unwrap_or(&r).to_string();
            let repos: Vec<String> = bot.repo_names().into_iter().map(short).collect();
            facts.push((
                "folder01",
                t!("bots-start-works-in", names = joined(&repos)),
            ));
        } else if services.is_empty() {
            facts.push(("folder01", t!("bots-start-everywhere")));
        }
        if !services.is_empty() {
            facts.push(("link01", t!("bots-start-uses", names = joined(&services))));
        }
        facts.push(("shield-alert", asks(bot)));
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap_x(ui::sp(16.))
            .gap_y(ui::sp(4.))
            // In line with what is under them, past their own padding.
            .mx(-ui::sp(6.));
        for (i, (mark, text)) in facts.into_iter().enumerate() {
            let id = bot.id.clone();
            row = row.child(
                div()
                    .id(("bot-start-fact", i))
                    .map(|d| ui::labelled(d, gpui::Role::Button, text.clone()))
                    .tooltip(ui::tip_text(t!("bots-start-fact-tip")))
                    .map(ui::focusable)
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .min_w_0()
                    .px(ui::sp(6.))
                    .py(ui::sp(4.))
                    .rounded(ui::rad(ui::RADIUS_SM))
                    .cursor_pointer()
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .hover(|d| d.bg(theme::fill_hover()).text_color(theme::content()))
                    .child(icon(mark, 14.).text_color(theme::text_subtle()))
                    .child(div().min_w_0().truncate().child(text))
                    // action: none, opens this bot's settings.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_bot_settings(&id, window, cx);
                    })),
            );
        }
        row
    }

    fn render_no_purpose(&self, bot: &Bot, cx: &mut Context<Self>) -> gpui::Div {
        let id = bot.id.clone();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(ui::sp(4.))
            .p(ui::sp(16.))
            .rounded(ui::rad(12.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .child(div().ty(Type::Heading).child(t!("bots-start-why")))
            .child(
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .child(t!("bots-start-why-line")),
            )
            .child(
                ui::button(
                    "bot-start-why",
                    t!("bots-start-why-yes"),
                    ButtonKind::Primary,
                    true,
                )
                .mt(ui::sp(8.))
                // action: none, opens this bot's settings.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_bot_settings(&id, window, cx);
                })),
            )
    }

    fn team_names(&self, leader: &str) -> Vec<String> {
        let team = self.groups.led_by(leader);
        team.map(|g| g.members.iter().map(|m| self.bot_name(m)).collect())
            .unwrap_or_default()
    }

    /// What there is to begin with, without asking anyone.
    fn known_for(&self, l: &Listed, cx: &App) -> Known {
        let team = self.groups.led_by(&l.bot.id);
        let mut repos = l.bot.repo_names();
        for m in team.iter().flat_map(|g| &g.members) {
            repos.extend(
                self.listed_bot(m)
                    .into_iter()
                    .flat_map(|l| l.bot.repo_names()),
            );
        }
        // With no repository of its own it hears of all of them.
        let any = repos.is_empty() && works_on_code(l);
        let github = self.github.read(cx);
        let pull = github
            .queue()
            .group(crate::github::queue::Group::Yours)
            .find_map(|(e, _)| {
                let item = e.item.as_ref().filter(|i| i.kind == ItemKind::Pull)?;
                let its = any || repos.iter().any(|r| r.eq_ignore_ascii_case(&item.repo));
                its.then(|| (item.repo.clone(), item.number, e.title.clone()))
            });
        let routine = l.automations.list.iter();
        let mut routine = routine.filter(|a| a.enabled && a.schedule.is_some());
        let service = l.bot.connections.first();
        Known {
            team: self.team_names(&l.bot.id),
            pull,
            repo: repos.first().cloned(),
            routine: routine.next().map(|a| (a.name.clone(), a.prompt.clone())),
            service: service.map(|c| crate::bots::service::label(&c.service).to_string()),
        }
    }

    fn render_starts(&self, l: &Listed, cx: &mut Context<Self>) -> gpui::Div {
        let all = starts(&self.known_for(l, cx));
        let typed = self.composer.read(cx).draft(&self.env().path);
        let typed = typed.map(|d| d.text.trim().to_string()).unwrap_or_default();
        let offered: Vec<SharedString> = all.iter().map(|s| s.prompt.clone()).collect();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(div().ty(Type::Subtitle).child(t!("bots-start-title")));
        for (i, s) in all.into_iter().enumerate() {
            let on = typed == s.prompt.trim();
            let (prompt, offered) = (s.prompt.clone(), offered.clone());
            list = list.child(
                div()
                    .id(("bot-start", i))
                    .map(|d| ui::labelled(d, gpui::Role::Button, s.title.clone()))
                    .aria_description(s.line.clone())
                    .map(ui::focusable)
                    .flex()
                    .items_center()
                    .gap(ui::sp(16.))
                    .px(ui::sp(16.))
                    .py(ui::sp(12.))
                    .rounded(ui::rad(12.))
                    .border_1()
                    .border_color(if on {
                        theme::content()
                    } else {
                        theme::border()
                    })
                    .bg(if on {
                        theme::fill_selected()
                    } else {
                        theme::fill_raised()
                    })
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::fill_hover()))
                    .child(icon(s.icon, 18.).text_color(theme::text_muted()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().ty(Type::Heading).child(s.title))
                            .child(
                                div()
                                    .ty(Type::Label)
                                    .text_color(theme::text_subtle())
                                    .child(s.line),
                            ),
                    )
                    // action: none, writes a message for the person to send.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.write_start(&prompt, &offered, window, cx);
                    })),
            );
        }
        list
    }

    /// Writes `prompt` in the message field, in place of another suggestion
    /// but after anything the person wrote.
    fn write_start(
        &mut self,
        prompt: &str,
        offered: &[SharedString],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env = self.env().path.clone();
        self.edit_draft(&env, cx, |draft| {
            let text = with_start(draft, prompt, offered);
            draft.set(text);
        });
        self.focus_composer(window, cx);
        self.composer_changed(cx);
        cx.notify();
    }
}

fn with_start(typed: &str, prompt: &str, offered: &[SharedString]) -> String {
    let typed = typed.trim();
    if typed.is_empty() || offered.iter().any(|o| o.trim() == typed) {
        prompt.to_string()
    } else {
        format!("{typed}\n\n{prompt}")
    }
}

/// The bot's picture and name on its color, with what it uses behind.
fn render_cover(bot: &Bot, says: SharedString, icons: Vec<SharedString>, roomy: bool) -> gpui::Div {
    let height = if roomy { TALL } else { SHORT };
    let scale = height / TALL;
    let colors = cover(&bot.picture.background);
    let side = (208. * scale).round();
    let (ink, light) = (colors.ink, colors.light);
    let words = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
    let said = words.clone();
    let mut soft = colors.glow;
    soft.a = 0.45;
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(px(height))
        .rounded_t(ui::rad(ui::RADIUS_XL))
        .overflow_hidden()
        .bg(linear_gradient(
            180.,
            linear_color_stop(colors.top, 0.),
            linear_color_stop(colors.bottom, 1.),
        ))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    paint_tiles(bounds, words.get(), &icons, (scale, ink, light), window, cx);
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .size_full()
                .max_w(px(COLUMN))
                .mx_auto()
                .px(ui::sp(24.))
                .gap(ui::sp(if roomy { 32. } else { 16. }))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(px(side))
                        // A face looks over the edge; an icon floats.
                        .when(bot.picture.show == Show::Raccoon, |d| {
                            d.self_end().pb(ui::sp(6.))
                        })
                        .child(
                            // Light behind the face.
                            div()
                                .absolute()
                                .top(px(side * 0.4))
                                .left(px(side * 0.4))
                                .size(px(side * 0.2))
                                .rounded_full()
                                .shadow(vec![BoxShadow {
                                    color: soft,
                                    offset: point(px(0.), px(0.)),
                                    blur_radius: px(side * 0.5),
                                    spread_radius: px(side * 0.25),
                                    inset: false,
                                }]),
                        )
                        .child(avatar_bare(&bot.picture, side, ink)),
                )
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(ui::sp(4.))
                        .text_color(ink)
                        .child(
                            // Draws nothing: tells the tiles where the words are.
                            canvas(move |bounds, _, _| said.set(bounds), |_, _, _, _| {})
                                .absolute()
                                .size_full(),
                        )
                        .child(
                            div()
                                .ty(if roomy { Type::Display } else { Type::Title })
                                .text_color(ink)
                                .truncate()
                                .child(bot.name.clone()),
                        )
                        .child(
                            div()
                                .ty(if roomy { Type::Heading } else { Type::Body })
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(ink)
                                .line_clamp(2)
                                .child(says),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icons(known: &Known) -> Vec<&'static str> {
        starts(known).iter().map(|s| s.icon).collect()
    }

    #[test]
    fn a_bot_begins_with_what_is_there_and_always_has_three_ways() {
        let nothing = ["globe", "message-multiple01", "alarm-clock"];
        assert_eq!(icons(&Known::default()), nothing);
        let pull = Some(("me/shop".to_string(), 7, "Coupons".to_string()));
        let coder = Known {
            pull: pull.clone(),
            repo: Some("me/shop".into()),
            service: Some("Notion".into()),
            ..Known::default()
        };
        assert_eq!(
            icons(&coder),
            ["git-pull-request", "search01", "message-multiple01"]
        );
        let leader = Known {
            team: vec!["Docs".into(), "Codigo".into()],
            pull,
            ..Known::default()
        };
        assert_eq!(
            icons(&leader),
            ["git-pull-request", "user", "message-multiple01"]
        );
        let planner = Known {
            service: Some("Notion".into()),
            ..Known::default()
        };
        assert_eq!(
            icons(&planner),
            ["link01", "message-multiple01", "alarm-clock"]
        );
    }

    #[test]
    fn a_suggestion_takes_the_place_of_another_and_not_of_the_persons_words() {
        let offered = [SharedString::from("Do A"), "Do B".into()];
        assert_eq!(with_start("", "Do B", &offered), "Do B");
        assert_eq!(with_start("Do A", "Do B", &offered), "Do B");
        assert_eq!(with_start("My plan", "Do B", &offered), "My plan\n\nDo B");
    }

    #[test]
    fn tiles_cover_a_wide_pane_and_leave_its_round_corners() {
        for width in [360., 836., 1800.] {
            let all = tiles(width, TALL);
            let near = |x: f32, y: f32| all.iter().any(|t| (t.0 - x).hypot(t.1 - y) < STEP);
            for x in [width * 0.3, width * 0.5, width * 0.7] {
                assert!(near(x, 20.) && near(x, TALL - 20.), "{width} {x}");
            }
            assert!(near(width - 20., TALL - 20.) && near(20., TALL - 20.));
            assert!(all.iter().all(|t| t.0 > 10. || t.1 > 10.));
        }
    }

    #[test]
    fn words_on_a_cover_read_on_it() {
        let by_hand = [
            "#00a651", "#ff6a00", "#ffe066", "#e0e0e0", "#808080", "#000000",
        ];
        for background in crate::bots::look::BACKGROUNDS.into_iter().chain(by_hand) {
            let c = cover(background);
            let contrast = theme::contrast(blend(c.top, c.bottom, 0.5), c.ink);
            assert!(contrast >= 4.5, "{background}: {contrast}");
        }
    }
}
