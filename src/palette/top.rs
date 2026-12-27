//! The row the palette is on, drawn large: what it is, what it shows
//! (`preview`), and what changes in place. And the cards of the home: the
//! pile of requests, the session on screen and the profiles.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    div, px, relative,
};

use super::view::{id_of, lead};
use super::*;
use crate::t;
use crate::theme;
use crate::ui::icon;
use crate::ui::motion;
use crate::ui::{self as kit, Type, Typography as _};

/// Profiles and color schemes on one line.
const TILES: usize = 4;
const SCHEMES: usize = 7;
/// Project icons a profile's tile shows.
const ICONS: usize = 6;
/// An answer longer than this takes a line of its own.
const SHORT_ANSWER: usize = 24;

fn badge(b: &now::Badge, unit: f32) -> AnyElement {
    kit::project_badge(b.image.as_deref(), b.bits, unit, b.color)
}

/// `items` in lines of `n`, each as wide as the rest.
fn lines(items: Vec<AnyElement>, n: usize) -> Vec<gpui::Div> {
    let mut out = Vec::new();
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        let mut line: Vec<AnyElement> = items.by_ref().take(n).collect();
        // The last line keeps the width of the ones over it.
        if !out.is_empty() {
            while line.len() < n {
                line.push(div().flex_1().min_w_0().into_any_element());
            }
        }
        out.push(div().flex().gap(crate::ui::sp(8.)).children(line));
    }
    out
}

/// The line under an opened row's title.
fn top_sub(item: &Item) -> SharedString {
    match &item.preview {
        Preview::Session { place, .. } | Preview::Run { place, .. } => place.clone().into(),
        Preview::Pull { repo, number, .. } => format!("{repo} · #{number}").into(),
        Preview::Command { blurb, .. } | Preview::View { blurb, .. } => blurb.clone().into(),
        Preview::Setting { path, .. } | Preview::Project { path, .. } => path.clone().into(),
        Preview::Branch { detail, .. } => detail.clone().into(),
        Preview::Memory { scope, id, age, .. } => t!(
            "palette-eyebrow-memory",
            id = id.clone(),
            scope = scope.clone(),
            age = age.clone()
        ),
        Preview::File { .. } => item.meta.clone(),
        _ => item.sub.clone(),
    }
}

impl Palette {
    /// What the row the palette is on shows under its title. Nothing at home,
    /// where the rows are for going to.
    pub(super) fn detail(&mut self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let entry = self.selected_entry()?.clone();
        (entry.card.is_some() || !self.at_home(cx)).then(|| self.preview_body(&entry, cx))
    }

    /// Nothing typed or picked: the home.
    pub(super) fn at_home(&self, cx: &App) -> bool {
        self.query(cx).is_empty()
            && self.scope.is_none()
            && self.pages.is_empty()
            && self.tab == Tab::All
    }

    pub(super) fn render_top(
        &self,
        i: usize,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let e = &self.entries[i];
        let item = &e.item;
        let sub = match &item.preview {
            Preview::Schemes => {
                let shown = self.shown_scheme();
                self.seed
                    .look
                    .schemes
                    .iter()
                    .find(|p| p.id == shown)
                    .map(|p| p.name.clone().into())
                    .unwrap_or_default()
            }
            Preview::RailWidth => t!(
                "palette-width-px",
                width = self.shown_width().round() as i64
            ),
            _ => top_sub(item),
        };
        let tile = match (&item.preview, &item.lead) {
            (Preview::Profile { id }, _) => self
                .seed
                .now
                .groups
                .as_ref()
                .and_then(|g| g.tile(id)?.projects.first())
                .map(|p| badge(&p.badge, 2.5))
                .unwrap_or_else(|| lead(&item.lead)),
            (_, Lead::Icon(name, tint)) => {
                icon(name, 18.).text_color(tint.color()).into_any_element()
            }
            (_, other) => lead(other),
        };
        let head = kit::top_head(
            tile,
            kit::row_title(item.title.clone(), &e.ranges, true, false),
            sub,
        )
        .child(
            kit::row_end(true)
                .when_some(item.pill.clone(), |d, (text, tint)| {
                    d.child(kit::palette_pill(text, tint.color()))
                })
                .when(self.pins.has(&item.key), |d| {
                    d.child(icon("pin", 12.).text_color(theme::text_faint()))
                })
                .when(!item.keys.is_empty(), |d| {
                    d.child(kit::shortcut(&item.keys))
                })
                .when_some(item.toggle, |d, on| d.child(kit::switch(on)))
                .child(kit::keycap("↵")),
        );
        kit::palette_top(
            ElementId::NamedInteger("palette-top".into(), i as u64),
            item.title.clone(),
        )
        .when(!item.sub.is_empty(), |d| {
            d.aria_description(item.sub.clone())
        })
        .when_some(item.toggle, |d, on| d.aria_toggled(crate::ui::toggled(on)))
        .child(head)
        .when(!body.is_empty(), |d| d.child(self.arrive(&item.key, body)))
        // action: none, runs the row's own target, which is one.
        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
            this.click_row(i, ev, cx);
        }))
        .into_any_element()
    }

    /// `body` fading in under the title of the row `key`.
    pub(super) fn arrive(&self, key: &str, body: Vec<AnyElement>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(crate::ui::sp(12.))
            .children(body)
            .with_animation(
                ElementId::NamedInteger("palette-detail".into(), id_of(key)),
                Animation::new(motion::FAST),
                |d, t| d.opacity(motion::ease_out(t)),
            )
            .into_any_element()
    }

    // ---- requests -----------------------------------------------------------------------

    /// The request the pile is on, with the edges of the ones under it.
    pub(super) fn render_need(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(ask) = self.ask() else {
            return div().into_any_element();
        };
        let selected = i == self.selected;
        let armed = self.armed();
        let stacked =
            ask.choices.len() > 3 || ask.choices.iter().any(|c| c.chars().count() > SHORT_ANSWER);
        let answers = ask.choices.iter().enumerate().map(|(n, label)| {
            let call = ask.call.clone();
            kit::answer_button(
                ElementId::NamedInteger("palette-answer".into(), n as u64),
                label.clone(),
                selected && armed == Some(n),
            )
            .when(stacked, |d| d.flex_none().w_full())
            // action: none, answers the session's own request.
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.give_answer(&call, n, cx);
            }))
        });
        let footer = if ask.choices.is_empty() {
            kit::answer_button("palette-answer-open", t!("palette-need-open"), false)
                // action: none, opens the session as Enter here does.
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.enter_ask(cx);
                }))
                .into_any_element()
        } else {
            div()
                .flex()
                .when(stacked, |d| d.flex_col())
                .gap(crate::ui::sp(8.))
                .children(answers)
                .into_any_element()
        };
        let under = self.seed.now.asks.len().saturating_sub(1).min(2);
        let edge = |inset: f32| {
            div()
                .mx(crate::ui::sp(inset))
                .h(px(7.))
                .rounded_b(crate::ui::rad(kit::RADIUS))
                .border_1()
                .border_t_0()
                .border_color(theme::border_subtle())
        };
        let card = kit::palette_card(
            ElementId::NamedInteger("palette-card".into(), i as u64),
            ask.asks.clone(),
            false,
        )
        .flex_col()
        .items_stretch()
        .my(px(0.))
        // The one place the border is the text color: it is what the person
        // came for.
        .when(selected, |d| d.border_color(theme::border_strong()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .ty(Type::Label)
                .child(badge(&ask.badge, 2.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::text_muted())
                        .child(ask.title.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::text_faint())
                        .child(ask.place.clone()),
                ),
        )
        .child(kit::top_text(div().line_clamp(3).child(ask.asks.clone())))
        .when(!ask.code.is_empty(), |d| {
            d.child(
                kit::code_well().children(
                    ask.code
                        .iter()
                        .map(|l| kit::code_line(None, l.clone(), theme::text())),
                ),
            )
        })
        .when_some(ask.why.clone(), |d, why| {
            d.child(kit::preview_text(why).line_clamp(2))
        })
        .child(footer)
        // action: none, only puts the selection on the pile.
        .on_click(cx.listener(move |this, _, _, cx| {
            this.put_back(cx);
            this.selected = i;
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(card)
            .when(under > 0, |d| d.child(edge(12.)))
            .when(under > 1, |d| d.child(edge(24.)))
            .pb(crate::ui::sp(6.))
            .with_animation(
                ElementId::NamedInteger("palette-need".into(), id_of(&ask.call)),
                Animation::new(motion::BASE),
                |d, t| {
                    let (opacity, offset) = motion::enter_at(t, motion::From::Below, 8.);
                    d.opacity(opacity).mt(px(offset))
                },
            )
            .into_any_element()
    }

    // ---- strips -------------------------------------------------------------------------

    pub(super) fn render_strip(
        &self,
        strip: Strip,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match strip {
            Strip::Here => self.render_here(range, cx),
            Strip::Profiles => self.render_profiles(range, cx),
        }
    }

    fn render_here(&self, range: Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let Some(here) = &self.seed.now.here else {
            return div().into_any_element();
        };
        let buttons = range.map(|i| {
            let item = &self.entries[i].item;
            let selected = i == self.selected;
            div()
                .id(ElementId::NamedInteger("palette-here".into(), i as u64))
                .role(gpui::Role::ListBoxOption)
                .aria_label(item.title.clone())
                .aria_selected(selected)
                .flex()
                .flex_none()
                .items_center()
                .gap(crate::ui::sp(6.))
                .h(px(30.))
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(kit::RADIUS))
                .ty(Type::Label)
                .text_color(if selected {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .cursor_pointer()
                .when(selected, |d| d.bg(theme::fill_selected()))
                .when(!selected, |d| d.hover(|s| s.bg(theme::fill_hover())))
                .child(lead(&item.lead))
                .child(item.title.clone())
                // action: none, runs the row's own target, which is one.
                .on_click(cx.listener(move |this, _, _, cx| this.click(i, cx)))
        });
        let changed = here.added > 0 || here.removed > 0;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(12.))
            .py(crate::ui::sp(6.))
            .pl(crate::ui::sp(12.))
            .pr(crate::ui::sp(6.))
            .rounded(crate::ui::rad(kit::RADIUS_LG))
            .bg(theme::fill_raised())
            .child(lead(if here.working {
                &Lead::Working
            } else {
                &Lead::Idle
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Body)
                    .text_color(theme::text())
                    .child(here.title.clone()),
            )
            .map(|d| match here.steps {
                Some((done, all)) => d
                    .child(kit::step_bar(done as f32 / all.max(1) as f32, 88.))
                    .child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(t!("palette-need-of", at = done, count = all)),
                    ),
                None if changed => d.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(crate::ui::sp(6.))
                        .child(kit::mono(
                            format!("+{}", here.added),
                            theme::success().into(),
                        ))
                        .when(here.removed > 0, |d| {
                            d.child(kit::mono(
                                format!("−{}", here.removed),
                                theme::error().into(),
                            ))
                        }),
                ),
                None => d,
            })
            .child(div().flex_1())
            .children(buttons)
            .into_any_element()
    }

    fn render_profiles(&self, range: Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let Some(groups) = &self.seed.now.groups else {
            return div().into_any_element();
        };
        let all: usize =
            groups.others.len() + groups.tiles.iter().map(|t| t.projects.len()).sum::<usize>();
        let shown = match &self.tried {
            Some(Tweak::Profile(id)) => id,
            _ => &groups.shown,
        };
        let tiles = range
            .map(|i| {
                let item = &self.entries[i].item;
                let id = match &item.target {
                    Target::Profile(id) => id.clone(),
                    _ => None,
                };
                let on = id == *shown;
                let selected = i == self.selected;
                let tile = id.as_deref().and_then(|id| groups.tile(id));
                let icons = div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .h(px(16.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle());
                let icons = match tile {
                    Some(t) if !t.projects.is_empty() => icons
                        .children(t.projects.iter().take(ICONS).map(|p| badge(&p.badge, 2.)))
                        .when(t.projects.len() > ICONS, |d| {
                            d.child(format!("+{}", t.projects.len() - ICONS))
                        }),
                    Some(_) => icons.child(t!("profiles-projects", count = 0)),
                    None => icons.child(t!("profiles-projects", count = all)),
                };
                div()
                    .id(ElementId::NamedInteger("palette-profile".into(), i as u64))
                    .role(gpui::Role::ListBoxOption)
                    .aria_label(item.title.clone())
                    .aria_selected(selected)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(8.))
                    .p(crate::ui::sp(12.))
                    .rounded(crate::ui::rad(kit::RADIUS_LG))
                    .border_1()
                    .border_color(if selected {
                        theme::border_strong()
                    } else {
                        theme::border_subtle()
                    })
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::fill_selected()))
                    .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .ty(Type::Body)
                                    .text_color(theme::text())
                                    .child(item.title.clone()),
                            )
                            .when(tile.is_some_and(|t| t.needs), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::accent()),
                                )
                            }),
                    )
                    .child(icons)
                    // action: none, runs the row's own target, which is one.
                    .on_click(cx.listener(move |this, _, _, cx| this.click(i, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(crate::ui::sp(8.))
            .children(lines(tiles, TILES))
            .into_any_element()
    }

    // ---- cards --------------------------------------------------------------------------

    /// Asking an agent: a line after what was found, and once it is picked,
    /// or for a sentence, the session it would start.
    pub(super) fn render_ask(
        &self,
        i: usize,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let q = self.query(cx);
        let model = self
            .model_chip()
            .map(|(_, l)| l)
            .unwrap_or_else(|| self.seed.agent.clone());
        let title = t!(
            "palette-ask-about",
            model = model.clone(),
            query = q.clone()
        );
        if i != self.selected {
            let line = kit::palette_row(
                ElementId::NamedInteger("palette-card".into(), i as u64),
                title.clone(),
                false,
            )
            .child(kit::lead_icon("sparkles", Tint::Neutral))
            .child(kit::row_title(title, &[], false, false))
            .child(kit::row_end(false).child(kit::shortcut(&["Ctrl", "↵"])))
            // action: none, opens this card, which asks the agent.
            .on_click(cx.listener(move |this, _, _, cx| this.click(i, cx)));
            return div()
                .flex_none()
                .when(i > 0, |d| {
                    d.mt(crate::ui::sp(8.))
                        .pt(crate::ui::sp(8.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                })
                .child(line)
                .into_any_element();
        }
        let chip = |id: &'static str, lead: AnyElement, label: String| {
            div()
                .id(id)
                .flex()
                .min_w_0()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(30.))
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(kit::RADIUS))
                .bg(theme::fill_raised())
                .ty(Type::Label)
                .text_color(theme::text())
                .child(lead)
                .child(div().min_w_0().truncate().child(label))
        };
        let quiet = |name| {
            icon(name, 14.)
                .text_color(theme::text_subtle())
                .into_any_element()
        };
        let branch = self.branch_chip();
        kit::palette_top(
            ElementId::NamedInteger("palette-card".into(), i as u64),
            title,
        )
        .child(kit::top_text(div().line_clamp(3).child(q)))
        .children((!body.is_empty()).then(|| self.arrive("card:ask", body)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .when(!self.seed.project.is_empty(), |d| {
                    d.child(chip(
                        "palette-ask-project",
                        quiet("folder01"),
                        self.seed.project.clone(),
                    ))
                })
                .when_some(branch, |d, b| {
                    d.child(chip("palette-ask-branch", quiet("git-branch"), b))
                })
                .child(
                    chip("palette-ask-model", quiet("sparkles"), model.clone())
                        .role(gpui::Role::Button)
                        .aria_label(t!("palette-ask-model", model = model))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::fill_hover()))
                        // action: none, the next model for this question.
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.next_model(cx);
                        })),
                )
                .child(div().flex_1())
                .child(
                    kit::answer_button("palette-ask-start", t!("palette-ask-start"), true)
                        .flex_none()
                        // action: none, asks the agent as Enter here does.
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.ask_agent(cx);
                        })),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.click(i, cx)))
        .into_any_element()
    }

    /// "move maps to harbor", from where to where.
    pub(super) fn render_move(
        &self,
        i: usize,
        m: &now::Move,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = t!("palette-move-title", project = m.project.name.to_string());
        let side = |s: &now::Side, leaves: bool| {
            let mut icons: Vec<AnyElement> = s
                .projects
                .iter()
                .filter(|p| p.path != m.project.path)
                .take(ICONS)
                .map(|p| badge(&p.badge, 2.))
                .collect();
            // The one that moves: gone here, there already.
            icons.push(
                div()
                    .when(leaves, |d| d.opacity(0.3))
                    .child(badge(&m.project.badge, 2.))
                    .into_any_element(),
            );
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(crate::ui::sp(8.))
                .p(crate::ui::sp(12.))
                .rounded(crate::ui::rad(kit::RADIUS))
                .bg(theme::fill_raised())
                .child(
                    div()
                        .truncate()
                        .ty(Type::Body)
                        .text_color(theme::text())
                        .child(s.name.clone()),
                )
                .child(div().flex().gap(crate::ui::sp(6.)).children(icons))
        };
        kit::palette_top(
            ElementId::NamedInteger("palette-card".into(), i as u64),
            title.clone(),
        )
        .child(
            kit::top_head(
                badge(&m.project.badge, 2.5),
                div().truncate().child(title),
                t!(
                    "palette-move-sub",
                    from = m.from.name.to_string(),
                    to = m.to.name.to_string()
                ),
            )
            .child(kit::keycap("↵")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .child(side(&m.from, true))
                .child(icon("arrow-right01", 14.).text_color(theme::text_subtle()))
                .child(side(&m.to, false)),
        )
        // action: none, runs the move, which is an action.
        .on_click(cx.listener(move |this, _, _, cx| this.click(i, cx)))
        .into_any_element()
    }

    // ---- in place -----------------------------------------------------------------------

    /// A profile's projects, each opening with a click.
    pub(super) fn profile_body(&self, id: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(tile) = self.seed.now.groups.as_ref().and_then(|g| g.tile(id)) else {
            return Vec::new();
        };
        if tile.projects.is_empty() {
            return Vec::new();
        }
        let chips = tile.projects.iter().enumerate().map(|(n, p)| {
            let open = p.open.clone();
            div()
                .id(ElementId::NamedInteger("palette-member".into(), n as u64))
                .role(gpui::Role::Button)
                .aria_label(p.name.clone())
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(30.))
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(kit::RADIUS))
                .bg(theme::fill_raised())
                .hover(|s| s.bg(theme::fill_hover()))
                .cursor_pointer()
                .ty(Type::Label)
                .text_color(theme::text_muted())
                .child(badge(&p.badge, 1.75))
                .child(p.name.clone())
                // action: none, opens the project as its own row does.
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(PaletteEvent::Run {
                        target: open.clone(),
                        keep: false,
                    });
                }))
        });
        vec![
            div()
                .flex()
                .flex_wrap()
                .gap(crate::ui::sp(8.))
                .children(chips)
                .into_any_element(),
        ]
    }

    /// The color schemes. A click or an arrow shows one in the whole window.
    pub(super) fn schemes_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shown_scheme();
        let tiles = self
            .seed
            .look
            .schemes
            .iter()
            .enumerate()
            .map(|(n, p)| {
                let on = p.id == shown;
                let id = p.id.clone();
                div()
                    .id(ElementId::NamedInteger("palette-scheme".into(), n as u64))
                    .role(gpui::Role::RadioButton)
                    .aria_label(p.name.clone())
                    .aria_toggled(crate::ui::toggled(on))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(6.))
                    .p(crate::ui::sp(4.))
                    .rounded(crate::ui::rad(kit::RADIUS_LG))
                    .border_1()
                    .border_color(if on {
                        theme::border_strong()
                    } else {
                        theme::border_subtle()
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fill_hover()))
                    .child(crate::customize_view::scheme_picture(p))
                    .child(
                        div()
                            .truncate()
                            .px(crate::ui::sp(2.))
                            .ty(Type::Caption)
                            .text_color(if on {
                                theme::text()
                            } else {
                                theme::text_muted()
                            })
                            .child(p.name.clone()),
                    )
                    // action: none, shows the scheme until Enter or Esc.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.try_out(Tweak::Scheme(id.clone()), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .children(lines(tiles, SCHEMES))
            .into_any_element()
    }

    /// The sidebar's width, which the window follows while it changes.
    pub(super) fn width_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let (min, max) = self.seed.look.widths;
        let at = (self.shown_width() - min) / (max - min).max(1.);
        let palette = cx.entity().downgrade();
        let end = |w: f32| {
            div()
                .flex_none()
                .ty(Type::Caption)
                .text_color(theme::text_faint())
                .child(t!("palette-width-px", width = w.round() as i64))
        };
        div()
            .id("palette-width")
            // a11y: not a control, it keeps the slider's clicks off the row.
            // action: none, it stops a click.
            .on_click(|_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .gap(crate::ui::sp(12.))
            .child(end(min))
            .child(div().flex_1().child(kit::slider(
                "palette-width-slider",
                at,
                div().w(relative(at)).h_full().bg(theme::text_subtle()),
                theme::text(),
                move |t, _, cx| {
                    let w = (min + t * (max - min)).round();
                    let _ = palette.update(cx, |p, cx| p.try_out(Tweak::RailWidth(w), cx));
                },
            )))
            .child(end(max))
            .into_any_element()
    }
}
