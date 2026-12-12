//! Community widgets in the window: the Workspace panel's Widgets segment,
//! a widget's own tab, their ⋯ menus, and what a click on a widget's button
//! or link does, after asking.
//!
//! The widgets run in `crate::widget_runs`. The window tells them which are
//! on screen (only those refresh) and passes in the sessions of their
//! project. A bar is not drawn yet: a widget placed there doesn't show.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui::Div;

use super::*;
use crate::git_dialogs::{ConfirmDialog, GitDialogEvent};
use crate::island::AlertKind;
use crate::t;
use crate::ui::{ButtonKind, Tone, Type};
use crate::widget::manifest::Manifest;
use crate::widget::sandbox::{SessionInfo, Stop};
use crate::widget::state::Status;
use crate::widget::store::{self, Place, Record, Store};
use crate::widget_blocks::{self, Act, OnAct};
use crate::widget_dialogs::{LoadWidgetDialog, LoadWidgetEvent};
use crate::widget_runs::{self, Event, Runs};

/// The room a widget card takes around what it draws.
const CARD_PAD: f32 = 12.;
/// A widget's tab draws it this wide at most, so charts stay readable.
const TAB_W: f32 = 720.;

/// The installed widgets, read once, and the task that takes in what their
/// threads send.
pub(super) fn start(cx: &mut Context<Shell>) -> (Runs, Task<()>) {
    let (mut runs, mut rx) = Runs::new(Store::dir());
    runs.reload();
    let task = cx.spawn(async move |this, cx| {
        use futures::StreamExt as _;
        while let Some(ev) = rx.next().await {
            if this
                .update(cx, |this, cx| this.on_widget_event(ev, cx))
                .is_err()
            {
                break;
            }
        }
    });
    (runs, task)
}

impl Shell {
    fn on_widget_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Drawn { id, run, live } => {
                if self.widgets.drawn(&id, run, live) {
                    cx.notify();
                }
            }
            Event::Notice {
                id,
                run,
                title,
                text,
            } => {
                // From a thread that was replaced: its widget changed since.
                if !self.widgets.is_current(&id, run) {
                    return;
                }
                let name = self.widgets.get(&id).map_or(id.clone(), |r| r.name.clone());
                let title = if title.is_empty() {
                    name
                } else {
                    format!("{name}: {title}")
                };
                self.notify(AlertKind::Info, &title, &text, None, cx);
            }
            Event::FolderChanged { id } => self.reload_local_widget(&id, cx),
        }
    }

    /// Reads `widgets.toml` again after a change, here or in the
    /// Marketplace, and tells the Marketplace's cards.
    fn widgets_changed(&mut self, cx: &mut Context<Self>) {
        self.widgets.reload();
        self.views
            .extensions
            .update(cx, |v, cx| v.widgets_changed(cx));
        cx.notify();
    }

    /// A widget was added (from the Marketplace or a folder): it shows at
    /// once, in the Workspace panel's Widgets segment or in its own tab.
    pub(super) fn widget_added(
        &mut self,
        id: &str,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.widgets_changed(cx);
        // Added for another project while this one came on screen: it shows
        // there, not here.
        let folders = self.widget_folders();
        if !self
            .widgets
            .get(id)
            .is_some_and(|r| folders.contains(&r.project))
        {
            return;
        }
        match place {
            Place::Tab => self.open_widget_tab(id, window, cx),
            Place::Workspace => {
                self.panel.open = true;
                self.set_panel_tab(PanelTab::Widgets, cx);
            }
            Place::Bar => {}
        }
        cx.notify();
    }

    /// The folders of the visible project: a widget installed in any of them
    /// shows in its places.
    fn widget_folders(&self) -> Vec<PathBuf> {
        if !self.has_projects() {
            return Vec::new();
        }
        let p = self.project();
        std::iter::once(p.path.clone())
            .chain(p.environments.iter().map(|e| e.path.clone()))
            .collect()
    }

    /// Tells the widgets which are on screen, so only those refresh, and
    /// gives each the sessions of its project when they changed. Runs on
    /// every draw; it sends nothing when nothing changed.
    pub(super) fn sync_widgets(&mut self) {
        let mut on_screen = std::collections::HashSet::new();
        if self.has_projects() {
            if self.panel.open
                && self.panel.customize.is_none()
                && self.panel.tab == PanelTab::Widgets
            {
                let folders = self.widget_folders();
                on_screen.extend(
                    self.widgets
                        .in_project(&folders)
                        .filter(|r| r.place == Place::Workspace)
                        .map(|r| r.id.clone()),
                );
            }
            let shown = std::iter::once(self.strip.active_tab).chain(self.strip.split_others());
            for i in shown {
                if let Some(TabKind::Widget { id }) = self.strip.tabs.get(i).map(|t| &t.kind) {
                    on_screen.insert(id.to_string());
                }
            }
        }
        let wanting: Vec<(String, PathBuf)> = on_screen
            .iter()
            .filter_map(|id| self.widgets.get(id))
            .filter(|r| r.grant.needs.sessions)
            .map(|r| (r.id.clone(), r.project.clone()))
            .collect();
        for (id, project) in wanting {
            let sessions = self.sessions_for_widget(&project);
            self.widgets.set_sessions(&id, sessions);
        }
        self.widgets.show(&on_screen);
    }

    /// What `sessions()` gives a widget installed in `folder`: the sessions
    /// of the project that folder belongs to, archived ones left out. Never
    /// their messages.
    fn sessions_for_widget(&self, folder: &Path) -> Vec<SessionInfo> {
        let Some(project) = self
            .projects
            .iter()
            .find(|p| p.path == folder || p.environments.iter().any(|e| e.path == folder))
        else {
            return Vec::new();
        };
        project
            .environments
            .iter()
            .flat_map(|e| e.sessions.iter().map(move |s| (e, s)))
            .filter(|(_, s)| !s.settled)
            .map(|(e, s)| {
                widget_runs::session_info(&s.title, s.status, s.unread, s.agent.label(), &e.branch)
            })
            .collect()
    }

    /// Opens (or focuses) widget `id`'s own tab.
    pub(super) fn open_widget_tab(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_projects() {
            return;
        }
        let name = self
            .widgets
            .get(id)
            .map_or(id.to_string(), |r| r.name.clone());
        let strip = &mut self.strip;
        let index = match strip
            .tabs
            .iter()
            .position(|t| matches!(&t.kind, TabKind::Widget { id: t } if t.as_ref() == id))
        {
            Some(i) => i,
            None => strip.add(Tab::new(
                name,
                TabKind::Widget {
                    id: id.to_string().into(),
                },
            )),
        };
        strip.active_tab = index;
        self.menu = None;
        self.note_active_tab(cx);
        self.focus_active_content(window, cx);
        cx.notify();
    }

    /// Changes a widget's record from its ⋯ menu, off the main thread, then
    /// starts it again with the change.
    fn change_widget(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Store) -> Result<(), String> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let dir = self.widgets.dir().to_path_buf();
        let id = id.to_string();
        let task = cx.background_spawn(async move { Store::edit(&dir, change) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.widgets.reload_errors.remove(&id);
                    this.widgets_changed(cx);
                    then(this, window, cx);
                }
                Err(e) => {
                    this.widgets.reload_errors.insert(id, e);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn move_widget(&mut self, id: &str, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let target = id.to_string();
        let shown = id.to_string();
        self.change_widget(
            id,
            move |s| s.move_to(&target, place),
            move |this, window, cx| match place {
                Place::Tab => this.open_widget_tab(&shown, window, cx),
                Place::Workspace => {
                    this.close_widget_tabs(&shown, window, cx);
                    this.panel.open = true;
                    this.set_panel_tab(PanelTab::Widgets, cx);
                }
                Place::Bar => {}
            },
            window,
            cx,
        );
    }

    fn resize_widget(
        &mut self,
        id: &str,
        size: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = id.to_string();
        self.change_widget(
            id,
            move |s| s.set_size(&target, size),
            |_, _, _| {},
            window,
            cx,
        );
    }

    /// The tabs of a widget that no longer shows in one, closed as a person
    /// closing them would, so the environment on screen and a split stay
    /// right.
    fn close_widget_tabs(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(index) = self
            .strip
            .tabs
            .iter()
            .rposition(|t| matches!(&t.kind, TabKind::Widget { id: w } if w.as_ref() == id))
        {
            self.remove_tab(index, false, window, cx);
        }
    }

    /// Asks, then removes the widget and its files.
    fn confirm_remove_widget(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rec) = self.widgets.get(id).cloned() else {
            return;
        };
        let dir = self.widgets.dir().to_path_buf();
        let target = rec.id.clone();
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(
                t!("widget-remove-title", name = rec.name.clone()),
                t!("widget-remove-body"),
                t!("widget-menu-remove"),
                true,
                move || {
                    let secrets =
                        Store::edit(&dir, |s| s.remove(&target)).map_err(anyhow::Error::msg)?;
                    // Its tokens go with it: nothing else may use them.
                    for name in secrets {
                        crate::secret_store::forget(&crate::secret_store::account(
                            &store::token_account(&target, &name),
                        ));
                    }
                    Ok(())
                },
                window,
                cx,
            )
        });
        let id = rec.id.clone();
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &GitDialogEvent, window, cx| {
                if matches!(ev, GitDialogEvent::Done) {
                    this.close_widget_tabs(&id, window, cx);
                    this.widgets_changed(cx);
                }
                this.close_modal(window, cx);
            },
        );
        self.menu = None;
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }

    /// "Load a widget from a folder…". `folder`: check that one at once.
    pub(super) fn open_load_widget(
        &mut self,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if !self.has_projects() {
            return;
        }
        let project = self.env().path.clone();
        let dialog = cx.new(|cx| LoadWidgetDialog::new(project, folder, window, cx));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, ev: &LoadWidgetEvent, window, cx| {
                if let LoadWidgetEvent::Added { id, place } = ev {
                    let (id, place) = (id.clone(), *place);
                    this.widgets.reload_errors.remove(&id);
                    this.close_modal(window, cx);
                    this.widget_added(&id, place, window, cx);
                } else {
                    this.close_modal(window, cx);
                }
            },
        );
        self.modal = Some((Modal::LoadWidget(dialog), sub));
        cx.notify();
    }

    /// A widget loaded from a folder whose files changed: loaded again when
    /// it asks for nothing new. One that asks for more keeps running as it
    /// was and says so; Reload from its menu asks.
    fn reload_local_widget(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(folder) = self.widgets.get(id).and_then(|r| r.source.folder.clone()) else {
            return;
        };
        let dir = self.widgets.dir().to_path_buf();
        let id = id.to_string();
        let target = id.clone();
        let task = cx.background_spawn(async move {
            let files = store::read_dir(&folder)?;
            // Another id would install a second widget with every permission
            // its files ask for, none of them allowed.
            let found = Manifest::parse(&store::text(&files, "widget.toml")?)?;
            if found.widget.id != target {
                return Err(t!("widget-reload-new-id", id = found.widget.id.clone()).into());
            }
            Store::edit(&dir, |s| {
                // Removed while its files were being read: it stays removed.
                let Some(rec) = s.get(&target) else {
                    return Ok(());
                };
                let (place, project) = (rec.place, rec.project.clone());
                let asks = s.local_asks(&files)?;
                if !asks.is_empty() {
                    return Err(t!("widget-reload-asks", asks = asks.join(", ")).into());
                }
                s.install_local(&folder, &files, place, project).map(|_| ())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.widgets.reload_errors.remove(&id);
                    }
                    Err(e) => {
                        this.widgets.reload_errors.insert(id, e);
                    }
                }
                this.widgets_changed(cx);
            });
        })
        .detach();
    }

    /// A click on a widget's button or link: asks, every time, showing
    /// exactly what will happen, then does it.
    fn widget_act(&mut self, id: &str, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rec) = self.widgets.get(id).cloned() else {
            return;
        };
        let name = rec.name.clone();
        let (title, body, confirm, detail) = match &act {
            Act::Link(url) | Act::Button(crate::widget::blocks::Action::OpenUrl { url }) => (
                t!("widget-act-open-title"),
                t!("widget-act-open-body", name = name),
                t!("widget-act-open"),
                ("link-square02", url.clone()),
            ),
            Act::Button(crate::widget::blocks::Action::StartSession { prompt }) => (
                t!("widget-act-session-title"),
                t!(
                    "widget-act-session-body",
                    name = name,
                    folder = crate::model::pretty_path(&rec.project)
                ),
                t!("widget-act-session"),
                ("message01", prompt.clone()),
            ),
        };
        // The sandbox already refused a button the grant doesn't allow; this
        // holds even if a block got here some other way.
        if let Act::Button(a) = &act
            && !rec.grant.needs.allows_action(a.kind())
        {
            return;
        }
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(title, body, confirm, false, || Ok(()), window, cx).detail(
                detail.0,
                theme::text_subtle(),
                detail.1,
            )
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &GitDialogEvent, window, cx| {
                this.close_modal(window, cx);
                if !matches!(ev, GitDialogEvent::Done) {
                    return;
                }
                match &act {
                    Act::Link(url)
                    | Act::Button(crate::widget::blocks::Action::OpenUrl { url }) => {
                        this.open_page(url.clone(), window, cx)
                    }
                    Act::Button(crate::widget::blocks::Action::StartSession { prompt }) => {
                        // In the folder the widget was added to, not the one on
                        // screen now: that is where its dialog said it starts.
                        if !this.has_projects() || this.find_env(&rec.project).is_none() {
                            return;
                        }
                        let agent = model::default_agent();
                        this.start_session_in(
                            &rec.project,
                            agent,
                            rec.name.clone().into(),
                            prompt.clone(),
                            true,
                            window,
                            cx,
                        );
                    }
                }
            },
        );
        self.menu = None;
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }

    /// What a click on one of `id`'s buttons or links calls.
    fn widget_on_act(&self, id: &str, cx: &mut Context<Self>) -> OnAct {
        let this = cx.entity().downgrade();
        let id = id.to_string();
        Rc::new(move |act, window, cx| {
            let _ = this.update(cx, |this, cx| this.widget_act(&id, act, window, cx));
        })
    }

    /// The Workspace panel's Widgets segment: the widgets placed here, and
    /// the ones of this project that have a tab of their own.
    pub(super) fn render_widgets(&self, cx: &mut Context<Self>) -> AnyElement {
        let folders = self.widget_folders();
        let here: Vec<(usize, &Record)> = self
            .widgets
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| folders.contains(&r.project))
            .collect();
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .px(ui::sp(12.))
            .gap(ui::sp(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(if here.is_empty() {
                        t!("widgets-segment-about")
                    } else {
                        t!("widgets-segment-count", count = here.len())
                    }),
            )
            .child(
                // action: none, it opens this segment's menu.
                icon_button(
                    "widgets-more",
                    "more-horizontal",
                    14.,
                    t!("widgets-segment-menu"),
                )
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.menu = Some(ContextMenu {
                        target: MenuTarget::WidgetsSegment,
                        at: ev.position(),
                    });
                    cx.notify();
                })),
            );
        let mut body = div()
            .id("widgets-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .pb(ui::sp(12.));
        if let Some(e) = &self.widgets.error {
            body = body.child(panel_empty(&t!("widgets-unreadable", error = e.clone())));
        }
        if here.is_empty() {
            body = body.child(ui::empty_state(
                "dashboard-square01",
                &t!("widgets-empty"),
                &t!("widgets-empty-body"),
                Some(
                    ui::button(
                        "widgets-find",
                        t!("widgets-find"),
                        ButtonKind::Outline,
                        true,
                    )
                    // action: none, it opens the Marketplace on its Widgets page.
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_widget_market(window, cx)),
                    )
                    .into_any_element(),
                ),
            ));
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(bar)
                .child(body)
                .into_any_element();
        }
        let inner = self.panel_width() - 2. * 8. - 2. * CARD_PAD;
        let placed: Vec<(usize, &Record)> = here
            .iter()
            .copied()
            .filter(|(_, r)| r.place == Place::Workspace)
            .collect();
        // Small widgets sit two to a row, in the order they came.
        let mut i = 0;
        while i < placed.len() {
            let (ix, rec) = placed[i];
            let next_small = placed
                .get(i + 1)
                .filter(|(_, r)| r.size == "small" && rec.size == "small")
                .copied();
            if let Some((jx, other)) = next_small {
                let half = (inner - 8.) / 2. - CARD_PAD;
                body = body.child(
                    div()
                        .flex()
                        .gap(ui::sp(8.))
                        .child(self.widget_card(ix, rec, half, cx).flex_1().min_w_0())
                        .child(self.widget_card(jx, other, half, cx).flex_1().min_w_0()),
                );
                i += 2;
            } else {
                let width = if rec.size == "small" {
                    inner / 2.
                } else {
                    inner
                };
                body = body.child(self.widget_card(ix, rec, width, cx));
                i += 1;
            }
        }
        let elsewhere: Vec<(usize, &Record)> = here
            .iter()
            .copied()
            .filter(|(_, r)| r.place != Place::Workspace)
            .collect();
        if !elsewhere.is_empty() {
            body = body.child(div().pt(ui::sp(8.)).px(ui::sp(4.)).child(ui::overline(
                &if elsewhere.iter().all(|(_, r)| r.place == Place::Tab) {
                    t!("widgets-in-tabs")
                } else {
                    t!("widgets-elsewhere")
                },
            )));
            for (ix, rec) in elsewhere {
                body = body.child(self.widget_elsewhere_row(ix, rec, cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(bar)
            .child(body)
            .into_any_element()
    }

    /// One widget in the Workspace panel: its name, a quiet "updated …",
    /// its ⋯ menu, then what it draws or why it can't.
    fn widget_card(
        &self,
        ix: usize,
        rec: &Record,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        div()
            .id(SharedString::from(format!("widget-{}", rec.id)))
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .p(ui::sp(CARD_PAD))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::fill_raised())
            .overflow_hidden()
            .child(self.widget_head(ix, rec, false, cx))
            .child(self.widget_body(rec, width, cx))
            .children(self.widget_updated(rec))
    }

    /// The quiet "updated 2 min ago" under a widget. Worked out when the
    /// window draws: no timer redraws it.
    fn widget_updated(&self, rec: &Record) -> Option<Div> {
        let live = self.widgets.live(&rec.id)?;
        let text = widget_runs::updated(live.last_ok, SystemTime::now())?;
        Some(
            div()
                .truncate()
                .ty(Type::Caption)
                .text_color(theme::text_faint())
                .child(text),
        )
    }

    fn widget_head(&self, ix: usize, rec: &Record, large: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .min_w_0()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .ty(if large { Type::Heading } else { Type::Label })
                    .text_color(theme::text())
                    .child(rec.name.clone()),
            )
            .when(rec.source.is_local(), |d| {
                d.child(ui::tag(t!("widget-local"), Tone::Neutral).flex_none())
            })
            .when(rec.paused, |d| {
                d.child(ui::tag(t!("widget-cell-paused"), Tone::Neutral).flex_none())
            })
            .child(div().flex_1())
            .child(
                icon_button(
                    SharedString::from(format!("widget-more-{}", rec.id)),
                    "more-horizontal",
                    13.,
                    t!("widget-menu-name", name = rec.name.clone()),
                )
                .flex_none()
                // action: none, it opens this widget's menu.
                .on_click(cx.listener(
                    move |this, ev: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = Some(ContextMenu {
                            target: MenuTarget::Widget(ix),
                            at: ev.position(),
                        });
                        cx.notify();
                    },
                )),
            )
    }

    /// What the widget draws now; while it starts, a quiet line; when it
    /// fails, its error inline, under its last good drawing if it has one.
    fn widget_body(&self, rec: &Record, width: f32, cx: &mut Context<Self>) -> Div {
        let reload = self.widgets.reload_errors.get(&rec.id).cloned();
        let mut out = div().flex().flex_col().gap(ui::sp(8.)).min_w_0();
        if let Some(e) = reload {
            out = out.child(widget_error(&e));
        }
        if let Some(why) = &rec.pulled {
            return out.child(widget_error(&t!("widget-cell-pulled", why = why.clone())));
        }
        if rec.paused {
            return out.child(widget_quiet(&t!("widget-paused")));
        }
        if rec.place == Place::Bar {
            return out.child(widget_quiet(&t!("widget-in-bar")));
        }
        let Some(live) = self.widgets.live(&rec.id) else {
            return out.child(widget_quiet(&t!("widget-starting")));
        };
        let drawn = live.block.as_ref().map(|b| {
            widget_blocks::render_acting(b, width, &rec.id, self.widget_on_act(&rec.id, cx))
        });
        match &live.status {
            Status::Starting => out.child(widget_quiet(&t!("widget-starting"))),
            Status::Ready => out.children(drawn),
            Status::Failing { error, .. } => {
                let line = match live.last_ok {
                    Some(_) => t!("widget-refresh-failed", error = error.clone()).to_string(),
                    None => error.clone(),
                };
                out.children(drawn).child(widget_error(&line))
            }
            Status::Stopped(stop) => {
                let icon_name = match stop {
                    Stop::NeedsToken(_) => "square-lock02",
                    Stop::Denied(_) | Stop::Limit(_) => "alert-circle",
                };
                out.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(ui::sp(8.))
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(icon(icon_name, 13.).flex_none().text_color(match stop {
                            Stop::NeedsToken(_) => theme::text_subtle(),
                            _ => theme::error().into(),
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .child(t!("widget-stopped", why = stop.reason())),
                        ),
                )
            }
        }
    }

    /// A widget of this project placed in its own tab (or a bar): its name
    /// and Open.
    fn widget_elsewhere_row(&self, ix: usize, rec: &Record, cx: &mut Context<Self>) -> Div {
        let id = rec.id.clone();
        div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .h(px(32.))
            .rounded(ui::rad(ui::RADIUS))
            .child(icon("dashboard-square01", 13.).text_color(theme::text_subtle()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Label)
                    .text_color(theme::text_muted())
                    .child(match rec.place {
                        Place::Bar => t!(
                            "widget-name-place",
                            name = rec.name.clone(),
                            place = rec.place.label().to_string()
                        ),
                        _ => rec.name.clone().into(),
                    }),
            )
            .when(rec.place == Place::Tab, |d| {
                d.child(
                    ui::button(
                        SharedString::from(format!("widget-open-{}", rec.id)),
                        t!("widget-open"),
                        ButtonKind::Ghost,
                        true,
                    )
                    // action: none, it opens this widget's tab.
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.open_widget_tab(&id, window, cx)
                        }),
                    ),
                )
            })
            .child(
                icon_button(
                    SharedString::from(format!("widget-row-more-{}", rec.id)),
                    "more-horizontal",
                    13.,
                    t!("widget-menu-name", name = rec.name.clone()),
                )
                // action: none, it opens this widget's menu.
                .on_click(cx.listener(
                    move |this, ev: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = Some(ContextMenu {
                            target: MenuTarget::Widget(ix),
                            at: ev.position(),
                        });
                        cx.notify();
                    },
                )),
            )
    }

    /// A widget's own tab.
    pub(super) fn render_widget_tab(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some((ix, rec)) = self
            .widgets
            .records
            .iter()
            .enumerate()
            .find(|(_, r)| r.id == id)
        else {
            return panel_empty(&t!("widget-tab-removed")).into_any_element();
        };
        let body = if rec.place == Place::Tab {
            self.widget_body(rec, TAB_W, cx)
        } else {
            widget_quiet(&t!(
                "widget-tab-moved",
                place = rec.place.label().to_string()
            ))
        };
        div()
            .id("widget-tab")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .w_full()
                    .max_w(px(TAB_W + 2. * ui::PAGE_PAD))
                    .mx_auto()
                    .p(ui::sp(ui::PAGE_PAD))
                    .child(self.widget_head(ix, rec, true, cx))
                    .child(body)
                    .children(self.widget_updated(rec)),
            )
            .into_any_element()
    }

    /// The Marketplace on its Widgets page.
    fn open_widget_market(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.open_extensions_tab(window, cx);
        self.views
            .extensions
            .update(cx, |v, cx| v.pick_nav("market:widgets", cx));
    }

    /// The Widgets segment's ⋯ menu.
    pub(super) fn render_widgets_segment_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::menu_panel("widgets-menu", 240.)
            .child(
                ui::menu_item(
                    "widgets-load",
                    "folder-open",
                    t!("widgets-load"),
                    false,
                    true,
                )
                // action: none, it opens this segment's Load dialog.
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_load_widget(None, window, cx)),
                ),
            )
            .child(
                ui::menu_item(
                    "widgets-find-menu",
                    "search01",
                    t!("widgets-find"),
                    false,
                    true,
                )
                // action: none, it opens the Marketplace on its Widgets page.
                .on_click(cx.listener(|this, _, window, cx| this.open_widget_market(window, cx))),
            )
            .into_any_element()
    }

    /// A widget's ⋯ menu: Refresh, its size and place, Reload for one from a
    /// folder, and Remove.
    pub(super) fn render_widget_menu(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = ui::menu_panel("widget-menu", 240.);
        let Some(rec) = self.widgets.records.get(ix) else {
            return panel.into_any_element();
        };
        let id = rec.id.clone();
        let draws = |size: &str| self.widget_sizes(rec).iter().any(|s| s == size);
        let runs = rec.runs() && self.widgets.live(&id).is_some();
        panel = panel.child({
            let id = id.clone();
            // action: none, it acts on one widget.
            ui::menu_item(
                "widget-refresh",
                "refresh01",
                t!("widget-menu-refresh"),
                false,
                runs,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                this.widgets.refresh(&id);
                cx.notify();
            }))
        });
        if rec.place == Place::Workspace {
            let (other, label) = if rec.size == "small" {
                ("wide", t!("widget-menu-wide"))
            } else {
                ("small", t!("widget-menu-small"))
            };
            if draws(other) {
                let id = id.clone();
                panel = panel.child(
                    // action: none, it acts on one widget.
                    ui::menu_item("widget-size", "arrow-expand01", label, false, true).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.resize_widget(&id, other, window, cx)
                        }),
                    ),
                );
            }
            if draws("tab") {
                let id = id.clone();
                panel = panel.child(
                    ui::menu_item(
                        "widget-to-tab",
                        "add-square",
                        t!("widget-menu-to-tab"),
                        false,
                        true,
                    )
                    // action: none, it acts on one widget.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.move_widget(&id, Place::Tab, window, cx)
                    })),
                );
            }
        } else {
            if rec.place == Place::Tab {
                let id = id.clone();
                panel =
                    panel.child(
                        ui::menu_item(
                            "widget-open-tab",
                            "square",
                            t!("widget-menu-open-tab"),
                            false,
                            true,
                        )
                        // action: none, it acts on one widget.
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.open_widget_tab(&id, window, cx),
                        )),
                    );
            }
            if draws("wide") || draws("small") {
                let id = id.clone();
                panel = panel.child(
                    ui::menu_item(
                        "widget-to-panel",
                        "layout-align-right",
                        t!("widget-menu-to-panel"),
                        false,
                        true,
                    )
                    // action: none, it acts on one widget.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.move_widget(&id, Place::Workspace, window, cx)
                    })),
                );
            }
        }
        if let Some(folder) = rec.source.folder.clone() {
            panel = panel.child(
                ui::menu_item(
                    "widget-reload",
                    "refresh01",
                    t!("widget-menu-reload"),
                    false,
                    true,
                )
                // action: none, it acts on one widget.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_load_widget(Some(folder.clone()), window, cx)
                })),
            );
        }
        panel
            .child(div().my(px(4.)).h(px(1.)).bg(theme::border_subtle()))
            .child(
                // action: none, it acts on one widget.
                ui::menu_item(
                    "widget-remove",
                    "delete02",
                    t!("widget-menu-remove"),
                    true,
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.confirm_remove_widget(&id, window, cx)
                })),
            )
            .into_any_element()
    }

    /// The sizes the installed version draws in, as its manifest says.
    fn widget_sizes(&self, rec: &Record) -> Vec<String> {
        Store::open(self.widgets.dir())
            .and_then(|s| s.load(&rec.id))
            .map(|(m, _)| m.widget.sizes)
            .unwrap_or_default()
    }
}

/// A quiet line in a widget's place.
fn widget_quiet(text: &str) -> Div {
    div()
        .ty(Type::Caption)
        .text_color(theme::text_faint())
        .child(text.to_string())
}

/// A widget's error, inline: never a crash, never a dialog.
fn widget_error(text: &str) -> Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(8.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(
            icon("alert-circle", 13.)
                .flex_none()
                .text_color(theme::error()),
        )
        .child(div().min_w_0().child(text.to_string()))
}

#[cfg(test)]
mod tests {
    use crate::widget_runs::session_info;

    #[test]
    fn sessions_say_their_state_in_words() {
        use crate::model::Status;
        let state = |s, unread| session_info("t", s, unread, "Claude", "main").state;
        assert_eq!(state(Status::Working, false), "working");
        assert_eq!(state(Status::NeedsInput, false), "needs you");
        assert_eq!(state(Status::Idle, true), "needs you");
        assert_eq!(state(Status::Idle, false), "done");
        assert_eq!(state(Status::Error, false), "error");
    }
}
