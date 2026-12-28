//! The list: automations under their projects. Rows are all as tall, so only
//! the ones in sight are drawn, however many there are.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::t;
use crate::theme;
use crate::ui::hover_fill;
use crate::ui::{self, Type, icon, motion};

use super::rows::{self, End, Filter, Group};
use super::{AutomationsTab, LIST_W, Row, ServerState, Then, now};

/// A row with the gap under it.
const ROW_H: f32 = 48.;
const ROW_GAP: f32 = 2.;
const HEADING_H: f32 = 32.;
/// Pixels drawn above and below what is in sight.
const SPARE: f32 = 200.;

impl AutomationsTab {
    fn groups(&self) -> Vec<Group> {
        rows::groups(&self.rows, self.filter, &self.around.projects)
    }

    /// The ids of the rows in sight of the keys, from the top.
    pub(super) fn order(&self) -> Vec<u64> {
        self.groups()
            .iter()
            .filter(|g| !self.folded.contains(&g.project))
            .flat_map(|g| &g.rows)
            .map(|&i| self.rows[i].id())
            .collect()
    }

    pub(super) fn scroll_to_picked(&mut self) {
        let mut top = 0.;
        for group in self.groups() {
            let heading = top;
            top += HEADING_H;
            if self.folded.contains(&group.project) {
                continue;
            }
            for (at, &i) in group.rows.iter().enumerate() {
                if Some(self.rows[i].id()) == self.picked {
                    // The first row brings its project's name along.
                    let from = if at == 0 { heading } else { top };
                    return self.list_scroll.show(from, top + ROW_H);
                }
                top += ROW_H;
            }
        }
    }

    pub(super) fn render_list(
        &mut self,
        fills: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The list is one tab stop: the picked row wears its ring.
        let keys = self.focus.is_focused(window) && window.last_input_was_keyboard();
        self.list_scroll.step(window, cx);
        let (scrolled, height) = self.list_scroll.at();
        // Not drawn yet: as much as any window shows.
        let height = if height > 0. { height } else { 1600. };
        let sight = scrolled - SPARE..scrolled + height + SPARE;
        let groups = self.groups();
        let reading = self.reading_rows();
        let none = groups.is_empty() && !self.rows.is_empty();
        let mut top = 0.;
        let mut parts = Vec::with_capacity(groups.len());
        for group in groups {
            let key = SharedString::from(format!("{:?}", group.project));
            let open = !self.folded.contains(&group.project);
            let fold = self.folds.track(key.clone(), open);
            let full = group.rows.len() as f32 * ROW_H;
            let from = top + HEADING_H;
            let first = (((sight.start - from) / ROW_H).max(0.) as usize).min(group.rows.len());
            let end = (((sight.end - from) / ROW_H).max(0.).ceil() as usize).min(group.rows.len());
            let rows: Vec<AnyElement> = group.rows[first..end.max(first)]
                .iter()
                .filter(|_| fold.drawn())
                .map(|&i| self.render_row(&self.rows[i], keys, cx))
                .collect();
            let shown = full * fold.t;
            parts.push(self.heading(&group, key, fold.t, cx));
            parts.push(
                div()
                    .flex_none()
                    .h(px(shown))
                    .overflow_hidden()
                    .child(div().h(px(first as f32 * ROW_H)))
                    .children(rows)
                    .into_any_element(),
            );
            top = from + shown;
        }
        parts.extend(reading);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .map(|d| {
                if fills {
                    d.flex_1().min_w_0()
                } else {
                    d.w(px(LIST_W)).flex_none()
                }
            })
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .p(ui::sp(12.))
                    .pb(ui::sp(4.))
                    .child(self.filters(window, cx)),
            )
            .when(none, |d| {
                d.child(div().px(ui::sp(16.)).py(ui::sp(12.)).child(ui::text(
                    Type::Label,
                    theme::text_subtle(),
                    match self.filter {
                        Filter::On => t!("automations-none-on"),
                        _ => t!("automations-none-failed"),
                    },
                )))
            })
            .child(
                div()
                    .id("automations-list")
                    .role(Role::List)
                    .aria_label(t!("automations-title"))
                    .track_focus(&self.focus)
                    .rounded(ui::rad(ui::RADIUS))
                    .flex_1()
                    .min_h_0()
                    .px(ui::sp(8.))
                    .pb(ui::sp(12.))
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll.handle)
                    .on_scroll(cx.listener(|this, _, _, cx| {
                        this.list_scroll.stop();
                        // Other rows come in sight.
                        cx.notify();
                    }))
                    .children(parts),
            )
            .into_any_element()
    }

    fn filters(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let at = Filter::EACH.iter().position(|f| *f == self.filter);
        let fill = self
            .glides
            .filter
            .fill(self.filter, at.unwrap_or(0), window);
        let mut track = ui::segmented_glide(&fill)
            .id("automations-filter")
            .role(Role::RadioGroup)
            .aria_label(t!("automations-filter"))
            .w_full();
        for (i, filter) in Filter::EACH.into_iter().enumerate() {
            let count = filter.count(&self.rows);
            let label = match filter {
                Filter::All => t!("automations-filter-all", count = count),
                Filter::On => t!("automations-filter-on", count = count),
                Filter::Failed => t!("automations-filter-failed", count = count),
            };
            let on = filter == self.filter;
            track = track.child(
                ui::segment_in(&fill, i, ("automations-filter", i), None, label, on)
                    .flex_1()
                    .justify_center()
                    // action: none, it only filters this list.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter = filter;
                        this.list_scroll.reset();
                        cx.notify();
                    })),
            );
        }
        track
    }

    fn heading(
        &self,
        group: &Group,
        key: SharedString,
        open: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = group.project.clone();
        div()
            .id(key)
            .map(|d| ui::labelled(d, Role::Button, group.name.clone()))
            .aria_expanded(!self.folded.contains(&project))
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(HEADING_H))
            .pt(ui::sp(6.))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS_SM))
            .cursor_pointer()
            .map(ui::focusable)
            .child(ui::fold_arrow(open, 10.).text_color(theme::text_subtle()))
            .child(
                ui::text(Type::Caption, theme::text_subtle(), group.name.clone())
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .min_w_0()
                    .truncate(),
            )
            // action: none, it folds a part of this list.
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.folded.remove(&project) {
                    this.folded.insert(project.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_row(&self, row: &Row, keys: bool, cx: &mut Context<Self>) -> AnyElement {
        let a = &row.entry.automation;
        let id = a.id;
        let picked = self.picked == Some(id);
        let end = row.end(self.around.need_github.contains(&id), now());
        let server = self.server_of(row);
        let away = server.is_some_and(|s| matches!(s.state, ServerState::Away { .. }));
        let gone = rows::environment_gone(&a.runs_in, self.project(a.project.as_deref()));
        let wrong = if gone {
            Some(t!("automations-skipped-environment-gone").to_string())
        } else {
            rows::never_runs(a)
        };
        let color = match wrong {
            Some(_) if !away => theme::error().into(),
            _ => theme::text_subtle(),
        };
        let under = match server {
            Some(s) if away => t!("automations-away-row", server = s.name.to_string()).to_string(),
            Some(s) if wrong.is_none() => format!("{} · {}", a.trigger.describe(), s.name),
            _ => wrong.unwrap_or_else(|| a.trigger.describe()),
        };
        let said = end.describe(now());
        let name = SharedString::from(a.name.clone());
        div()
            .h(px(ROW_H))
            .child(
                div()
                    .id(("automation", id))
                    .role(Role::ListItem)
                    .aria_label(if said.is_empty() {
                        format!("{name}, {under}")
                    } else {
                        format!("{name}, {under}, {said}")
                    })
                    .aria_selected(picked)
                    .flex()
                    .gap(ui::sp(8.))
                    .map(|d| self.greyed(row, d))
                    .w_full()
                    .h(px(ROW_H - ROW_GAP))
                    .px(ui::sp(8.))
                    .py(ui::sp(6.))
                    .rounded(ui::rad(ui::RADIUS))
                    .when(picked && keys, |d| d.shadow(ui::focus_ring()))
                    .cursor_pointer()
                    .child(hover_fill(
                        if picked {
                            motion::Fills::new(theme::fill_selected(), theme::fill_selected())
                        } else {
                            motion::Fills::hover(theme::fill_hover())
                        },
                        ui::rad(ui::RADIUS),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .w(px(10.))
                            .h(px(18.))
                            // What ran when it was last heard may be over.
                            .child(mark(end, self.active && self.is_open(id))),
                    )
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
                                    .gap(ui::sp(8.))
                                    .child(
                                        ui::text(Type::Body, theme::content(), name.clone())
                                            .id(("automation-name", id))
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            // About as long as fits beside the end.
                                            .when(name.chars().count() > 20, |d| {
                                                d.tooltip(ui::tip_text(name))
                                            }),
                                    )
                                    .child(
                                        ui::text(Type::Caption, end_color(end), said).flex_none(),
                                    ),
                            )
                            .child(ui::text(Type::Caption, color, under).truncate()),
                    )
                    // action: none, it picks a row of this list.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.leave_editor(Then::Pick(id), cx);
                        this.detail_shown = true;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

/// The mark of a state; the word beside it says the same.
pub(super) fn dot(color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .size(px(7.))
        .rounded_full()
        .bg(color)
        .into_any_element()
}

fn mark(end: End, moving: bool) -> AnyElement {
    match end {
        End::WaitingOnYou => dot(theme::needs_you()),
        End::Running => ui::working_ring(moving),
        End::Failed => dot(theme::error().into()),
        _ => div().into_any_element(),
    }
}

fn end_color(end: End) -> Hsla {
    match end {
        End::WaitingOnYou => theme::needs_you(),
        End::Failed => theme::error().into(),
        End::NeedsGitHub => theme::attention().into(),
        End::Running | End::Queued => theme::text_muted(),
        _ => theme::text_subtle(),
    }
}

/// The mark of a run in History.
pub(super) fn run_mark(state: &crate::automation::RunState, moving: bool) -> AnyElement {
    use crate::automation::RunState;
    match state {
        RunState::WaitingOnYou => dot(theme::needs_you()),
        RunState::Running => ui::working_ring(moving),
        RunState::Failed(_) => dot(theme::error().into()),
        RunState::Done => icon("tick02", 12.)
            .text_color(theme::text_muted())
            .into_any_element(),
        RunState::Queued | RunState::Skipped(_) | RunState::Stopped => icon("minus-sign", 10.)
            .text_color(theme::text_faint())
            .into_any_element(),
    }
}
