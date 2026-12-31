//! The templates New bot can start from: the person's own and Arakun's, in a
//! list, with what the one picked does beside it.

use std::path::Path;

use super::super::bot_look::avatar;
use super::super::bot_templates;
use super::*;
use crate::bots::template::Template;

/// The list's width.
const LIST: f32 = 264.;

pub(super) struct Gallery {
    /// The person's, then Arakun's.
    all: Vec<Template>,
    /// How many of them are the person's.
    mine: usize,
    picked: usize,
    pub query: Entity<TextInput>,
    /// Rename or Delete shows for the one picked.
    menu: bool,
    renaming: bool,
    pub new_name: Entity<TextInput>,
}

impl Gallery {
    pub fn new(root: &Path, cx: &mut Context<BotForm>) -> Self {
        let field =
            |hint, cx: &mut Context<BotForm>| cx.new(|cx| TextInput::new(hint, cx).tab_stop());
        let mut gallery = Self {
            all: Vec::new(),
            mine: 0,
            picked: 0,
            query: field(t!("bots-tpl-search"), cx),
            menu: false,
            renaming: false,
            new_name: field(t!("bots-tpl-name-placeholder"), cx),
        };
        gallery.read(root);
        gallery
    }

    pub fn read(&mut self, root: &Path) {
        self.all = template::list(root);
        self.mine = self.all.len();
        self.all.extend(bot_templates::all(unix_now()));
        self.picked = self.picked.min(self.all.len() - 1);
        (self.menu, self.renaming) = (false, false);
    }

    pub fn has_mine(&self, title: &str) -> bool {
        self.all[..self.mine]
            .iter()
            .any(|t| t.title.eq_ignore_ascii_case(title))
    }

    /// The ones that say `query`, by their place.
    fn found(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let says = |t: &Template| format!("{} {}", t.title, t.line).to_lowercase();
        (0..self.all.len())
            .filter(|i| says(&self.all[*i]).contains(&query))
            .collect()
    }
}

impl BotForm {
    pub(super) fn on_gallery_input(
        &mut self,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let naming = *input == self.gallery.new_name;
        let found = self.gallery.found(self.gallery.query.read(cx).text());
        let at = found.iter().position(|i| *i == self.gallery.picked);
        match ev {
            InputEvent::Submit | InputEvent::SubmitAlt if naming => self.rename(window, cx),
            InputEvent::Cancel if naming => self.stop_renaming(window, cx),
            InputEvent::Submit | InputEvent::SubmitAlt if at.is_some() => {
                self.use_template(window, cx);
            }
            InputEvent::Changed if !naming && at.is_none() => {
                if let Some(first) = found.first() {
                    self.gallery.picked = *first;
                }
            }
            InputEvent::Down | InputEvent::Up if !naming => {
                let next = match (at, ev) {
                    (None, _) => 0,
                    (Some(at), InputEvent::Down) => at + 1,
                    (Some(at), _) => at.saturating_sub(1),
                };
                if let Some(i) = found.get(next) {
                    self.gallery.picked = *i;
                }
            }
            InputEvent::Cancel => self.step_back(window, cx),
            InputEvent::Complete => window.focus_next(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Fills the form in with the template picked.
    fn use_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.gallery.all[self.gallery.picked].clone();
        let mut name = t.name.clone();
        for n in 2.. {
            if !self.is_taken(&name) {
                break;
            }
            name = format!("{} {n}", t.name);
        }
        for (input, text) in [(&self.name, &name), (&self.identity, &t.identity)] {
            input.update(cx, |i, cx| i.set_text(text.clone(), cx));
        }
        self.picture = t.picture;
        self.picked = true;
        self.autonomy = t.autonomy;
        self.agents = agents(&t.agent.kind);
        self.agent = t.agent;
        let now = unix_now();
        self.rows = t
            .automations
            .into_iter()
            .map(|a| Row {
                id: None,
                automation: Automation {
                    created: now,
                    checked: now,
                    ..a
                },
                changed: true,
            })
            .collect();
        // It has to look somewhere: the project the person was in.
        self.repos = self
            .known
            .iter()
            .filter(|k| k.repo.path == self.here)
            .map(|k| k.repo.clone())
            .collect();
        self.template = Some(t.title.into());
        self.opened = Some(self.filled(cx));
        self.go(Page::In(Section::General), window, cx);
        window.focus(&self.identity.focus_handle(cx), cx);
    }

    fn stop_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery.renaming = false;
        self.error = None;
        window.focus(&self.gallery.query.focus_handle(cx), cx);
        cx.notify();
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = Self::typed(&self.gallery.new_name, cx);
        let from = self.gallery.all[self.gallery.picked].title.clone();
        match template::rename(&store::root(), &from, &to) {
            Ok(()) => {
                self.gallery.read(&store::root());
                self.stop_renaming(window, cx);
            }
            Err(why) => self.error = Some(t!("bots-auto-not-saved", why = why)),
        }
        cx.notify();
    }

    fn render_template_row(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.gallery.all[i];
        let on = i == self.gallery.picked;
        div()
            .id(("bot-template", i))
            .map(|d| ui::labelled(d, gpui::Role::ListItem, format!("{}. {}", t.title, t.line)))
            .aria_selected(on)
            .map(ui::focusable)
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(40.))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS))
            .cursor_pointer()
            .ty(Type::Body)
            .map(|d| match on {
                true => d
                    .bg(theme::fill_selected())
                    .font_weight(FontWeight::SEMIBOLD),
                false => d
                    .text_color(theme::text_muted())
                    .hover(|d| d.bg(theme::fill_hover())),
            })
            .child(avatar(&t.picture, 26.))
            .child(div().flex_1().min_w_0().truncate().child(t.title.clone()))
            // action: none, shows it in this dialog; twice uses it.
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                this.gallery.picked = i;
                (this.gallery.menu, this.gallery.renaming) = (false, false);
                if ev.click_count() > 1 {
                    this.use_template(window, cx);
                }
                cx.notify();
            }))
    }

    fn render_template_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let found = self.gallery.found(self.gallery.query.read(cx).text());
        let searching = !self.gallery.query.read(cx).text().trim().is_empty();
        let mut list = div()
            .id("bot-form-gallery")
            .role(gpui::Role::List)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(ui::sp(2.));
        let heading = |label: SharedString| {
            quiet(label)
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .px(ui::sp(8.))
                .pt(ui::sp(12.))
                .pb(ui::sp(6.))
        };
        let (mine, theirs): (Vec<usize>, Vec<usize>) =
            found.iter().partition(|i| **i < self.gallery.mine);
        if !mine.is_empty() || !searching {
            list = list.child(heading(t!("bots-tpl-yours")));
        }
        if self.gallery.mine == 0 && !searching {
            list = list.child(
                quiet(t!("bots-tpl-none"))
                    .flex_none()
                    .mx(ui::sp(4.))
                    .p(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::border()),
            );
        }
        for i in mine {
            list = list.child(self.render_template_row(i, cx));
        }
        if !theirs.is_empty() {
            list = list.child(heading(t!("bots-tpl-arakun")));
        }
        for i in theirs {
            list = list.child(self.render_template_row(i, cx));
        }
        if found.is_empty() {
            list = list.child(quiet(t!("bots-tpl-no-match")).p(ui::sp(8.)));
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LIST))
            .h_full()
            .p(ui::sp(12.))
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(
                ui::field()
                    .flex_none()
                    .child(icon("search01", 14.).text_color(theme::text_subtle()))
                    .child(div().flex_1().min_w_0().child(self.gallery.query.clone())),
            )
            .child(list)
    }

    /// Rename and Delete, for one of the person's own.
    fn render_template_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = ui::menu_panel("bot-template-menu", 160.)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.gallery.menu = false;
                cx.notify();
            }))
            .child(
                ui::menu_item(
                    "bot-template-rename",
                    "pencil-edit01",
                    t!("bots-tpl-rename"),
                    false,
                    true,
                )
                // action: none, names it in this dialog.
                .on_click(cx.listener(|this, _, window, cx| {
                    let title = this.gallery.all[this.gallery.picked].title.clone();
                    (this.gallery.menu, this.gallery.renaming) = (false, true);
                    this.gallery.new_name.update(cx, |i, cx| {
                        i.set_text(title, cx);
                        i.select_all_text(cx);
                    });
                    window.focus(&this.gallery.new_name.focus_handle(cx), cx);
                    cx.notify();
                })),
            )
            .child(
                ui::menu_item(
                    "bot-template-delete",
                    "delete02",
                    t!("automations-delete"),
                    true,
                    true,
                )
                // action: none, the bots made from it stay.
                .on_click(cx.listener(|this, _, _, cx| {
                    let title = this.gallery.all[this.gallery.picked].title.clone();
                    if let Err(why) = template::remove(&store::root(), &title) {
                        this.error = Some(t!("bots-auto-not-saved", why = why));
                    }
                    this.gallery.read(&store::root());
                    cx.notify();
                })),
            );
        div()
            .relative()
            .flex_none()
            .child(
                ui::icon_button(
                    "bot-template-more",
                    "more-horizontal",
                    14.,
                    t!("bots-tpl-more"),
                )
                .aria_expanded(self.gallery.menu)
                // action: none, a menu of this dialog.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gallery.menu = !this.gallery.menu;
                    cx.notify();
                })),
            )
            .when(self.gallery.menu, |d| {
                d.child(
                    div()
                        .absolute()
                        .right_0()
                        .top(px(32.))
                        .child(gpui::deferred(
                            gpui::anchored()
                                .anchor(gpui::Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(menu),
                        )),
                )
            })
    }

    fn render_template_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = unix_now();
        let t = &self.gallery.all[self.gallery.picked];
        let title = if self.gallery.renaming {
            ui::field()
                .child(self.gallery.new_name.clone())
                .into_any_element()
        } else {
            div()
                .truncate()
                .ty(Type::Title)
                .child(t.title.clone())
                .into_any_element()
        };
        let mut when = div().flex().flex_col();
        for a in &t.automations {
            when = when.child(line()).child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(36.))
                    .child(icon("flash", 12.).text_color(theme::text_subtle()))
                    .child(div().flex_none().ty(Type::Body).child(a.name.clone()))
                    .child(
                        quiet(when_line(a, now).into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right(),
                    ),
            );
        }
        div()
            .id(("bot-template-detail", self.gallery.picked))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .gap(ui::sp(16.))
            .px(ui::sp(24.))
            .py(ui::sp(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(16.))
                    .child(avatar(&t.picture, 72.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ui::sp(4.))
                            .child(title)
                            .child(
                                div()
                                    .ty(Type::Body)
                                    .text_color(theme::text_subtle())
                                    .child(t.line.clone()),
                            ),
                    )
                    .when(self.gallery.picked < self.gallery.mine, |d| {
                        d.child(self.render_template_menu(cx))
                    }),
            )
            .when(!t.identity.is_empty(), |d| {
                d.child(labelled(
                    t!("bots-new-for"),
                    div().ty(Type::Body).child(t.identity.clone()),
                ))
            })
            .when(!t.automations.is_empty(), |d| {
                d.child(labelled(t!("bots-tpl-when"), when.child(line())))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(icon("square-lock02", 12.).text_color(theme::text_subtle()))
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_muted())
                            .child(preset_line(t.autonomy.preset())),
                    ),
            )
    }

    pub(super) fn render_gallery(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let body = div()
            .flex()
            .size_full()
            .child(self.render_template_list(cx))
            .child(self.render_template_detail(cx));
        let cancel = self.cancel_button(cx);
        let take = ui::button(
            "bot-form-use",
            t!("bots-tpl-use"),
            ButtonKind::Primary,
            true,
        )
        .font_weight(FontWeight::SEMIBOLD)
        // action: none, fills in this dialog.
        .on_click(cx.listener(|this, _, window, cx| this.use_template(window, cx)));
        let foot = self.foot(t!("bots-tpl-foot"), vec![cancel, take.into_any_element()]);
        self.frame(
            t!("bots-form-templates"),
            None,
            body.into_any_element(),
            foot,
            cx,
        )
    }
}
