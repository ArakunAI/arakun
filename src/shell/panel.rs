//! The Workspace panel: its Sessions, Explorer, Changes, Widgets and Session
//! tabs, or the Customize panel in their place while it is open.

use super::*;
use crate::t;
use crate::ui::Type;

/// The Workspace panel's own state: whether it is open, its width and tab,
/// and the Customize panel while it stands in the panel's place.
pub(super) struct Panel {
    pub open: bool,
    /// Dragged width; state::PANEL_W until dragged.
    pub width: f32,
    pub tab: PanelTab,
    pub explorer_scroll: UniformListScrollHandle,
    /// The Changes sections folded shut.
    pub changes_folded: std::collections::HashSet<ChangeSide>,
    /// The Changes list, which takes the arrow keys while it has the focus.
    pub changes_focus: FocusHandle,
    pub changes_scroll: ScrollHandle,
    /// The focus of the button that shows or hides the panel (`panel_toggle`).
    pub toggle_focus: FocusHandle,
    /// The row of the Changes list opened last: a file shows in both sections,
    /// so its path alone can't say which row the arrow keys move from.
    pub changes_cursor: Option<(ChangeSide, String)>,
    /// The Changes tab groups files by folder; saved with the layout.
    pub changes_tree: bool,
    /// Folders of the Changes tree folded shut, by section and path.
    pub changes_folded_dirs: std::collections::HashSet<(ChangeSide, String)>,
    /// The Changes tab's commands are folded shut.
    pub commands_folded: bool,
    /// The Changes tab's history is folded shut, as it is at first.
    pub history_folded: bool,
    /// The history read last, and what is open in it.
    pub history: Option<super::history::Shown>,
    /// The conflict forecast of each environment read so far, by its path.
    pub conflicts: std::collections::HashMap<std::path::PathBuf, super::conflicts::Seen>,
    /// The Changes tab's Conflicts section is folded shut.
    pub conflicts_folded: bool,
    /// How the last sync or landing ended.
    pub landing: Option<super::conflicts::Note>,
    /// Counts those notes, so a new one eases in again.
    pub landings: usize,
    /// A sync or a landing is running.
    pub landing_busy: bool,
    /// The focus of the history's rows, for its keys.
    pub history_focus: FocusHandle,
    /// The Session tab's sections folded shut; saved with the layout.
    pub session_folded: std::collections::HashSet<SessionSection>,
    /// The Customize panel, while it is open in the Workspace panel's place.
    pub customize: Option<(Entity<CustomizeView>, Subscription)>,
    /// The tab Customize shows: on Sidebar, the rail is being arranged.
    pub customize_tab: CustomizeTab,
    /// Eases the panel in and out, keyed by whether it shows and whether
    /// Customize is in it.
    pub slide: ui::motion::Slide<(bool, bool)>,
    /// Customize, closed with nothing in its place, drawn while it slides out.
    pub leaving_customize: Option<Entity<CustomizeView>>,
}

impl Panel {
    /// The folded Session sections as the layout saves them, in a steady order.
    pub fn session_folded_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .session_folded
            .iter()
            .map(|s| s.name().to_string())
            .collect();
        names.sort();
        names
    }

    pub fn new(
        layout: &state::Layout,
        changes_focus: FocusHandle,
        toggle_focus: FocusHandle,
        history_focus: FocusHandle,
    ) -> Self {
        Self {
            open: layout.panel_open,
            width: layout.panel_w,
            tab: PanelTab::Sessions,
            explorer_scroll: UniformListScrollHandle::new(),
            changes_folded: Default::default(),
            changes_focus,
            toggle_focus,
            changes_scroll: ScrollHandle::new(),
            changes_cursor: None,
            changes_tree: layout.changes_tree,
            changes_folded_dirs: Default::default(),
            commands_folded: false,
            history_folded: true,
            history: None,
            conflicts: Default::default(),
            conflicts_folded: true,
            landing: None,
            landings: 0,
            landing_busy: false,
            history_focus,
            session_folded: layout
                .session_folded
                .iter()
                .filter_map(|n| SessionSection::from_name(n))
                .collect(),
            customize: None,
            customize_tab: CustomizeTab::Colors,
            slide: Default::default(),
            leaving_customize: None,
        }
    }
}

/// Whether the panel lists its Session tab: whenever a session is on screen,
/// and while it is the tab open.
fn session_tab_shown(session_on_screen: bool, tab: PanelTab) -> bool {
    session_on_screen || tab == PanelTab::Session
}

impl Shell {
    /// The sidebar as Customize's Sidebar tab shows it.
    fn rail_look(&self) -> crate::customize_view::RailLook {
        crate::customize_view::RailLook {
            style: self.sidebar.style,
            width: self.rail.width,
            preset: self.sidebar_preset(),
            can_undo: self.builder.history.can_undo(),
            can_redo: self.builder.history.can_redo(),
            note: self.builder.flash.clone(),
            summary: {
                let pieces = self
                    .sidebar
                    .sections
                    .iter()
                    .flat_map(|s| &s.items)
                    .filter(|i| !i.piece.is_decoration())
                    .count();
                // l10n: select values, not shown.
                let style = match self.sidebar.style.variant {
                    crate::sidebar::Variant::Card => "card",
                    crate::sidebar::Variant::Flush => "flush",
                    crate::sidebar::Variant::Floating => "floating",
                };
                let side = match self.sidebar.style.side {
                    crate::sidebar::Side::Left => "left",
                    crate::sidebar::Side::Right => "right",
                };
                t!(
                    "panel-rail-summary",
                    pieces = pieces,
                    segments = self.sidebar.sections.len(),
                    style = style,
                    side = side
                )
            },
        }
    }

    /// The button that shows or hides the Workspace panel. It is always the
    /// last one at the right: in the panel's header while the panel shows, else
    /// in the title bar. Both take the same focus, so a press from the keyboard
    /// keeps it when the button changes place.
    pub(super) fn panel_toggle(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        icon_button(
            "panel-toggle",
            "layout-align-right",
            14.,
            t!("titlebar-workspace-panel"),
        )
        .track_focus(&self.panel.toggle_focus)
        .on_click(cx.listener(|this, _, window, cx| {
            let _ = this.run_action(Act::TogglePanel, Caller::Person, None, window, cx);
        }))
    }

    /// The panel's card: Customize while it is open or slides out, else the
    /// Workspace panel.
    pub(super) fn render_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let customize = self.panel.customize.as_ref().map(|(view, _)| view);
        if let Some(view) = customize.or(self.panel.leaving_customize.as_ref()) {
            let look = self.rail_look();
            view.update(cx, |v, cx| v.sync_rail(look, cx));
            return self
                .side_card()
                .id("customize-card")
                .map(ui::stop_window_move)
                .flex()
                .flex_col()
                .flex_none()
                .w(px(self.panel_width()))
                .h_full()
                .child(view.clone())
                .into_any_element();
        }
        let env = self.env();
        let title: SharedString = if env.is_checkout {
            t!("panel-workspace")
        } else if env.branch.is_empty() {
            env.name.clone()
        } else {
            env.branch.clone()
        };

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ui::BAR_H))
            // The switcher's highlight and the buttons sit as far from the sides as
            // from the top.
            .pl(ui::icon_inset())
            .pr(ui::icon_inset())
            .gap(crate::ui::sp(4.))
            .child(
                div()
                    .id("env-switcher")
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .h(px(ui::ICON_BUTTON))
                    .px(crate::ui::sp(6.))
                    .rounded(ui::nested(ui::RADIUS_XL, ui::ICON_INSET))
                    .min_w_0()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fill_selected()))
                    .when(self.env_menu_open, |d| d.bg(theme::fill_selected()))
                    .child(div().min_w_0().truncate().child(title))
                    .child(icon("unfold-more", 14.).text_color(theme::text_subtle()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.env_menu_open = !this.env_menu_open;
                        this.env_menu_at = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev, window, _| {
                        crate::ui::drag_window(ev, window)
                    })
                    .when(cfg!(windows), |d| {
                        d.window_control_area(WindowControlArea::Drag)
                    }),
            )
            .child(
                icon_button("panel-search", "search01", 14., t!("panel-search")).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.set_panel_tab(PanelTab::Sessions, cx);
                        this.env_menu_open = false;
                        let field = this.session_query.clone();
                        window.focus(&field.focus_handle(cx), cx);
                        field.update(cx, |f, cx| f.select_all_text(cx));
                        cx.notify();
                    }),
                ),
            )
            .child(
                icon_button("panel-new", "add01", 14., t!("panel-new-session"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_session(window, cx))),
            )
            // Sliding out, the panel keeps the button's place empty: the title
            // bar has it already.
            .child(
                div()
                    .flex_none()
                    .size(px(ui::ICON_BUTTON))
                    .when(self.workspace_panel_shown(), |d| {
                        d.child(self.panel_toggle(cx))
                    }),
            );

        let changed_files = env.changes.len();
        // The subagents of the session on screen, and the workers of its swarm.
        let subagents = self
            .active_thread(cx)
            .map_or(0, |t| t.read(cx).subagents().len())
            + self
                .active_session_id()
                .map_or(0, |id| self.swarm_count(&id));
        // The tab holds the task of the session on screen (its issue, pull
        // request and artifacts), so it shows whenever a session does.
        let mut shown_tabs = vec![
            PanelTab::Sessions,
            PanelTab::Explorer,
            PanelTab::Changes,
            PanelTab::Widgets,
        ];
        if session_tab_shown(self.active_session_id().is_some(), self.panel.tab) {
            shown_tabs.push(PanelTab::Session);
        }
        // More than the three labels at the panel's usual width: a little
        // less air in each.
        let tab_pad = if shown_tabs.len() > 4 { 6. } else { 8. };
        let tabs = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(40.))
            .px(crate::ui::sp(8.))
            .child(
                div()
                    .id("panel-tabs")
                    .role(gpui::Role::TabList)
                    .flex()
                    .flex_1()
                    // Or its labels' full widths hold it open past the panel.
                    .min_w_0()
                    .items_center()
                    .h(px(28.))
                    .p(crate::ui::sp(2.))
                    .gap(crate::ui::sp(2.))
                    .rounded(crate::ui::rad(8.))
                    .bg(theme::fill_hover())
                    .children(shown_tabs.into_iter().map(|tab| {
                        let active = tab == self.panel.tab;
                        let (id, label) = match tab {
                            PanelTab::Sessions => ("Sessions", t!("panel-tab-sessions")),
                            PanelTab::Explorer => ("Explorer", t!("panel-tab-explorer")),
                            PanelTab::Changes => ("Changes", t!("panel-tab-changes")),
                            PanelTab::Session => ("Session", t!("panel-tab-session")),
                            PanelTab::Widgets => ("Widgets", t!("panel-tab-widgets")),
                        };
                        let count = match tab {
                            PanelTab::Changes => changed_files,
                            PanelTab::Session => subagents,
                            PanelTab::Sessions | PanelTab::Explorer | PanelTab::Widgets => 0,
                        };
                        div()
                            .id(id)
                            // Session shows only an icon: its name comes from here.
                            .role(gpui::Role::Tab)
                            .aria_label(label.clone())
                            .aria_selected(active)
                            .flex()
                            // Sized from their labels, so a tab with a
                            // count gets the room for it. On a narrow
                            // panel the labels shorten rather than push
                            // the last tab out.
                            .flex_auto()
                            .min_w_0()
                            .items_center()
                            .justify_center()
                            .gap(crate::ui::sp(6.))
                            .h_full()
                            .px(crate::ui::sp(tab_pad))
                            // 2 px inside an 8 px track: parallel to it.
                            .rounded(ui::nested(ui::RADIUS, 2.))
                            .ty(Type::Label)
                            .line_height(px(12.))
                            .cursor_pointer()
                            .when(active, |d| {
                                d.bg(theme::fill_selected()).text_color(theme::content())
                            })
                            .when(!active, |d| {
                                d.text_color(theme::text_subtle()).hover(|s| {
                                    s.bg(theme::fill_hover()).text_color(theme::content())
                                })
                            })
                            // Four labels don't fit the panel's usual width:
                            // Session, the tab that comes and goes, is an icon.
                            .map(|d| {
                                let shade = if active {
                                    theme::content()
                                } else {
                                    theme::text_subtle()
                                };
                                if tab == PanelTab::Session {
                                    d.flex_none()
                                        .tooltip(ui::tip_text(crate::platform::shortcut_label(
                                            &t!("panel-tab-session-tip"),
                                        )))
                                        .child(icon("bot", 14.).text_color(shade))
                                } else if tab == PanelTab::Widgets {
                                    d.flex_none()
                                        .tooltip(ui::tip_text(label.clone()))
                                        .child(icon("dashboard-square01", 14.).text_color(shade))
                                } else {
                                    d.child(div().min_w_0().truncate().child(label))
                                }
                            })
                            // The line counts are inside the tab; its label only says how many files.
                            .when(count > 0, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .h(px(16.))
                                        .px(crate::ui::sp(4.))
                                        .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
                                        .bg(theme::fill_selected())
                                        .ty(Type::Caption)
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_muted())
                                        .child(count.to_string()),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_panel_tab(tab, cx);
                                match tab {
                                    PanelTab::Explorer => {
                                        this.ensure_explorer(cx);
                                        this.refresh_visible(cx);
                                    }
                                    PanelTab::Changes => this.refresh_visible(cx),
                                    PanelTab::Sessions | PanelTab::Session | PanelTab::Widgets => {}
                                }
                                cx.notify();
                            }))
                    })),
            );

        let body: AnyElement = match self.panel.tab {
            PanelTab::Sessions => self.render_sessions(env, cx).into_any_element(),
            PanelTab::Explorer => self.render_explorer(cx).into_any_element(),
            PanelTab::Changes => self.render_changes(cx).into_any_element(),
            PanelTab::Session => self.render_subagents(window, cx).into_any_element(),
            PanelTab::Widgets => self.render_widgets(cx),
        };

        self.side_card()
            .id("panel-card")
            .map(ui::stop_window_move)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.panel_width()))
            .h_full()
            .child(header)
            .child(tabs)
            .child(body)
            .into_any_element()
    }

    pub(super) fn render_sessions(
        &self,
        env: &Environment,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .px(crate::ui::sp(8.))
            .gap(crate::ui::sp(4.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .h(px(28.))
                    .pl(crate::ui::sp(8.))
                    .gap(crate::ui::sp(8.))
                    .child(icon("search01", 12.).text_color(theme::text_subtle()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Label)
                            .child(self.session_query.clone()),
                    ),
            )
            .when_some(self.session_filter, |d, agent| {
                d.child(
                    div()
                        .ty(Type::Caption)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child(agent.label()),
                )
            })
            .child(
                icon_button("session-import", "download04", 12., t!("panel-import")).on_click(
                    cx.listener(|this, _, window, cx| this.open_import_dialog(window, cx)),
                ),
            )
            .child(
                icon_button("session-filter", "filter", 12., t!("panel-filter"))
                    .when(self.session_filter.is_some(), |d| {
                        d.bg(theme::fill_selected())
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session_filter = match this.session_filter {
                            None => Some(AgentKind::Droid),
                            Some(AgentKind::Droid) => Some(AgentKind::Claude),
                            Some(AgentKind::Claude) => Some(AgentKind::OpenCode),
                            Some(AgentKind::OpenCode) => Some(AgentKind::Codex),
                            Some(AgentKind::Codex) => Some(AgentKind::Devin),
                            Some(AgentKind::Devin) => Some(AgentKind::GrokBuild),
                            Some(AgentKind::GrokBuild) => Some(AgentKind::Antigravity),
                            Some(AgentKind::Antigravity) => Some(AgentKind::WorkersAi),
                            Some(AgentKind::WorkersAi | AgentKind::Registry(_)) => None,
                        };
                        cx.notify();
                    })),
            );
        let query = self.session_query.read(cx).text().to_lowercase();
        let filter = self.session_filter;
        let matches = |s: &model::Session| {
            filter.is_none_or(|a| s.agent == a)
                && (query.is_empty() || s.title.to_lowercase().contains(query.trim()))
        };
        let active_id = self.active_session_id();
        // The sessions in the other panes of a split show too.
        let other_ids: Vec<SharedString> = self
            .strip
            .split_others()
            .into_iter()
            .filter_map(|i| match &self.strip.tabs[i].kind {
                TabKind::Session { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let on_screen =
            |s: &model::Session| active_id.as_ref() == Some(&s.id) || other_ids.contains(&s.id);
        // A search looks through archived sessions too.
        let show_settled = self.show_settled || !query.trim().is_empty();
        let listed =
            |s: &model::Session| matches(s) && (show_settled || !s.settled || on_screen(s));
        let shown = env.sessions.iter().filter(|s| listed(s)).count();
        // Only the ones the row would add: an open session is listed anyway,
        // and the agent filter hides the others either way.
        let settled = env
            .sessions
            .iter()
            .filter(|s| s.settled && matches(s) && !on_screen(s))
            .count();

        let list: AnyElement = if env.sessions.is_empty() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .px(crate::ui::sp(24.))
                .py(crate::ui::sp(40.))
                .gap(crate::ui::sp(12.))
                .child(
                    div()
                        .ty(Type::Body)
                        .text_center()
                        .text_color(theme::text_subtle())
                        .child(t!("panel-no-sessions")),
                )
                .child(
                    ui::button_with(
                        "sessions-import",
                        Some("circle-arrow-down01"),
                        t!("panel-import"),
                        ui::ButtonKind::Outline,
                        true,
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_import_dialog(window, cx)),
                    ),
                )
                .into_any_element()
        } else {
            div()
                .id("session-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(crate::ui::sp(6.))
                .gap(crate::ui::sp(2.))
                .when(shown == 0, |d| {
                    d.child(
                        div()
                            .py(crate::ui::sp(24.))
                            .text_center()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(if settled > 0 && !show_settled && filter.is_none() {
                                t!("panel-all-archived")
                            } else {
                                t!("panel-no-match")
                            }),
                    )
                })
                .children(
                    env.sessions
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| listed(s))
                        .map(|(i, s)| {
                            let active = active_id.as_ref() == Some(&s.id);
                            let id = s.id.clone();
                            let menu_id = s.id.clone();
                            let lifted = self.lifted_session(cx) == Some(&s.id);
                            let dragged = drag::DraggedSession::new(
                                env.path.clone(),
                                s.id.clone(),
                                s.title.clone(),
                                s.agent,
                            );
                            let shell = cx.entity();
                            // As the context menu's Archive: not while it works.
                            let can_archive = !s.settled && s.status != Status::Working;
                            // Not on the open session: too easy by accident.
                            let archive = (can_archive && !active).then(|| {
                                let env_path = env.path.clone();
                                let id = s.id.to_string();
                                icon_button(
                                    ("session-archive", i),
                                    "archive02",
                                    14.,
                                    t!("panel-archive"),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.archive_sessions(
                                            &env_path,
                                            std::slice::from_ref(&id),
                                            cx,
                                        );
                                    },
                                ))
                            });
                            let card = session_card(
                                i,
                                s,
                                active,
                                &self.project().name,
                                &env.branch,
                                archive,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_session(id.clone(), window, cx)
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.open_session_menu(menu_id.clone(), ev.position, cx)
                                }),
                            )
                            .on_drag(dragged, move |d, offset, _, cx| {
                                shell.update(cx, |this, cx| this.start_session_drag(d, offset, cx))
                            })
                            .drag_over::<drag::DraggedSession>(|s, _, _, _| {
                                s.bg(theme::active().opacity(0.10))
                            })
                            .on_drop(cx.listener(move |this, d: &drag::DraggedSession, _, cx| {
                                this.drop_session_on_row(d, i, cx)
                            }))
                            .when(lifted, |d| d.opacity(0.3));
                            self.sliding_card(i, &s.id, card)
                        }),
                )
                .when(settled > 0 && query.trim().is_empty(), |d| {
                    d.child(
                        archived_toggle("sessions-settled", settled, "session", self.show_settled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_settled = !this.show_settled;
                                cx.notify();
                            })),
                    )
                })
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(search)
            .child(list)
    }
}

/// The row under a list that shows or hides its `n` archived `noun`s
/// ("session"; empty for just "N archived"). No other noun has words in `locales/`.
pub(super) fn archived_toggle(
    id: impl Into<gpui::ElementId>,
    n: usize,
    noun: &str,
    open: bool,
) -> gpui::Stateful<gpui::Div> {
    let label = match (open, noun) {
        (true, _) => t!("panel-hide-archived"),
        (false, "") => t!("panel-archived", count = n),
        (false, _) => t!("panel-archived-sessions", count = n),
    };
    div()
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
        .aria_expanded(open)
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(10.))
        .py(crate::ui::sp(6.))
        .rounded(crate::ui::rad(8.))
        .cursor_pointer()
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .hover(|s| s.bg(theme::fill_hover()))
        .child(
            icon(if open { "arrow-up01" } else { "arrow-down01" }, 12.)
                .text_color(theme::text_subtle()),
        )
        .child(label)
}

/// `archive` is the button that takes the place of the status on hover, for
/// a session that can be archived.
pub(super) fn session_card(
    i: usize,
    s: &model::Session,
    active: bool,
    project: &SharedString,
    branch: &SharedString,
    archive: Option<gpui::Stateful<gpui::Div>>,
) -> gpui::Stateful<gpui::Div> {
    let can_archive = archive.is_some();
    let (status, color): (SharedString, Hsla) = match s.status {
        Status::Idle if s.unread => (t!("panel-status-finished"), theme::needs_you()),
        Status::Idle => (model::age(s.updated), theme::mix(0.45)),
        Status::Error => (t!("panel-status-error"), theme::diff_del().into()),
        Status::Working => (t!("panel-status-working"), theme::working()),
        Status::NeedsInput => (t!("panel-status-needs-approval"), theme::needs_you()),
    };
    div()
        .id(("session", i))
        .group("session-card")
        .flex()
        .flex_col()
        .px(crate::ui::sp(10.))
        .py(crate::ui::sp(8.))
        .rounded(crate::ui::rad(8.))
        .border_1()
        .cursor_pointer()
        .map(|d| match s.status {
            Status::NeedsInput => d
                .bg(theme::fill_hover())
                .border_dashed()
                .border_color(theme::mix(0.30)),
            _ => d.border_color(gpui::transparent_black()),
        })
        .when(active, |d| d.bg(theme::fill_selected()))
        .when(!active, |d| d.hover(|s| s.bg(theme::fill_hover())))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .child(s.agent.icon(14.))
                .child(
                    div()
                        .flex_1()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(s.agent.label()),
                )
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(color)
                        .when(can_archive, |d| {
                            d.group_hover("session-card", |s| s.invisible())
                        })
                        .child(status),
                )
                .when_some(archive, |d, button| {
                    d.relative().child(
                        div()
                            .absolute()
                            .right(px(-4.))
                            .invisible()
                            .group_hover("session-card", |s| s.visible())
                            .child(button),
                    )
                }),
        )
        .child(
            div()
                .mt(px(4.))
                .ty(Type::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(s.title.clone()),
        )
        .child(
            div()
                .mt(px(4.))
                .flex()
                .items_center()
                .gap(crate::ui::sp(4.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(icon("git-branch", 12.).text_color(theme::text_subtle()))
                .child(div().flex_1().truncate().child(if branch.is_empty() {
                    project.to_string()
                } else {
                    format!("{project}/{branch}")
                }))
                .when_some(s.meta.as_ref().and_then(|m| m.pr.clone()), |d, url| {
                    let number = url.rsplit('/').next().unwrap_or_default().to_string();
                    d.child(
                        div()
                            .id(("session-pr", i))
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(3.))
                            .px(crate::ui::sp(4.))
                            .rounded(crate::ui::rad(4.))
                            .text_color(theme::text_subtle())
                            .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                            .child(icon("git-pull-request", 11.).text_color(theme::text_faint()))
                            .child(format!("#{number}"))
                            // Through the shell, as a chat link: the GitHub tab
                            // when `gh` can read it, else the page.
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                crate::agent::markdown::open_link(&url, window, cx);
                            }),
                    )
                })
                .child(
                    div()
                        .text_color(theme::diff_add())
                        .child(format!("+{}", s.added)),
                )
                .child(
                    div()
                        .text_color(theme::diff_del())
                        .child(format!("-{}", s.removed)),
                ),
        )
}

pub(super) fn panel_empty(text: &str) -> gpui::Div {
    div()
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(12.))
        .ty(Type::Caption)
        .line_height(px(18.))
        .text_color(theme::text_subtle())
        .child(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_tab_shows_for_any_session_on_screen() {
        assert!(session_tab_shown(true, PanelTab::Sessions));
        assert!(session_tab_shown(false, PanelTab::Session));
        assert!(!session_tab_shown(false, PanelTab::Changes));
    }

    #[test]
    fn folded_session_sections_keep_their_names() {
        // The saved layout holds these names: renaming one unfolds sections.
        let names: Vec<&str> = SessionSection::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(
            names,
            ["issue", "pull_request", "artifacts", "swarm", "subagents"]
        );
        for s in SessionSection::ALL {
            assert_eq!(SessionSection::from_name(s.name()), Some(s));
        }
        assert_eq!(SessionSection::from_name("isometric"), None);
    }
}
