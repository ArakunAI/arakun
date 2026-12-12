//! Community widgets in the Marketplace: the Widgets page of Discover, the
//! Community widgets shelf over Plugins, and a widget's details with its
//! preview, what it can use, Verified or not, and Report.

use std::collections::HashMap;
use std::time::SystemTime;

use gpui::{Hsla, Role};

use super::widget_index::{self, Card, REASONS, WIDGET_KEYS};
use super::*;
use crate::agent::marketplace;
use crate::widget::manifest::cant;
use crate::widget::store::{self, Place, Source, Store};
use crate::widget_blocks;

/// How many cards the shelf over Plugins shows.
const SHELF: usize = 3;
/// The tallest a card's preview gets; the rest is cut.
const PREVIEW_H: f32 = 132.;
const CARD_MIN: f32 = 260.;
const DETAIL_W: f32 = 460.;

/// The widget index and what the user did with it on this page.
#[derive(Default)]
pub(super) struct WidgetState {
    pub(super) cards: Loadable<Vec<Card>, SharedString>,
    /// Installed widgets by id, with their version, as `widgets.toml` says.
    pub(super) installed: HashMap<String, String>,
    /// An update waiting for the user to allow what it asks, by id.
    pub(super) waiting: HashMap<String, WaitingUpdate>,
    /// The widget being updated or removed, by id, and what it says meanwhile.
    pub(super) changing: Option<(String, SharedString)>,
    /// How the last update or remove went: the id, and a notice or an error.
    pub(super) changed: Option<(String, Result<SharedString, SharedString>)>,
    /// The widget being added, by id.
    pub(super) adding: Option<String>,
    /// Why the last add failed, by id.
    pub(super) add_error: Option<(String, SharedString)>,
    /// The Report menu is open for this id.
    pub(super) reporting: Option<String>,
    /// How the last report went, by id: Ok, or why it failed.
    pub(super) reported: Option<(String, Result<(), SharedString>)>,
}

/// A newer version installed but not running yet: it asks for more than the
/// one running was given.
#[derive(Clone)]
pub(super) struct WaitingUpdate {
    version: String,
    asks: Vec<String>,
    moves: bool,
}

impl ExtensionsView {
    /// Reads the index the first time it is needed, and what is installed.
    pub(super) fn load_widgets(&mut self, cx: &mut Context<Self>) {
        // A failed read is not asked again until the Marketplace opens
        // again, so the failure shows instead of a read at every redraw.
        if self.ws.cards.data.is_some() || self.ws.cards.loading() || self.ws.cards.error.is_some()
        {
            return;
        }
        self.ws.cards.error = None;
        self.read_installed_widgets();
        let project = self.cwd.clone();
        self.ws.cards.start(
            cx,
            |this| &mut this.ws.cards,
            async move {
                widget_index::fetch()
                    .map(|index| widget_index::cards(index, WIDGET_KEYS, project.as_deref()))
            },
            |this, found, _| {
                this.ws.cards.settle(found.map_err(SharedString::from));
            },
        );
    }

    pub(super) fn read_installed_widgets(&mut self) {
        let widgets = Store::open(&Store::dir())
            .map(|s| s.widgets)
            .unwrap_or_default();
        self.ws.waiting = widgets
            .iter()
            .filter_map(|r| {
                let w = r.waiting.as_ref()?;
                let update = WaitingUpdate {
                    version: w.version.clone(),
                    asks: r.asks(),
                    moves: w.moves,
                };
                Some((r.id.clone(), update))
            })
            .collect();
        self.ws.installed = widgets.into_iter().map(|r| (r.id, r.version)).collect();
    }

    /// Whether no add, update or removal is running: each saves the whole
    /// store, so two at once can undo each other.
    fn widgets_free(&self) -> bool {
        self.ws.changing.is_none() && self.ws.adding.is_none()
    }

    /// Runs `job` on widget `id` off the main thread, saying `doing` until it
    /// ends, then rereads what is installed.
    fn change_widget(
        &mut self,
        id: &str,
        doing: SharedString,
        job: impl FnOnce() -> Result<SharedString, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.widgets_free() {
            return;
        }
        self.ws.changing = Some((id.to_string(), doing));
        self.ws.changed = None;
        self.confirm_remove = None;
        let id = id.to_string();
        let task = cx.background_spawn(async move { job() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ws.changing = None;
                this.ws.changed = Some((id, result.map_err(SharedString::from)));
                this.read_installed_widgets();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Downloads the index's version and offers it to the store: it runs at
    /// once, or waits for Allow when it asks for more.
    fn update_widget(&mut self, card: &Card, cx: &mut Context<Self>) {
        let card = card.clone();
        self.change_widget(
            &card.id.clone(),
            t!("extensions-updating"),
            move || match update(&card)? {
                store::Updated::Installed | store::Updated::Same => Ok(t!(
                    "extensions-widgets-updated",
                    name = &card.name,
                    version = &card.version.version
                )),
                store::Updated::Waiting(_) => {
                    Ok(t!("extensions-widgets-update-waits", name = &card.name))
                }
            },
            cx,
        );
    }

    /// The user allowed what the waiting update asks for.
    fn allow_widget_update(&mut self, card: &Card, moves: bool, cx: &mut Context<Self>) {
        let (id, name) = (card.id.clone(), card.name.clone());
        let place = if moves {
            crate::widget_runs::place_for(&card.manifest)
        } else {
            None
        };
        let version = card.version.version.clone();
        self.change_widget(
            &card.id,
            t!("extensions-updating"),
            move || {
                Store::edit(&Store::dir(), |s| s.allow_update(&id, place))?;
                Ok(t!(
                    "extensions-widgets-updated",
                    name = &name,
                    version = &version
                ))
            },
            cx,
        );
    }

    /// Removes widget `id` with its files and the tokens it was given.
    fn remove_widget(&mut self, card: &Card, cx: &mut Context<Self>) {
        let key = manage::remove_key("widget", &card.id);
        if self.ws.changing.is_some() || !self.second_click(&key, cx) {
            return;
        }
        let (id, name) = (card.id.clone(), card.name.clone());
        self.change_widget(
            &card.id,
            t!("extensions-removing"),
            move || {
                let secrets = Store::edit(&Store::dir(), |s| s.remove(&id))?;
                for secret in secrets {
                    crate::secret_store::forget(&crate::secret_store::account(
                        &store::token_account(&id, &secret),
                    ));
                }
                Ok(t!("extensions-done-removed", name = &name))
            },
            cx,
        );
    }

    /// A widget was added, moved or removed elsewhere (the Workspace panel):
    /// the cards say Installed or Add again.
    pub fn widgets_changed(&mut self, cx: &mut Context<Self>) {
        self.read_installed_widgets();
        cx.notify();
    }

    /// The widgets the search box matches, in the index's order.
    fn widget_matches(&self, cx: &App) -> Vec<Card> {
        let query = self.query.read(cx).text().trim().to_lowercase();
        self.ws
            .cards
            .data
            .iter()
            .flatten()
            .filter(|c| {
                query.is_empty()
                    || [&c.name, &c.about, &c.author, &c.id]
                        .iter()
                        .any(|t| t.to_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }

    pub(super) fn widget_count(&self) -> Option<usize> {
        self.ws.cards.data.as_ref().map(Vec::len)
    }

    fn project_name(&self) -> String {
        self.cwd
            .as_ref()
            .and_then(|d| d.file_name())
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_else(|| t!("extensions-widgets-this-project").to_string())
    }

    pub(super) fn pick_widget(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ms.selected = Some(id.to_string());
        self.ws.reporting = None;
        cx.notify();
    }

    /// Downloads the version at its pinned commit, checks it against what
    /// the user was shown, and installs it with exactly those needs.
    fn add_widget(&mut self, card: &Card, cx: &mut Context<Self>) {
        if !self.widgets_free() {
            return;
        }
        let Some(project) = self.cwd.clone() else {
            self.ws.add_error = Some((card.id.clone(), t!("extensions-widgets-no-project")));
            cx.notify();
            return;
        };
        let card = card.clone();
        self.ws.adding = Some(card.id.clone());
        self.ws.add_error = None;
        cx.notify();
        let task = cx.background_spawn(async move { install(&card, project) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let id = this.ws.adding.take().unwrap_or_default();
                match result {
                    Ok(place) => {
                        this.read_installed_widgets();
                        // The window draws it now: in the Workspace panel, or
                        // its tab opens.
                        cx.emit(ExtensionsEvent::WidgetAdded(id, place));
                    }
                    Err(e) => this.ws.add_error = Some((id, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn report_widget(&mut self, card: &Card, reason: &'static str, cx: &mut Context<Self>) {
        let (id, version) = (card.id.clone(), card.version.version.clone());
        self.ws.reporting = None;
        let task = cx.background_spawn({
            let id = id.clone();
            async move { widget_index::report(&id, &version, reason) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ws.reported = Some((id, result.map_err(SharedString::from)));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What a card ends with: Installed, a spinner, or Add.
    fn widget_action(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        if let Some(v) = self.ws.installed.get(&card.id) {
            let word = if *v == card.version.version {
                t!("extensions-widgets-installed")
            } else {
                t!("extensions-widgets-update")
            };
            return ui::status_dot(word, Tone::Success)
                .flex_none()
                .into_any_element();
        }
        if self.ws.adding.as_deref() == Some(card.id.as_str()) {
            return busy_line(&t!("extensions-widgets-adding")).into_any_element();
        }
        // Add opens the details: a widget never installs before its needs
        // were shown.
        let id = card.id.clone();
        ui::button(
            SharedString::from(format!("widget-add-{}", card.id)),
            t!("extensions-widgets-add"),
            ButtonKind::Outline,
            self.widgets_free(),
        )
        .tooltip(ui::tip_text(t!("extensions-widgets-add-tip")))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.pick_widget(&id, cx);
        }))
        .into_any_element()
    }

    /// A widget's card: its preview on sample data, then who made it,
    /// Verified or not, installs, and Add.
    fn widget_card(&self, card: &Card, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.ms.selected.as_deref() == Some(card.id.as_str());
        let id = card.id.clone();
        ui::labelled(
            div().id(SharedString::from(format!("widget-card-{}", card.id))),
            Role::Button,
            t!("extensions-widgets-card-name", name = &card.name),
        )
        .flex()
        .flex_col()
        .min_w_0()
        .overflow_hidden()
        .gap(ui::sp(8.))
        .p(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS_LG))
        .border_1()
        .cursor_pointer()
        .when(selected, |d| {
            d.border_color(theme::accent()).bg(theme::fill_raised())
        })
        .when(!selected, |d| {
            d.border_color(theme::border())
                .bg(theme::background())
                .hover(|d| {
                    d.bg(theme::fill_raised())
                        .border_color(theme::border_strong())
                })
        })
        .child(preview_box(card, CARD_MIN - 44.).h(px(PREVIEW_H)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .px(ui::sp(4.))
                .child(logos::tile(mark(card), 28.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .ty(Type::Label)
                                .text_color(theme::text())
                                .child(card.name.clone()),
                        )
                        .child(byline(card, true)),
                )
                .child(div().flex_none().child(self.widget_action(card, cx))),
        )
        .children(card.fits.clone().map(|why| {
            div()
                .px(ui::sp(4.))
                .truncate()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(why)
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.pick_widget(&id, cx)))
    }

    /// Cards in lines of as many as fit.
    fn widget_grid(&self, cards: &[Card], per: usize, cx: &mut Context<Self>) -> Div {
        let per = per.max(1);
        let mut grid = div().flex().flex_col().gap(ui::sp(GRID_GAP));
        for line in cards.chunks(per) {
            let mut row = div().flex().w_full().gap(ui::sp(GRID_GAP));
            for card in line {
                row = row.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(self.widget_card(card, cx)),
                );
            }
            for _ in line.len()..per {
                row = row.child(div().flex_1());
            }
            grid = grid.child(row);
        }
        grid
    }

    /// The Community widgets shelf over Plugins: three cards and All.
    pub(super) fn render_widget_shelf(&self, per: usize, cx: &mut Context<Self>) -> Option<Div> {
        let cards = self.ws.cards.data.as_ref()?;
        if cards.is_empty() {
            return None;
        }
        let shown: Vec<Card> = cards.iter().take(SHELF.min(per.max(1))).cloned().collect();
        let all = cards.len();
        Some(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap(ui::sp(12.))
                .px(ui::sp(ui::PAGE_PAD))
                .pt(ui::sp(16.))
                .child(section_head(
                    &t!("extensions-widgets-title"),
                    &t!("extensions-widgets-shelf-about"),
                    Some(
                        ui::button(
                            "widget-shelf-all",
                            t!("extensions-widgets-shelf-all", count = all),
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.show_market(Market::Widgets, cx)),
                        )
                        .into_any_element(),
                    ),
                ))
                .child(self.widget_grid(&shown, shown.len(), cx)),
        )
    }

    /// The Widgets page: what fits the project first, then the rest, and the
    /// picked widget's details on the right.
    pub(super) fn render_widgets(&self, cx: &mut Context<Self>) -> Div {
        let width = self.ms.last_width.get();
        let detail = self.render_widget_detail(cx);
        let room = if detail.is_some() {
            width - DETAIL_W
        } else {
            width
        } - 2. * ui::PAGE_PAD;
        let per = ((room + GRID_GAP) / (CARD_MIN + GRID_GAP)).floor().max(1.) as usize;
        let cards = self.widget_matches(cx);
        let (fit, rest): (Vec<Card>, Vec<Card>) =
            cards.iter().cloned().partition(|c| c.fits.is_some());
        let project = self.project_name();
        let body: AnyElement = match (&self.ws.cards.data, &self.ws.cards.error) {
            (None, Some(e)) => note(e.clone(), Tone::Danger).into_any_element(),
            (None, None) => ui::loading(t!("extensions-widgets-loading")).into_any_element(),
            (Some(all), _) if all.is_empty() => ui::empty_state(
                "dashboard-square01",
                &t!("extensions-widgets-empty"),
                &t!("extensions-widgets-empty-body"),
                None,
            )
            .into_any_element(),
            (Some(_), _) if cards.is_empty() => ui::empty_state(
                "search01",
                &t!("extensions-widgets-no-match"),
                &t!("extensions-widgets-no-match-body"),
                None,
            )
            .into_any_element(),
            (Some(_), _) => div()
                .flex()
                .flex_col()
                .gap(ui::sp(16.))
                .when(!fit.is_empty(), |d| {
                    d.child(section_head(
                        &t!("extensions-widgets-suggested", project = &project),
                        &t!("extensions-widgets-suggested-about"),
                        None,
                    ))
                    .child(self.widget_grid(&fit, per, cx))
                })
                .when(!rest.is_empty(), |d| {
                    d.when(!fit.is_empty(), |d| {
                        d.child(section_head(&t!("extensions-widgets-more"), "", None))
                    })
                    .child(self.widget_grid(&rest, per, cx))
                })
                .into_any_element(),
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .id("widget-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(ui::sp(16.))
                    .px(ui::sp(ui::PAGE_PAD))
                    .pt(ui::sp(24.))
                    .pb(ui::sp(24.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .child(
                                div()
                                    .ty(Type::Heading)
                                    .text_color(theme::text())
                                    .child(t!("extensions-widgets-title")),
                            )
                            .children(self.widget_count().map(|n| {
                                div()
                                    .ty(Type::Label)
                                    .text_color(theme::text_faint())
                                    .child(n.to_string())
                            }))
                            .when(self.ws.cards.loading(), |d| {
                                d.child(ui::spinner(13., theme::text_faint()))
                            })
                            .child(div().flex_1())
                            .child(
                                ui::button_with(
                                    "widget-load-folder",
                                    Some("folder-open"),
                                    t!("extensions-widgets-load"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .tooltip(ui::tip_text(t!("extensions-widgets-load-tip")))
                                // action: none, the window opens its Load dialog.
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(ExtensionsEvent::LoadWidget)),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_subtle())
                            .child(t!("extensions-widgets-page-about", project = &project)),
                    )
                    .child(body),
            )
            .children(detail)
    }

    /// The picked widget: its header, the preview, the notice when it is not
    /// verified, where it shows, what it can and can't use, and Allow and add.
    fn render_widget_detail(&self, cx: &mut Context<Self>) -> Option<Div> {
        let key = self.ms.selected.as_ref()?;
        let card = self
            .ws
            .cards
            .data
            .as_ref()?
            .iter()
            .find(|c| &c.id == key)?
            .clone();
        let installed = self.ws.installed.get(&card.id).cloned();
        let m = &card.manifest;
        let place = crate::widget_runs::place_for(m);
        let adding = self.ws.adding.as_deref() == Some(card.id.as_str());

        let mut facts = vec![
            t!("extensions-widgets-kind").to_string(),
            t!("extensions-widgets-by", author = &card.author).to_string(),
            match when(card.version.date) {
                Some(w) => t!(
                    "extensions-widgets-version-when",
                    version = &card.version.version,
                    when = w
                )
                .to_string(),
                None => card.version.version.clone(),
            },
            t!(
                "extensions-widgets-installs",
                count = card.installs,
                shown = marketplace::short_count(card.installs)
            )
            .to_string(),
        ];
        if !card.license.is_empty() {
            facts.push(card.license.clone());
        }
        let source = card.source_url();
        let slug = card
            .repository
            .trim_start_matches("https://github.com/")
            .to_string();
        let header = div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(ui::sp(12.))
                    .child(logos::tile(mark(&card), 44.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ui::sp(4.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(ui::sp(8.))
                                    .child(
                                        div()
                                            .ty(Type::Subtitle)
                                            .text_color(theme::text())
                                            .child(card.name.clone()),
                                    )
                                    .child(if card.verified {
                                        ui::tag(t!("extensions-widgets-verified"), Tone::Success)
                                    } else {
                                        ui::tag(
                                            t!("extensions-widgets-not-verified"),
                                            Tone::Warning,
                                        )
                                    })
                                    .child(match &installed {
                                        Some(_) => ui::status_dot(
                                            t!("extensions-widgets-installed"),
                                            Tone::Success,
                                        ),
                                        None => ui::status_dot(
                                            t!("extensions-widgets-not-installed"),
                                            Tone::Neutral,
                                        ),
                                    }),
                            )
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(facts.join(" · ")),
                            ),
                    )
                    .child(
                        ui::icon_button(
                            "widget-detail-close",
                            "cancel01",
                            14.,
                            t!("extensions-widgets-close"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ms.selected = None;
                            this.ws.reporting = None;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Mono)
                            .text_color(theme::text_subtle())
                            .child(format!("{slug} · {}", card.short_commit())),
                    )
                    .child(
                        ui::button_with(
                            "widget-source",
                            Some("link-square02"),
                            t!("extensions-widgets-source"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .tooltip(ui::tip_text(t!("extensions-widgets-source-tip")))
                        .on_click(move |_, _, cx| cx.open_url(&source)),
                    )
                    .child({
                        let id = card.id.clone();
                        ui::button_with(
                            "widget-report",
                            Some("alert-circle"),
                            t!("extensions-widgets-report"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .tooltip(ui::tip_text(t!("extensions-widgets-report-tip")))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ws.reporting = if this.ws.reporting.as_deref() == Some(&id) {
                                None
                            } else {
                                Some(id.clone())
                            };
                            cx.notify();
                        }))
                    }),
            )
            .children(self.render_report(&card, cx));

        let can = m.needs.lines();
        let needs_count = match (can.len(), m.needs.secret.len()) {
            (0, _) => t!("extensions-widgets-needs-nothing").to_string(),
            (n, 0) => t!("extensions-widgets-needs-things", count = n).to_string(),
            (n, tokens) => t!(
                "extensions-widgets-needs-things-tokens",
                count = n,
                tokens = tokens
            )
            .to_string(),
        };
        let mut can_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ui::sp(8.))
            .child(ui::overline(&t!("extensions-widgets-can")));
        if can.is_empty() {
            can_col = can_col.child(need_line(
                "checkmark-circle02",
                theme::text_faint(),
                &t!("extensions-widgets-can-nothing"),
                &t!("extensions-widgets-can-nothing-why"),
            ));
        }
        for (what, why) in can {
            can_col = can_col.child(need_line(
                "checkmark-circle02",
                theme::success().into(),
                &what,
                &why,
            ));
        }
        let cant_col = cant().iter().fold(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(8.))
                .child(ui::overline(&t!("extensions-widgets-cant"))),
            |d, c| {
                d.child(need_line(
                    "minus-sign",
                    theme::text_faint(),
                    c,
                    &t!("extensions-widgets-cant-why"),
                ))
            },
        );

        let mut panel = div()
            .id("widget-detail")
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .p(ui::sp(16.))
            .size_full()
            .overflow_y_scroll()
            .child(header)
            .child(
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .child(card.about.clone()),
            )
            .children(card.fits.clone().map(|why| {
                note(
                    t!(
                        "extensions-widgets-suggested-why",
                        project = self.project_name(),
                        why = why
                    ),
                    Tone::Info,
                )
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(8.))
                    .child(ui::overline(&t!("extensions-widgets-preview")))
                    .child(preview_box(&card, DETAIL_W - 64.)),
            );
        if !card.verified {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(4.))
                    .p(ui::sp(12.))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::attention())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .child(icon("shield-alert", 14.).text_color(theme::attention()))
                            .child(
                                div()
                                    .ty(Type::Label)
                                    .text_color(theme::text())
                                    .child(t!("extensions-widgets-unreviewed")),
                            ),
                    )
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_subtle())
                            .child(t!("extensions-widgets-unreviewed-body")),
                    ),
            );
        }
        panel = panel
            .child(step(
                &t!("extensions-widgets-where"),
                &match place {
                    Some(p) => t!(
                        "extensions-widgets-where-place",
                        place = p.label().to_string()
                    ),
                    None => t!("extensions-widgets-where-none"),
                },
            ))
            .child(step(&t!("extensions-widgets-needs"), &needs_count))
            .child(div().flex().gap(ui::sp(16.)).child(can_col).child(cant_col));
        for s in &m.needs.secret {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(2.))
                    .p(ui::sp(12.))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .ty(Type::Label)
                            .text_color(theme::text())
                            .child(t!("extensions-widgets-secret", name = &s.label)),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(t!("extensions-widgets-secret-about", host = &s.host)),
                    ),
            );
        }
        let error = match &self.ws.add_error {
            Some((id, e)) if *id == card.id => Some(e.clone()),
            _ => None,
        };
        let changed = match &self.ws.changed {
            Some((id, result)) if *id == card.id => Some(match result {
                Ok(n) => note(n.clone(), Tone::Success),
                Err(e) => note(e.clone(), Tone::Danger),
            }),
            _ => None,
        };
        let footer: AnyElement = if let Some(v) = &installed {
            self.render_installed_widget(&card, v, cx)
                .into_any_element()
        } else if adding {
            busy_line(&t!("extensions-widgets-downloading")).into_any_element()
        } else {
            let target = card.clone();
            div()
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .child(
                    div()
                        .flex_1()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(t!("extensions-widgets-update-asks")),
                )
                .child(
                    ui::button(
                        "widget-allow-add",
                        t!("extensions-widgets-allow-add"),
                        ButtonKind::Primary,
                        place.is_some() && self.widgets_free(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.add_widget(&target, cx))),
                )
                .into_any_element()
        };
        panel = panel
            .children(error.map(|e| note(e, Tone::Danger)))
            .children(changed)
            .child(div().flex_1())
            .child(footer);
        Some(
            div()
                .flex()
                .flex_none()
                .w(px(DETAIL_W))
                .h_full()
                .border_l_1()
                .border_color(theme::border_subtle())
                .bg(theme::fill_raised())
                .child(panel),
        )
    }

    /// An installed widget's footer: its version, what a waiting update asks
    /// for, and Update, Allow and update, and Remove.
    fn render_installed_widget(&self, card: &Card, version: &str, cx: &mut Context<Self>) -> Div {
        let latest = &card.version.version;
        let waiting = self
            .ws
            .waiting
            .get(&card.id)
            .filter(|w| w.version == *latest);
        let mut footer = div().flex().flex_col().gap(ui::sp(12.)).child(
            div()
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .child(if version == latest {
                    t!(
                        "extensions-widgets-installed-in",
                        project = self.project_name()
                    )
                } else {
                    t!("extensions-widgets-installed-version", version = version)
                }),
        );
        if let Some(w) = waiting {
            footer = footer.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(4.))
                    .child(div().ty(Type::Label).text_color(theme::text()).child(t!(
                        "extensions-widgets-update-asks-more",
                        version = &w.version
                    )))
                    .children(w.asks.iter().map(|a| {
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_muted())
                            .child(format!("• {a}"))
                    })),
            );
        }
        if let Some((_, doing)) = self.ws.changing.as_ref().filter(|(id, _)| *id == card.id) {
            return footer.child(busy_line(doing));
        }
        let free = self.widgets_free();
        let mut buttons = div().flex().flex_wrap().items_center().gap(ui::sp(8.));
        if let Some(w) = waiting {
            let (target, moves) = (card.clone(), w.moves);
            buttons = buttons.child(
                ui::button(
                    "widget-allow-update",
                    t!("extensions-widgets-allow-update"),
                    ButtonKind::Primary,
                    free,
                )
                // action: none, acts on the installed item this tab shows.
                .on_click(
                    cx.listener(move |this, _, _, cx| this.allow_widget_update(&target, moves, cx)),
                ),
            );
        } else if version != latest {
            let target = card.clone();
            buttons = buttons.child(
                ui::button_with(
                    "widget-update",
                    Some("refresh01"),
                    t!("extensions-widgets-update-to", version = latest),
                    ButtonKind::Primary,
                    free,
                )
                // action: none, acts on the installed item this tab shows.
                .on_click(cx.listener(move |this, _, _, cx| this.update_widget(&target, cx))),
            );
        }
        let confirming =
            self.confirm_remove.as_deref() == Some(manage::remove_key("widget", &card.id).as_str());
        let target = card.clone();
        buttons = buttons.child(
            ui::button_with(
                "widget-remove",
                Some("delete02"),
                if confirming {
                    t!("extensions-fix-remove-confirm")
                } else {
                    t!("extensions-fix-remove")
                },
                ButtonKind::Danger,
                free,
            )
            // action: none, acts on the installed item this tab shows.
            .on_click(cx.listener(move |this, _, _, cx| this.remove_widget(&target, cx))),
        );
        footer.child(buttons)
    }

    /// Report's reasons, or how the report went.
    fn render_report(&self, card: &Card, cx: &mut Context<Self>) -> Option<Div> {
        if let Some((id, result)) = &self.ws.reported
            && *id == card.id
            && self.ws.reporting.as_deref() != Some(card.id.as_str())
        {
            return Some(match result {
                Ok(()) => note(t!("extensions-widgets-reported"), Tone::Success),
                Err(e) => note(e.clone(), Tone::Danger),
            });
        }
        if self.ws.reporting.as_deref() != Some(card.id.as_str()) {
            return None;
        }
        let mut menu = div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .p(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border())
            .bg(theme::background())
            .child(
                div()
                    .px(ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!(
                        "extensions-widgets-report-what",
                        name = &card.name,
                        version = &card.version.version
                    )),
            );
        for (i, (reason, words)) in REASONS.into_iter().enumerate() {
            let target = card.clone();
            menu = menu.child(
                ui::button(
                    ("widget-report-reason", i),
                    words.get(),
                    ButtonKind::Ghost,
                    true,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.report_widget(&target, reason, cx)),
                ),
            );
        }
        Some(menu)
    }
}

/// The space between cards.
const GRID_GAP: f32 = 12.;

/// Off the main thread: the files at the pinned commit, checked against the
/// index's hash (by the store) and against the manifest the user was shown.
fn install(card: &Card, project: PathBuf) -> Result<Place, String> {
    let place = crate::widget_runs::place_for(&card.manifest)
        .ok_or_else(|| t!("extensions-widgets-no-place", name = &card.name).to_string())?;
    let files = store::download(&card.repository, &card.version.commit)?;
    let shown = card.manifest_text.as_bytes();
    if files.get("widget.toml").map(Vec::as_slice) != Some(shown) {
        return Err(t!("extensions-widgets-mismatch", name = &card.name).to_string());
    }
    Store::edit(&Store::dir(), |s| {
        s.install(source_of(card), &files, place, project).map(drop)
    })?;
    widget_index::count_install(&card.id);
    Ok(place)
}

/// Off the main thread: the index's version at its pinned commit, checked
/// as [`install`] checks it, offered to the store as an update.
fn update(card: &Card) -> Result<store::Updated, String> {
    let files = store::download(&card.repository, &card.version.commit)?;
    if files.get("widget.toml").map(Vec::as_slice) != Some(card.manifest_text.as_bytes()) {
        return Err(t!("extensions-widgets-mismatch", name = &card.name).to_string());
    }
    Store::edit(&Store::dir(), |s| s.update(source_of(card), &files))
}

fn source_of(card: &Card) -> Source {
    Source {
        repo: card.repository.clone(),
        commit: card.version.commit.clone(),
        hash: card.version.hash.clone(),
        verified: card.verified,
        folder: None,
    }
}

pub(super) fn mark(card: &Card) -> logos::Mark {
    logos::mark(&card.author, "")
}

/// "mrvn · Verified · 2.1k installs".
pub(super) fn byline(card: &Card, installs: bool) -> Div {
    let tone: Hsla = if card.verified {
        theme::text_subtle()
    } else {
        theme::attention().into()
    };
    div()
        .flex()
        .items_center()
        .gap(ui::sp(4.))
        .min_w_0()
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(div().flex_none().child(card.author.clone()))
        .child("·")
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(ui::sp(4.))
                .text_color(tone)
                .child(
                    icon(
                        if card.verified {
                            "checkmark-circle02"
                        } else {
                            "shield-alert"
                        },
                        11.,
                    )
                    .text_color(tone),
                )
                .child(if card.verified {
                    t!("extensions-widgets-verified")
                } else {
                    t!("extensions-widgets-not-verified")
                }),
        )
        .when(installs, |d| {
            d.child("·").child(div().truncate().child(t!(
                "extensions-widgets-installs",
                count = card.installs,
                shown = marketplace::short_count(card.installs)
            )))
        })
}

/// The preview on sample data, or why it can't draw.
pub(super) fn preview_box(card: &Card, width: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .justify_center()
        .overflow_hidden()
        .p(ui::sp(12.))
        .rounded(ui::rad(ui::RADIUS))
        .bg(theme::sunk())
        .border_1()
        .border_color(theme::border_subtle())
        .child(match &card.preview {
            Ok(block) => widget_blocks::render(block, width),
            Err(e) => div()
                .ty(Type::Caption)
                .text_color(theme::text_faint())
                .child(t!(
                    "extensions-widgets-preview-failed",
                    error = e.to_string()
                ))
                .into_any_element(),
        })
}

fn section_head(title: &str, sub: &str, end: Option<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(8.))
        .child(
            div()
                .flex_none()
                .ty(Type::Heading)
                .text_color(theme::text())
                .child(title.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .ty(Type::Caption)
                .text_color(theme::text_faint())
                .child(sub.to_string()),
        )
        .children(end)
}

/// A step of the add flow: its name and what it says.
fn step(name: &str, value: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(8.))
        .pt(ui::sp(12.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex_none()
                .ty(Type::Label)
                .text_color(theme::text())
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(value.to_string()),
        )
}

fn need_line(icon_name: &str, color: Hsla, what: &str, why: &str) -> Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(8.))
        .child(icon(icon_name, 13.).flex_none().text_color(color))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(what.to_string()),
                )
                .when(!why.is_empty(), |d| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(why.to_string()),
                    )
                }),
        )
}

fn busy_line(text: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(ui::spinner(12., theme::text_faint()))
        .child(text.to_string())
}

/// "6 days ago", for a date in seconds since 1970.
fn when(date: u64) -> Option<String> {
    if date == 0 {
        return None;
    }
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(date);
    let days = SystemTime::now().duration_since(at).ok()?.as_secs() / 86_400;
    Some(match days {
        0 => t!("extensions-widgets-today").to_string(),
        1 => t!("extensions-widgets-yesterday").to_string(),
        2..=59 => t!("extensions-widgets-days-ago", count = days).to_string(),
        _ => t!("extensions-widgets-months-ago", count = days / 30).to_string(),
    })
}
