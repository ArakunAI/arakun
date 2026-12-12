//! "More agents": every agent from the ACP registry in a list to search, with
//! its icon, description, license and how it installs. The model menu keeps
//! only the built-in agents and the registry agents already used; this is
//! where the rest are found.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window,
    div, px, uniform_list,
};

use crate::agent::AgentKind;
use crate::agent::registry::Entry;
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _, icon};

pub enum AgentPickerEvent {
    Picked(AgentKind),
    Dismissed,
}

#[derive(Clone)]
struct Row {
    agent: AgentKind,
    name: SharedString,
    description: SharedString,
    license: Option<SharedString>,
    /// The npm package the registry pins, version and all.
    package: SharedString,
}

impl Row {
    fn new(agent: AgentKind, entry: &Entry) -> Option<Self> {
        let npx = entry.distribution.npx.as_ref()?;
        Some(Self {
            agent,
            name: entry.name.clone().into(),
            description: entry.description.clone().into(),
            license: entry.license.clone().map(Into::into),
            package: npx.package.clone().into(),
        })
    }
}

const ROW_H: f32 = 52.;
const ROWS_SHOWN: f32 = 8.;

pub struct AgentPicker {
    input: Entity<TextInput>,
    all: Vec<Row>,
    rows: Vec<Row>,
    /// The composer's agent, marked in the list.
    current: AgentKind,
    selected: usize,
    scroll: UniformListScrollHandle,
    _input_events: Subscription,
}

impl EventEmitter<AgentPickerEvent> for AgentPicker {}

impl AgentPicker {
    /// A list of the registry agents among `offered`, with `current` marked.
    pub fn new(
        offered: &[AgentKind],
        current: AgentKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(t!("agents-more-search"), cx));
        let sub = cx.subscribe_in(&input, window, Self::on_input);
        window.focus(&input.focus_handle(cx), cx);
        let all: Vec<Row> = offered
            .iter()
            .filter_map(|&agent| {
                let entry = crate::agent::registry::entry(agent.registry_id()?)?;
                Row::new(agent, &entry)
            })
            .collect();
        Self {
            input,
            rows: all.clone(),
            all,
            current,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            _input_events: sub,
        }
    }

    fn on_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => {
                let query = self.input.read(cx).text().to_string();
                self.rows = search(&self.all, &query);
                self.selected = 0;
                self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                cx.notify();
            }
            InputEvent::Up => self.move_selection(-1, cx),
            InputEvent::Down => self.move_selection(1, cx),
            InputEvent::Submit | InputEvent::SubmitAlt => self.pick(self.selected, cx),
            InputEvent::Cancel => cx.emit(AgentPickerEvent::Dismissed),
            InputEvent::Complete => {}
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let n = self.rows.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        self.scroll
            .scroll_to_item(self.selected, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(ix) {
            cx.emit(AgentPickerEvent::Picked(row.agent));
        }
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = ix == self.selected;
        let license = row
            .license
            .clone()
            .unwrap_or_else(|| t!("agents-more-no-license"));
        div()
            .id(("agent-picker-row", ix))
            .role(gpui::Role::ListBoxOption)
            .aria_label(row.name.clone())
            .aria_selected(selected)
            .w_full()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ROW_H))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::fill_selected()))
            .when(!selected, |d| {
                d.child(ui::hover_fill(
                    ui::motion::Fills::hover(theme::fill_hover()),
                    ui::rad(ui::RADIUS),
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(ui::rad(ui::RADIUS))
                    .bg(theme::fill_hover())
                    .child(row.agent.icon(18.)),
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
                            .gap(ui::sp(6.))
                            .child(
                                div()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(row.name.clone()),
                            )
                            .when(row.agent == self.current, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .ty(Type::Caption)
                                        .text_color(theme::text_faint())
                                        .child(t!("agents-more-current")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .truncate()
                            .child(row.description.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_end()
                    .max_w(px(180.))
                    .ty(Type::Caption)
                    .child(
                        div()
                            .text_color(theme::text_subtle())
                            .truncate()
                            .child(license),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_color(theme::text_faint())
                            .truncate()
                            .child(t!("agents-more-npx", package = row.package.to_string())),
                    ),
            )
            // action: none, picks a row of this dialog, which only it knows
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = ix;
                this.pick(ix, cx);
            }))
    }
}

/// The rows matching `query`: names that start with it first, then names that
/// have it, then descriptions that do. Each group keeps the registry's order.
fn search(all: &[Row], query: &str) -> Vec<Row> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return all.to_vec();
    }
    let mut ranked: Vec<(u8, &Row)> = all
        .iter()
        .filter_map(|r| {
            let name = r.name.to_lowercase();
            let rank = if name.starts_with(&q) {
                0
            } else if name.contains(&q) || r.agent.registry_id().is_some_and(|id| id.contains(&q)) {
                1
            } else if r.description.to_lowercase().contains(&q)
                || r.package.to_lowercase().contains(&q)
            {
                2
            } else {
                return None;
            };
            Some((rank, r))
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, r)| r.clone()).collect()
}

impl Focusable for AgentPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for AgentPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::INPUT_H))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border_strong())
            .bg(theme::background())
            .ty(Type::Body)
            .line_height(px(20.))
            .child(icon("search01", 14.).text_color(theme::text_subtle()))
            .child(self.input.clone());

        let rows = self.rows.clone();
        let list: gpui::AnyElement = if rows.is_empty() {
            let msg = if self.all.is_empty() {
                t!("agents-more-empty")
            } else {
                t!("agents-more-no-match")
            };
            div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(120.))
                .px(ui::sp(24.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(msg)
                .into_any_element()
        } else {
            let height = (rows.len() as f32 * ROW_H).min(ROW_H * ROWS_SHOWN);
            uniform_list(
                "agent-picker-list",
                rows.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|ix| this.render_row(ix, &rows[ix], cx).into_any_element())
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .h(px(height))
            .min_h_0()
            .into_any_element()
        };

        let hint = |key: &str, label: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(ui::sp(4.))
                .child(
                    div()
                        .px(ui::sp(4.))
                        .h(px(16.))
                        .rounded(ui::rad(ui::RADIUS_SM))
                        .bg(theme::fill_selected())
                        .ty(Type::Caption)
                        .line_height(px(16.))
                        .text_color(theme::text_subtle())
                        .child(key.to_string()),
                )
                .child(label)
        };

        ui::modal_panel("agent-picker", 600., t!("agents-more-title"))
            .child(ui::modal_header(
                t!("agents-more-title"),
                Some(t!("agents-more-description")),
                // action: none, closes this dialog
                ui::close_button("agent-picker-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AgentPickerEvent::Dismissed))),
            ))
            .child(div().px(ui::sp(16.)).pt(ui::sp(12.)).child(field))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(ui::sp(16.))
                    .pt(ui::sp(12.))
                    .pb(ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(div().flex_1().child(t!("agents-more-section")))
                    .child(t!("agents-more-count", count = self.rows.len())),
            )
            .child(
                div()
                    .id("agent-picker-options")
                    .role(gpui::Role::ListBox)
                    .aria_label(t!("agents-more-title"))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .px(ui::sp(8.))
                    .pb(ui::sp(8.))
                    .child(list),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .px(ui::sp(16.))
                    .py(ui::sp(8.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(hint("↑↓", t!("picker-hint-navigate")))
                    .child(hint("Enter", t!("agents-more-hint-use"))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::RegistryId;

    fn row(id: &str, name: &str, description: &str) -> Row {
        Row {
            agent: AgentKind::Registry(RegistryId::new(id)),
            name: name.to_string().into(),
            description: description.to_string().into(),
            license: None,
            package: format!("{id}@1.0.0").into(),
        }
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_ref()).collect()
    }

    #[test]
    fn search_ranks_names_before_descriptions() {
        let all = [
            row("cline", "Cline", "An agent like Gemini"),
            row("gemini", "Gemini CLI", "Google's agent"),
            row("qwen-code", "Qwen Code", "Code in the terminal"),
        ];
        assert_eq!(
            names(&search(&all, "")),
            ["Cline", "Gemini CLI", "Qwen Code"]
        );
        assert_eq!(names(&search(&all, " gem")), ["Gemini CLI", "Cline"]);
        assert_eq!(names(&search(&all, "CODE")), ["Qwen Code"]);
        assert_eq!(names(&search(&all, "qwen-")), ["Qwen Code"]);
        assert!(search(&all, "nothing like it").is_empty());
    }
}
