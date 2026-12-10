//! Home, the Discover page: one thing per row. A carousel of a few picked
//! widgets and plugins, a strip of what is installed, the most installed
//! plugins, community widgets with their live previews, the categories and
//! the publishers. No context cost and no Turn off here: those are on
//! Installed and in an item's details.

use std::collections::HashMap;
use std::time::Duration;

use gpui::Role;

use crate::l10n::Text;

use super::super::widget_index::Card;
use super::*;
use crate::agent::claude_ext::Plugin as ClaudePlugin;

/// How long a slide of the carousel stays before the next one.
const ADVANCE: Duration = Duration::from_secs(8);
const HERO_H: f32 = 256.;
/// The most slides the carousel has.
const SLIDES: usize = 4;
/// Chips the Installed strip shows before "+N".
const CHIPS: usize = 6;
/// Cards in Popular, two to a line.
const POPULAR: usize = 4;
/// Cards in the Widgets row.
const WIDGETS: usize = 4;
/// Publishers in their row.
const PUBLISHERS: usize = 6;
/// The room between Home's rows.
const ROW_GAP: f32 = 40.;
const CARD_GAP: f32 = 12.;
const PREVIEW_H: f32 = 132.;

/// A pick for the carousel: a widget or a plugin by id, with the headline
/// and the line it gets there.
pub(super) struct Pick {
    pub(super) what: Picked,
    pub(super) title: Text,
    pub(super) pitch: Text,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Picked {
    Widget(&'static str),
    Plugin(&'static str),
}

/// The carousel's picks, in order. One that is not in the catalogs (yet)
/// is left out, and the most installed widgets fill the room left.
pub(super) const CURATED: &[Pick] = &[
    Pick {
        what: Picked::Widget("ci-status"),
        title: Text::Key("extensions-home-pick-ci-title"),
        pitch: Text::Key("extensions-home-pick-ci-pitch"),
    },
    Pick {
        what: Picked::Widget("linear-cycle"),
        title: Text::Key("extensions-home-pick-cycle-title"),
        pitch: Text::Key("extensions-home-pick-cycle-pitch"),
    },
    Pick {
        what: Picked::Plugin("frontend-design@claude-plugins-official"),
        title: Text::Key("extensions-home-pick-design-title"),
        pitch: Text::Key("extensions-home-pick-design-pitch"),
    },
    Pick {
        what: Picked::Plugin("context7@claude-plugins-official"),
        title: Text::Key("extensions-home-pick-docs-title"),
        pitch: Text::Key("extensions-home-pick-docs-pitch"),
    },
];

/// One slide, by where its item is in the lists it was picked from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Slide {
    /// The widget at this index, and its pick, when it was picked.
    Widget(usize, Option<usize>),
    Plugin(usize, Option<usize>),
}

/// The carousel's slides: the picks that are in the lists, then the most
/// installed widgets, up to `SLIDES`. `widgets` are (id, installs) and
/// `plugins` ids.
pub(super) fn slides(curated: &[Pick], widgets: &[(&str, u64)], plugins: &[&str]) -> Vec<Slide> {
    let mut out = Vec::new();
    for (i, pick) in curated.iter().enumerate() {
        let found = match pick.what {
            Picked::Widget(id) => widgets
                .iter()
                .position(|(w, _)| *w == id)
                .map(|at| Slide::Widget(at, Some(i))),
            Picked::Plugin(id) => plugins
                .iter()
                .position(|p| *p == id)
                .map(|at| Slide::Plugin(at, Some(i))),
        };
        out.extend(found);
    }
    let mut by_installs: Vec<usize> = (0..widgets.len()).collect();
    by_installs.sort_by_key(|&i| std::cmp::Reverse(widgets[i].1));
    for i in by_installs {
        if out.len() >= SLIDES {
            break;
        }
        if !out
            .iter()
            .any(|s| matches!(s, Slide::Widget(w, _) if *w == i))
        {
            out.push(Slide::Widget(i, None));
        }
    }
    out.truncate(SLIDES);
    out
}

/// The carousel's place and its timer.
#[derive(Default)]
pub(super) struct Hero {
    /// The slide shown, counted up forever; the slide is this modulo the count.
    at: usize,
    timer: Option<Task<()>>,
}

/// One installed item in the strip.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chip {
    pub(super) name: String,
    /// For its logo: an address or command.
    pub(super) hint: String,
    /// What the user has to do before it works, such as "Sign in".
    pub(super) waiting: Option<Text>,
    /// The Installed list it is on.
    pub(super) kind: Kind,
    /// The widget's id, for a widget: its details, not a list.
    pub(super) widget: Option<String>,
}

const SIGN_IN: Text = Text::Key("extensions-fix-sign-in");
const APPROVE: Text = Text::Key("extensions-home-approve");

/// What a server needs from the user, if anything.
fn waits_for(s: &Server) -> Option<Text> {
    match s.health {
        Health::NeedsAuth => Some(SIGN_IN),
        Health::Pending => Some(APPROVE),
        _ => None,
    }
}

/// The Installed strip: Claude Code's servers and plugins, then `others`
/// (skills, and what only Droid has, by name and list), then the installed
/// widgets, each once, the ones waiting on the user first. A plugin's own
/// servers count as the plugin; a claude.ai connector nobody signed in to
/// is not installed.
pub(super) fn chips(
    servers: &[Server],
    plugins: &[ClaudePlugin],
    others: &[(String, Kind)],
    widgets: &[(String, String)],
) -> Vec<Chip> {
    let mut out: Vec<Chip> = Vec::new();
    let mut add = |chip: Chip| match out
        .iter_mut()
        .find(|c| c.name.eq_ignore_ascii_case(&chip.name))
    {
        Some(c) => c.waiting = c.waiting.or(chip.waiting),
        None => out.push(chip),
    };
    for p in plugins {
        let waiting = servers
            .iter()
            .filter(|s| {
                s.name
                    .strip_prefix("plugin:")
                    .and_then(|rest| rest.split(':').next())
                    == Some(p.short())
            })
            .find_map(waits_for);
        add(Chip {
            name: p.short().to_string(),
            hint: String::new(),
            waiting,
            kind: Kind::Plugins,
            widget: None,
        });
    }
    for s in servers {
        if s.unused_connector() || s.name.starts_with("plugin:") {
            continue;
        }
        add(Chip {
            name: display_name(&s.name),
            hint: s.target.clone(),
            waiting: waits_for(s),
            kind: Kind::Servers,
            widget: None,
        });
    }
    for (name, kind) in others {
        add(Chip {
            name: name.clone(),
            hint: String::new(),
            waiting: None,
            kind: *kind,
            widget: None,
        });
    }
    for (id, name) in widgets {
        add(Chip {
            name: name.clone(),
            hint: String::new(),
            waiting: None,
            kind: Kind::Servers,
            widget: Some(id.clone()),
        });
    }
    // Stable: the rest keep their order.
    out.sort_by_key(|c| c.waiting.is_none());
    out
}

impl ExtensionsView {
    pub(super) fn enter_home(&mut self, cx: &mut Context<Self>) {
        self.set_kind(Kind::Marketplace, cx);
        self.market = Market::Plugins;
        self.ms.category = None;
        self.ms.selected = None;
        self.ms.installing = None;
        self.open_market(cx);
    }

    pub(super) fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hero = self.render_hero(cx);
        let strip = self.render_installed_strip(cx);
        let popular = self.render_popular(cx);
        let widgets = self.render_widget_row(cx);
        let categories = self.render_categories(cx);
        let publishers = self.render_publishers(cx);
        div()
            .id("market-home")
            .track_scroll(&self.pages.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px(ui::sp(ui::PAGE_PAD))
            .pt(ui::sp(4.))
            .pb(ui::sp(ROW_GAP))
            .gap(ui::sp(ROW_GAP))
            .children(self.render_notes())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .children(hero)
                    .children(strip),
            )
            .child(popular)
            .children(widgets)
            .child(categories)
            .children(publishers)
            .into_any_element()
    }

    /// The carousel's slides as the catalogs are now.
    fn hero_slides(&self) -> Vec<Slide> {
        let cards = self.ws.cards.data.as_deref().unwrap_or_default();
        let widgets: Vec<(&str, u64)> = cards.iter().map(|c| (c.id.as_str(), c.installs)).collect();
        let plugins: Vec<&str> = self
            .plugin_catalog()
            .into_iter()
            .flatten()
            .map(|p| p.id.as_str())
            .collect();
        slides(CURATED, &widgets, &plugins)
    }

    /// Whether the carousel is on screen: the page is not scrolled past it.
    fn hero_on_screen(&self) -> bool {
        -self.pages.scroll.offset().y.as_f32() < HERO_H
    }

    /// Moves the carousel on after `ADVANCE`, while it is on screen. A
    /// timer, not an animation: nothing draws between slides, and with
    /// Reduce motion it stays put. When the Marketplace is not shown the
    /// move draws nothing, so no next one is planned until it shows again.
    fn plan_advance(&mut self, slides: usize, cx: &mut Context<Self>) {
        if slides < 2 || self.pages.hero.timer.is_some() || cx.reduce_motion() {
            return;
        }
        self.pages.hero.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(ADVANCE).await;
                let again = this
                    .update(cx, |this, cx| {
                        // Reduce motion turned on since the timer started: stay put.
                        if this.pages.page != Page::Home || cx.reduce_motion() {
                            this.pages.hero.timer = None;
                            return false;
                        }
                        // Scrolled away: look again later, without drawing.
                        if !this.hero_on_screen() {
                            return true;
                        }
                        this.pages.hero.at = this.pages.hero.at.wrapping_add(1);
                        this.pages.hero.timer = None;
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !again {
                    break;
                }
            }
        }));
    }

    /// Shows slide `at` (counted as `Hero::at` is), and starts its time over.
    fn show_slide(&mut self, at: usize, cx: &mut Context<Self>) {
        self.pages.hero.at = at;
        self.pages.hero.timer = None;
        cx.notify();
    }

    fn render_hero(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let slides = self.hero_slides();
        if slides.is_empty() {
            return None;
        }
        self.plan_advance(slides.len(), cx);
        let n = slides.len();
        let at = self.pages.hero.at;
        let shown = at % n;
        let slide = slides[shown];

        let (kicker, title, pitch, add, more, preview): (
            String,
            String,
            String,
            Stateful<Div>,
            Stateful<Div>,
            AnyElement,
        ) = match slide {
            Slide::Widget(i, pick) => {
                let card = self.ws.cards.data.as_ref()?.get(i)?.clone();
                let pick = pick.map(|p| &CURATED[p]);
                let verified = if card.verified {
                    t!("extensions-home-verified")
                } else {
                    t!("extensions-home-not-verified")
                };
                let id = card.id.clone();
                let add: Stateful<Div> = if self.ws.installed.contains_key(&card.id) {
                    ui::button(
                        "market-hero-add",
                        t!("extensions-home-added"),
                        ButtonKind::Primary,
                        false,
                    )
                } else {
                    ui::button(
                        "market-hero-add",
                        t!("extensions-home-add-name", name = &card.name),
                        ButtonKind::Primary,
                        self.ws.adding.is_none(),
                    )
                    // action: none, opens a widget's details in this view.
                    .on_click(cx.listener(move |this, _, _, cx| this.open_widget(&id, cx)))
                };
                (
                    [
                        t!("extensions-home-kind-widget"),
                        t!("extensions-home-by", author = &card.author),
                        verified,
                    ]
                    .join(" · ")
                    .to_uppercase(),
                    pick.map_or(card.name.clone(), |p| p.title.get().to_string()),
                    pick.map_or(card.about.clone(), |p| p.pitch.get().to_string()),
                    add,
                    ui::button(
                        "market-hero-more",
                        t!("extensions-home-how-widgets"),
                        ButtonKind::Ghost,
                        true,
                    )
                    // action: none, switches this view's page.
                    .on_click(cx.listener(|this, _, _, cx| this.go(Page::Community, cx))),
                    div()
                        .w(px(280.))
                        .child(super::super::widgets::preview_box(&card, 250.))
                        .into_any_element(),
                )
            }
            Slide::Plugin(i, pick) => {
                let p = self.plugin_catalog().and_then(|c| c.get(i)).cloned()?;
                let pick = pick.map(|p| &CURATED[p]);
                let item = Item::Plugin(p.clone());
                let (by, verified) = item.by();
                let mut kicker = vec![item.kind_word()];
                kicker.extend(by.map(|by| t!("extensions-home-by", author = &by)));
                if verified {
                    kicker.push(t!("extensions-home-verified"));
                }
                let status = self.status(&item);
                let add: Stateful<Div> = if status != ItemStatus::NotInstalled {
                    ui::button(
                        "market-hero-add",
                        t!("extensions-home-added"),
                        ButtonKind::Primary,
                        false,
                    )
                } else if self.show == Show::Only(Agent::Droid) {
                    // Browse installs for Claude Code only, as its cards say.
                    ui::button(
                        "market-hero-add",
                        t!("extensions-home-not-for-droid"),
                        ButtonKind::Primary,
                        false,
                    )
                    .tooltip(ui::tip_text(t!("extensions-cannot-discover")))
                } else {
                    let entry = p.clone();
                    let refused = self.cannot_install(item.kind());
                    ui::button(
                        "market-hero-add",
                        t!("extensions-home-add-name", name = &p.name),
                        ButtonKind::Primary,
                        self.op.is_none() && refused.is_none(),
                    )
                    .tooltip(ui::tip_text(
                        refused.unwrap_or_else(|| self.install_tip(item.kind())),
                    ))
                    // action: none, installs from this view's catalog, which only it has.
                    .on_click(cx.listener(move |this, _, _, cx| this.install_plugin(&entry, cx)))
                };
                let target = item.clone();
                (
                    kicker.join(" · ").to_uppercase(),
                    pick.map_or(p.name.clone(), |p| p.title.get().to_string()),
                    pick.map_or(item.blurb(110), |p| p.pitch.get().to_string()),
                    add,
                    ui::button(
                        "market-hero-more",
                        t!("extensions-home-see-details"),
                        ButtonKind::Ghost,
                        true,
                    )
                    // action: none, opens an item's details in this view.
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_item(&target, window, cx)),
                    ),
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(280.))
                        .child(mark_tile(item.mark(), 88.))
                        .into_any_element(),
                )
            }
        };

        // The arcs are flat layers, one fill over another: no gradient, no glow.
        let arc = |size: f32, right: f32| {
            div()
                .absolute()
                .top(px((HERO_H - size) / 2.))
                .right(px(right))
                .size(px(size))
                .rounded_full()
                .bg(theme::fill_raised())
        };

        let slide_body = div()
            .flex()
            .items_center()
            .gap(ui::sp(32.))
            .size_full()
            .px(ui::sp(32.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .truncate()
                            .ty(Type::Overline)
                            .text_color(theme::text_faint())
                            .child(kicker),
                    )
                    .child(div().ty(Type::Title).text_color(theme::text()).child(title))
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_muted())
                            .child(pitch),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .pt(ui::sp(16.))
                            .child(add)
                            .child(more),
                    ),
            )
            .child(preview);

        let hero = div()
            .id("market-hero")
            .relative()
            .flex_none()
            .h(px(HERO_H))
            .rounded(ui::rad(ui::RADIUS_XL))
            .bg(theme::fill_raised())
            .overflow_hidden()
            .child(arc(560., -120.))
            .child(arc(380., -30.))
            .child(ui::motion::enter(
                div().size_full().child(slide_body),
                ("market-hero-slide", at),
                ui::motion::From::Below,
                6.,
                ui::motion::BASE,
            ))
            // The edge goes over the arcs, which run off the card on purpose.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(ui::rad(ui::RADIUS_XL))
                    .border_1()
                    .border_color(theme::border_subtle()),
            );

        let mut dots = ui::labelled(
            div().id("market-hero-dots"),
            Role::TabList,
            t!("extensions-home-slides"),
        )
        .flex()
        .items_center()
        .gap(ui::sp(6.));
        for i in 0..n {
            let on = i == shown;
            let to = at - shown + i;
            dots = dots.child(
                ui::labelled(
                    div().id(("market-hero-dot", i)),
                    Role::Tab,
                    t!("extensions-home-slide", index = i + 1, count = n),
                )
                .aria_selected(on)
                .flex()
                .items_center()
                .justify_center()
                .h(px(12.))
                .w(px(if on { 20. } else { 12. }))
                .cursor_pointer()
                .child(
                    div()
                        .h(px(4.))
                        .w(px(if on { 16. } else { 4. }))
                        .rounded_full()
                        .bg(if on {
                            theme::text()
                        } else {
                            theme::text_faint()
                        }),
                )
                // action: none, moves this view's carousel.
                .on_click(cx.listener(move |this, _, _, cx| this.show_slide(to, cx))),
            );
        }
        let controls = div()
            .flex()
            .items_center()
            .justify_center()
            .gap(ui::sp(8.))
            .child(
                ui::icon_button(
                    "market-hero-prev",
                    "arrow-left01",
                    12.,
                    t!("extensions-home-prev"),
                )
                // action: none, moves this view's carousel.
                .on_click(cx.listener(move |this, _, _, cx| this.show_slide(at + n - 1, cx))),
            )
            .child(dots)
            .child(
                ui::icon_button(
                    "market-hero-next",
                    "arrow-right01",
                    12.,
                    t!("extensions-home-next"),
                )
                // action: none, moves this view's carousel.
                .on_click(cx.listener(move |this, _, _, cx| this.show_slide(at + 1, cx))),
            );

        Some(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .child(hero)
                .when(n > 1, |d| d.child(controls)),
        )
    }

    /// What is installed, as a strip of chips; Manage opens Installed.
    fn render_installed_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let x = self.claude.data.as_ref()?;
        let widgets: Vec<(String, String)> = self
            .ws
            .installed
            .keys()
            .map(|id| {
                let name = self
                    .ws
                    .cards
                    .data
                    .iter()
                    .flatten()
                    .find(|c| &c.id == id)
                    .map_or_else(|| id.clone(), |c| c.name.clone());
                (id.clone(), name)
            })
            .collect();
        let skill = |n: &str| (skill_short(n).to_string(), Kind::Skills);
        let mut others: Vec<(String, Kind)> = x.skills.iter().map(|k| skill(&k.name)).collect();
        if let Some(d) = &self.droid {
            others.extend(d.servers.iter().map(|m| (m.name.clone(), Kind::Servers)));
            others.extend(d.skills.iter().map(|k| (k.name.clone(), Kind::Skills)));
        }
        if let Some(p) = &self.plugins {
            others.extend(
                p.droid
                    .iter()
                    .map(|i| (droid_short(&i.id).to_string(), Kind::Plugins)),
            );
        }
        let all = chips(&x.servers, &x.plugins, &others, &widgets);
        if all.is_empty() {
            return None;
        }
        let total = self.installed_total().unwrap_or(all.len());
        let more = all.len().saturating_sub(CHIPS);
        // Chips that don't fit wrap onto a line that is cut off, so none
        // shows cut in half.
        let mut row = div()
            .flex()
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .h(px(ui::CONTROL_H))
            .items_center()
            .gap(ui::sp(6.))
            .overflow_hidden();
        for (i, chip) in all.into_iter().take(CHIPS).enumerate() {
            let (kind, widget) = (chip.kind, chip.widget.clone());
            let name = match chip.waiting {
                Some(w) => t!(
                    "extensions-home-chip-waiting",
                    name = &chip.name,
                    waiting = w.get().to_string()
                ),
                None => t!("extensions-home-chip-installed", name = &chip.name),
            };
            row = row.child(
                ui::labelled(div().id(("market-chip", i)), Role::Button, name)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(6.))
                    .h(px(ui::CONTROL_H))
                    .pl(ui::sp(4.))
                    .pr(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS_SM))
                    .bg(theme::fill_raised())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::fill_hover()))
                    .ty(Type::Label)
                    .text_color(theme::text())
                    .child(mark_tile(logos::mark(&chip.name, &chip.hint), 18.))
                    .child(chip.name.clone())
                    .when_some(chip.waiting, |d, w| {
                        d.child(
                            div()
                                .text_color(theme::text_subtle())
                                .child(format!("· {}", w.get())),
                        )
                        .child(div().size(px(6.)).rounded_full().bg(Tone::Warning.color()))
                    })
                    // action: none, opens a page of this view.
                    .on_click(cx.listener(move |this, _, _, cx| match &widget {
                        Some(id) => this.open_widget(id, cx),
                        None => {
                            this.go(Page::Installed, cx);
                            this.set_kind(kind, cx);
                        }
                    })),
            );
        }
        let more = (more > 0).then(|| {
            div()
                .flex_none()
                .ty(Type::Label)
                .text_color(theme::text_faint())
                .child(t!("extensions-home-more", count = more))
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .h(px(48.))
                .px(ui::sp(16.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(ui::sp(6.))
                        .ty(Type::Label)
                        .text_color(theme::text_subtle())
                        .child(t!("extensions-nav-installed"))
                        .child(
                            div()
                                .text_color(theme::text_faint())
                                .child(total.to_string()),
                        ),
                )
                .child(row)
                .children(more)
                .child(
                    more_link("market-manage", t!("extensions-home-manage"))
                        // action: none, switches this view's page.
                        .on_click(cx.listener(|this, _, _, cx| this.go(Page::Installed, cx))),
                ),
        )
    }

    /// The most installed plugins, two to a line.
    fn render_popular(&self, cx: &mut Context<Self>) -> Div {
        let picks: Vec<Item> = self
            .plugin_catalog()
            .into_iter()
            .flatten()
            .filter(|p| self.ms.everything || p.official)
            .take(POPULAR)
            .cloned()
            .map(Item::Plugin)
            .collect();
        let body: AnyElement = if picks.is_empty() {
            match self.catalog_error() {
                Some(e) => note(e, Tone::Danger).into_any_element(),
                None => ui::loading(self.catalog_wait()).into_any_element(),
            }
        } else {
            let mut grid = div().flex().flex_col().gap(ui::sp(CARD_GAP));
            for line in picks.chunks(2) {
                let mut row = div().flex().w_full().gap(ui::sp(CARD_GAP));
                for item in line {
                    row = row.child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .child(self.shelf_card(item, cx)),
                    );
                }
                if line.len() < 2 {
                    row = row.child(div().flex_1());
                }
                grid = grid.child(row);
            }
            grid.into_any_element()
        };
        section(
            t!("extensions-home-popular"),
            t!("extensions-home-popular-about"),
            Some(
                more_link("market-popular-all", t!("extensions-home-see-all"))
                    // action: none, switches this view's page.
                    .on_click(cx.listener(|this, _, _, cx| this.go(Page::Search, cx))),
            ),
        )
        .child(body)
    }

    /// A card in Popular: logo, name, one line, what it is and which agents
    /// use it, and Add.
    fn shelf_card(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = item.clone();
        let mut meta = vec![item.kind_word().to_string()];
        if let Item::Plugin(p) = item
            && let Some(c) = Cat::of_plugin(p)
        {
            meta.push(c.label().to_string());
        }
        // Browse installs plugins and servers for Claude Code (`card_action`).
        meta.push(t!("extensions-home-works-with").to_string());
        // A group, not a button: the Add inside is its own control. Its name
        // is the link to the details; the rest of the card is for the mouse.
        let link = item.clone();
        ui::labelled(
            div().id(SharedString::from(format!("market-pop-{}", item.key()))),
            Role::Group,
            t!(
                "extensions-home-card-name",
                name = item.title(),
                kind = item.kind_word().to_string()
            ),
        )
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(ui::sp(16.))
        .p(ui::sp(16.))
        .rounded(ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border())
        .bg(theme::background())
        .cursor_pointer()
        .hover(|d| {
            d.bg(theme::fill_raised())
                .border_color(theme::border_strong())
        })
        .child(mark_tile(item.mark(), 40.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(2.))
                .child(
                    ui::labelled(
                        div().id(SharedString::from(format!(
                            "market-pop-name-{}",
                            item.key()
                        ))),
                        Role::Link,
                        item.title(),
                    )
                    .truncate()
                    .ty(Type::Heading)
                    .text_color(theme::text())
                    .child(item.title())
                    // action: none, opens an item's details in this view.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_item(&link, window, cx)
                    })),
                )
                .child(
                    div()
                        .truncate()
                        .ty(Type::Body)
                        .text_color(theme::text_muted())
                        .child(item.blurb(90)),
                )
                .child(
                    div()
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(meta.join(" · ")),
                ),
        )
        .child(div().flex_none().child(self.home_action(item, cx)))
        // action: none, opens an item's details in this view.
        .on_click(cx.listener(move |this, _, window, cx| this.open_item(&target, window, cx)))
    }

    /// Add, or where the item stands once added.
    fn home_action(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let status = self.status(item);
        match status {
            ItemStatus::NotInstalled => {}
            ItemStatus::Ready => {
                return ui::status_dot(t!("extensions-home-added"), Tone::Success)
                    .flex_none()
                    .into_any_element();
            }
            other => {
                return ui::status_dot(other.word(), other.tone())
                    .flex_none()
                    .into_any_element();
            }
        }
        // Not for Droid, a spinner, or the refusal: as Browse's cards say.
        let busy = matches!(item, Item::Plugin(p) if self.op.as_deref() == Some(p.name.as_str()));
        if self.show == Show::Only(Agent::Droid) || busy {
            return self.card_action(item, ButtonKind::Outline, cx);
        }
        let target = item.clone();
        let refused = self.cannot_install(item.kind());
        ui::button(
            SharedString::from(format!("market-add-{}", item.key())),
            t!("extensions-home-add"),
            ButtonKind::Outline,
            self.op.is_none() && refused.is_none(),
        )
        .when(!matches!(item, Item::Server(_)), |b| {
            b.tooltip(ui::tip_text(
                refused.unwrap_or_else(|| self.install_tip(item.kind())),
            ))
        })
        // action: none, installs from this view's catalog, which only it has.
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            match &target {
                Item::Plugin(p) => this.install_plugin(p, cx),
                Item::Skill(k) => this.install_skill(k, cx),
                // A server asks what it needs first, in its details.
                Item::Server(_) => this.open_item(&target, window, cx),
            }
        }))
        .into_any_element()
    }

    /// Community widgets with their previews on sample data.
    fn render_widget_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let body: AnyElement = match &self.ws.cards.data {
            None if self.ws.cards.error.is_some() => return None,
            None => ui::loading(t!("extensions-market-loading-widgets")).into_any_element(),
            Some(cards) if cards.is_empty() => return None,
            Some(cards) => {
                let mut row = div().flex().w_full().gap(ui::sp(CARD_GAP));
                for card in cards.iter().take(WIDGETS) {
                    row = row.child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .child(self.home_widget_card(card, cx)),
                    );
                }
                for _ in cards.len().min(WIDGETS)..WIDGETS {
                    row = row.child(div().flex_1());
                }
                row.into_any_element()
            }
        };
        let all = self.widget_count().unwrap_or(0);
        Some(
            section(
                t!("extensions-nav-widgets"),
                t!("extensions-home-widgets-about"),
                (all > 0).then(|| {
                    more_link(
                        "market-widgets-all",
                        t!("extensions-home-widgets-all", count = all),
                    )
                    // action: none, switches this view's page.
                    .on_click(cx.listener(|this, _, _, cx| this.go(Page::Community, cx)))
                }),
            )
            .child(body),
        )
    }

    fn home_widget_card(&self, card: &Card, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = card.id.clone();
        let action: AnyElement = if let Some(v) = self.ws.installed.get(&card.id) {
            let word = if *v == card.version.version {
                t!("extensions-home-added")
            } else {
                t!("extensions-home-update")
            };
            ui::status_dot(word, Tone::Success)
                .flex_none()
                .into_any_element()
        } else {
            let id = card.id.clone();
            // Add opens the details: a widget never installs before its
            // needs were shown.
            ui::button(
                SharedString::from(format!("market-widget-add-{}", card.id)),
                t!("extensions-home-add"),
                ButtonKind::Outline,
                self.ws.adding.is_none(),
            )
            // action: none, opens a widget's details in this view.
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_widget(&id, cx);
            }))
            .into_any_element()
        };
        // A group, as Popular's cards are: Add is its own control.
        let link = card.id.clone();
        ui::labelled(
            div().id(SharedString::from(format!("market-widget-{}", card.id))),
            Role::Group,
            t!("extensions-home-widget-name", name = &card.name),
        )
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .gap(ui::sp(12.))
        .p(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border())
        .bg(theme::background())
        .cursor_pointer()
        .hover(|d| {
            d.bg(theme::fill_raised())
                .border_color(theme::border_strong())
        })
        .child(super::super::widgets::preview_box(card, 220.).h(px(PREVIEW_H)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .px(ui::sp(4.))
                .pb(ui::sp(2.))
                .child(mark_tile(super::super::widgets::mark(card), 24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            ui::labelled(
                                div().id(SharedString::from(format!(
                                    "market-widget-name-{}",
                                    card.id
                                ))),
                                Role::Link,
                                card.name.clone(),
                            )
                            .truncate()
                            .ty(Type::Label)
                            .text_color(theme::text())
                            .child(card.name.clone())
                            // action: none, opens a widget's details in this view.
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_widget(&link, cx)
                                },
                            )),
                        )
                        .child(super::super::widgets::byline(card, true)),
                )
                .child(action),
        )
        // action: none, opens a widget's details in this view.
        .on_click(cx.listener(move |this, _, _, cx| this.open_widget(&id, cx)))
    }

    /// The MCP servers Home counts: Browse's list once it is read, Arakun's
    /// own catalog until then, so the counts don't jump when Browse opens.
    fn home_servers(&self) -> Vec<marketplace::RegistryServer> {
        let read = self.server_list();
        if read.is_empty() {
            marketplace::catalog_servers()
        } else {
            read
        }
    }

    /// How many items each category has, across plugins and servers.
    fn category_counts(&self) -> HashMap<Cat, usize> {
        let mut counts = HashMap::new();
        for p in self
            .plugin_catalog()
            .into_iter()
            .flatten()
            .filter(|p| self.ms.everything || p.official)
        {
            if let Some(c) = Cat::of_plugin(p) {
                *counts.entry(c).or_default() += 1;
            }
        }
        for s in self.home_servers() {
            if let Some(c) = Cat::of_server(&s) {
                *counts.entry(c).or_default() += 1;
            }
        }
        counts
    }

    /// The nine categories, three to a line, as plain rows; the count shows
    /// on hover.
    fn render_categories(&self, cx: &mut Context<Self>) -> Div {
        let counts = self.category_counts();
        let mut grid = div().flex().flex_col().gap(ui::sp(4.));
        for line in Cat::ALL.chunks(3) {
            let mut row = div().flex().w_full().gap(ui::sp(CARD_GAP));
            for &cat in line {
                let n = counts.get(&cat).copied().unwrap_or(0);
                let group = SharedString::from(format!("market-cat-{cat:?}"));
                row = row.child(
                    ui::labelled(
                        div().id(group.clone()),
                        Role::Link,
                        t!(
                            "extensions-home-category-name",
                            category = cat.label().to_string(),
                            items = t!("extensions-home-items", count = n).to_string()
                        ),
                    )
                    .group(group.clone())
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(ui::sp(12.))
                    .h(px(40.))
                    .px(ui::sp(12.))
                    .rounded(ui::rad(ui::RADIUS))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::fill_hover()))
                    .child(icon(cat.icon(), 16.).text_color(theme::text_subtle()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Body)
                            .text_color(theme::text())
                            .child(cat.label()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .opacity(0.)
                            .group_hover(group, |s| s.opacity(1.))
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(n.to_string()),
                    )
                    // action: none, switches this view's page.
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Page::Category(cat), cx))),
                );
            }
            grid = grid.child(row);
        }
        section(t!("extensions-home-categories"), "".into(), None).child(grid)
    }

    /// The companies with the most here, in one row.
    fn render_publishers(&self, cx: &mut Context<Self>) -> Option<Div> {
        let plugins = self.plugin_catalog().map(Vec::as_slice).unwrap_or_default();
        let servers = self.home_servers();
        let cards = self.ws.cards.data.as_deref().unwrap_or_default();
        let counts = publisher::counts(
            plugins.iter(),
            servers.iter(),
            cards.iter().map(|c| c.author.as_str()),
        );
        if counts.is_empty() {
            return None;
        }
        let mut row = div().flex().w_full().gap(ui::sp(CARD_GAP));
        for (name, n) in counts.iter().take(PUBLISHERS) {
            let name = *name;
            let items = t!("extensions-home-items", count = *n);
            row = row.child(
                ui::labelled(
                    div().id(SharedString::from(format!("market-pub-{name}"))),
                    Role::Button,
                    t!(
                        "extensions-home-publisher-name",
                        name = name,
                        items = items.as_ref()
                    ),
                )
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(ui::sp(12.))
                .p(ui::sp(12.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border())
                .bg(theme::background())
                .cursor_pointer()
                .hover(|d| {
                    d.bg(theme::fill_raised())
                        .border_color(theme::border_strong())
                })
                .child(mark_tile(logos::mark(name, ""), 32.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(ui::sp(4.))
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .ty(Type::Label)
                                        .text_color(theme::text())
                                        .child(name),
                                )
                                .child(
                                    icon("checkmark-circle02", 12.).text_color(Tone::Info.color()),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(items),
                        ),
                )
                // action: none, switches this view's page.
                .on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.go(Page::Publisher(name.to_string()), cx)
                    }),
                ),
            );
        }
        for _ in counts.len().min(PUBLISHERS)..PUBLISHERS {
            row = row.child(div().flex_1());
        }
        Some(
            section(
                t!("extensions-home-publishers"),
                t!("extensions-home-publishers-about"),
                None,
            )
            .child(row),
        )
    }
}

/// A row's heading: its title, a quiet line, and a link at the end.
fn section(title: SharedString, sub: SharedString, end: Option<Stateful<Div>>) -> Div {
    div().flex().flex_col().gap(ui::sp(12.)).child(
        div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .child(
                div()
                    .flex_none()
                    .ty(Type::Heading)
                    .text_color(theme::text())
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(sub),
            )
            .children(end),
    )
}

/// "See all ›": a quiet link at the end of a row.
fn more_link(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    ui::labelled(div().id(id), Role::Link, label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(ui::sp(4.))
        .h(px(ui::CONTROL_H))
        .px(ui::sp(6.))
        .rounded(ui::rad(ui::RADIUS_SM))
        .cursor_pointer()
        .ty(Type::Label)
        .text_color(theme::text_subtle())
        .hover(|d| d.text_color(theme::text()).bg(theme::fill_hover()))
        .child(label)
        .child(icon("arrow-right01", 10.).text_color(theme::text_faint()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::claude_ext::Scope;

    fn server(name: &str, scope: Scope, health: Health) -> Server {
        Server {
            name: name.into(),
            scope,
            transport: "http".into(),
            target: String::new(),
            headers: Vec::new(),
            env: Vec::new(),
            health,
            rules: Vec::new(),
            diagnosis: None,
        }
    }

    fn plugin(id: &str) -> ClaudePlugin {
        ClaudePlugin {
            id: id.into(),
            version: "1".into(),
            scope: "user".into(),
            enabled: true,
            path: PathBuf::new(),
            skills: 0,
            agents: 0,
            commands: 0,
            hooks: false,
            servers: Vec::new(),
        }
    }

    #[test]
    fn the_picks_come_first_and_widgets_fill_the_rest() {
        let widgets = [("token-budget", 10), ("ci-status", 5), ("pr-queue", 50)];
        let plugins = ["frontend-design@claude-plugins-official"];
        let s = slides(CURATED, &widgets, &plugins);
        assert_eq!(
            s,
            vec![
                Slide::Widget(1, Some(0)),
                Slide::Plugin(0, Some(2)),
                // Most installed first.
                Slide::Widget(2, None),
                Slide::Widget(0, None),
            ]
        );
    }

    #[test]
    fn without_any_pick_the_most_installed_widgets_show() {
        let widgets = [("a", 1), ("b", 9), ("c", 5), ("d", 7), ("e", 3)];
        let s = slides(CURATED, &widgets, &[]);
        assert_eq!(
            s,
            vec![
                Slide::Widget(1, None),
                Slide::Widget(3, None),
                Slide::Widget(2, None),
                Slide::Widget(4, None),
            ]
        );
        assert!(slides(CURATED, &[], &[]).is_empty());
    }

    #[test]
    fn the_strip_puts_what_waits_on_you_first() {
        let servers = vec![
            server("github", Scope::User, Health::Connected),
            server("figma", Scope::User, Health::NeedsAuth),
            // A connector nobody signed in to is not installed.
            server("claude.ai Gmail", Scope::ClaudeAi, Health::NeedsAuth),
            // A plugin's server counts as its plugin.
            server("plugin:sentry:sentry", Scope::User, Health::NeedsAuth),
        ];
        let plugins = vec![plugin("sentry@claude-plugins-official")];
        let widgets = vec![("ci-status".to_string(), "CI status".to_string())];
        let c = chips(&servers, &plugins, &[], &widgets);
        let names: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["sentry", "figma", "github", "CI status"]);
        assert_eq!(c[0].waiting, Some(SIGN_IN));
        assert_eq!(c[1].waiting, Some(SIGN_IN));
        assert_eq!(c[2].waiting, None);
        assert_eq!(c[0].kind, Kind::Plugins);
    }

    #[test]
    fn the_strip_lists_an_item_once() {
        let servers = vec![
            server("linear", Scope::User, Health::Connected),
            server("Linear", Scope::Project, Health::Pending),
        ];
        let c = chips(&servers, &[], &[], &[]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].waiting, Some(APPROVE));
    }

    #[test]
    fn the_strip_has_skills_and_what_only_droid_has() {
        let servers = vec![server("github", Scope::User, Health::Connected)];
        let others = vec![
            ("pdf".to_string(), Kind::Skills),
            // Droid has it too: still one chip.
            ("GitHub".to_string(), Kind::Servers),
            ("droid-only".to_string(), Kind::Plugins),
        ];
        let c = chips(&servers, &[], &others, &[]);
        let names: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["github", "pdf", "droid-only"]);
        assert_eq!(c[1].kind, Kind::Skills);
        assert_eq!(c[2].kind, Kind::Plugins);
    }
}
