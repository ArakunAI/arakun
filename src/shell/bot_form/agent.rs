//! The agent a bot works with, its model and how much it reasons. Only what
//! the agent said it offers on this computer can be picked.

use super::*;
use crate::agent::{Setting, SettingOption};
use crate::model_default::{self, Picks};

/// How tall the list of models gets before it scrolls.
const MODELS: f32 = 236.;

/// What `a` says of its model and reasoning, the way a session is started.
pub(in crate::shell) fn picks(a: &Agent) -> Picks {
    let model = a.model.iter().map(|m| (Setting::Model, m.clone()));
    let effort = a.effort.iter().map(|e| (Setting::Effort, e.clone()));
    model.chain(effort).collect()
}

/// The models of `kind` to pick from. Claude's own "Default" is left out: the
/// form has a row for it, for every agent.
fn models(kind: AgentKind) -> Vec<SettingOption> {
    let all = model_default::choices(kind, &Vec::new(), Setting::Model);
    all.map(|(_, options)| options)
        .unwrap_or_default()
        .into_iter()
        .filter(|o| o.disabled.is_none() && o.id != "default")
        .collect()
}

/// The reasoning levels to pick from.
#[derive(Debug, PartialEq)]
enum Levels {
    Some(Vec<SettingOption>),
    /// The agent has levels, and has not said which this model takes.
    Unknown,
    None,
}

fn levels(a: &Agent) -> Levels {
    let kind = AgentKind::from_id(&a.kind);
    let of = |picks: &Picks| {
        let levels = model_default::choices(kind, picks, Setting::Effort)?.1;
        let mut levels = levels;
        levels.retain(|o| o.disabled.is_none() && o.id != "default");
        (levels.len() > 1).then_some(levels)
    };
    match of(&picks(a)) {
        Some(all) => Levels::Some(all),
        None if a.model.is_some() && of(&Vec::new()).is_some() => Levels::Unknown,
        None => Levels::None,
    }
}

/// `id` as the agent calls it.
fn named(options: &[SettingOption], id: &str) -> String {
    let o = options.iter().find(|o| o.id == id);
    o.map_or_else(|| id.to_string(), |o| o.name.clone())
}

/// The model `a` names, as its agent calls it.
pub(in crate::shell) fn model_name(a: &Agent) -> Option<String> {
    let id = a.model.as_deref()?;
    Some(named(&models(AgentKind::from_id(&a.kind)), id))
}

/// The agent, model and reasoning of `a` in a line.
pub(in crate::shell) fn works_on(a: &Agent) -> String {
    let effort = a.effort.as_deref().map(|id| match levels(a) {
        Levels::Some(all) => named(&all, id),
        _ => id.to_string(),
    });
    let kind = AgentKind::from_id(&a.kind).label().to_string();
    let model = model_name(a).unwrap_or_else(|| t!("menu-model-default").to_string());
    [Some(kind), Some(model), effort]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

impl BotForm {
    pub(super) fn render_agent(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut chips = div().flex().flex_wrap().gap(ui::sp(6.));
        for (i, a) in self.agents.iter().copied().enumerate() {
            let on = a.id() == self.agent.kind;
            chips = chips.child(
                ui::chip(("bot-form-agent", i), a.label(), on)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.agent.kind != a.id() {
                            // Its model and effort were the other agent's.
                            this.agent = Agent {
                                kind: a.id().to_string(),
                                ..Agent::default()
                            };
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(labelled(t!("bots-form-agent-head"), chips))
            .child(labelled(t!("bots-form-model"), self.render_models(cx)))
            .children(self.render_levels(cx))
            .child(quiet(self.what_changes()))
    }

    /// What saving this does to the chat the bot already has: it takes
    /// another model, but never another agent.
    fn what_changes(&self) -> SharedString {
        let was = self.editing.as_ref().filter(|b| b.home_chat.is_some());
        match was.map(|b| AgentKind::from_id(&b.agent.kind)) {
            None => t!("bots-form-model-helpers"),
            Some(was) if was != self.agent_kind() => t!(
                "bots-form-agent-chat",
                old = was.label(),
                new = self.agent_kind().label()
            ),
            Some(_) => t!("bots-form-model-next"),
        }
    }

    fn render_models(&self, cx: &mut Context<Self>) -> gpui::Div {
        let kind = self.agent_kind();
        let all = models(kind);
        let mine = self.agent.model.as_deref();
        let gone = mine.filter(|m| !all.is_empty() && !all.iter().any(|o| o.id == **m));
        // What the agent starts on by itself: the person's default for it.
        let own = model_default::usable(kind)
            .map(|d| named(&all, &d.model))
            .map_or_else(
                || t!("bots-form-model-own", agent = kind.label()),
                Into::into,
            );
        let first = SettingOption {
            id: String::new(),
            name: t!("menu-model-default").to_string(),
            description: Some(own.to_string()),
            detail: None,
            disabled: None,
        };
        let mut list = div()
            .id("bot-form-models")
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .p(ui::sp(4.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border())
            .max_h(px(MODELS))
            .overflow_y_scroll();
        for (i, o) in std::iter::once(&first).chain(&all).enumerate() {
            let id = Some(o.id.clone()).filter(|id| !id.is_empty());
            let on = id.as_deref() == mine || (id.is_none() && gone.is_some());
            let about = o.description.clone().or_else(|| o.detail.clone());
            list = list.child(
                ui::choice_row(("bot-form-model", i), o.name.clone(), on)
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(280.))
                            .truncate()
                            .child(o.name.clone()),
                    )
                    .child(div().flex_1())
                    .when_some(about, |d, about| {
                        d.aria_description(about.clone())
                            .child(quiet(about.into()).min_w_0().truncate())
                    })
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.agent.model != id {
                            this.agent.model.clone_from(&id);
                            // Claude's levels are the same on every model.
                            if this.agent_kind() != AgentKind::Claude {
                                this.agent.effort = None;
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .child(list)
            .when(all.is_empty(), |d| {
                d.child(quiet(t!("menu-model-empty", agent = kind.label())))
            })
            .when_some(gone, |d, model| {
                d.child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::attention())
                        .child(t!(
                            "bots-form-model-gone",
                            agent = kind.label(),
                            model = model
                        )),
                )
            })
    }

    fn render_levels(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let all = match levels(&self.agent) {
            Levels::Some(all) => all,
            Levels::Unknown => Vec::new(),
            Levels::None => return None,
        };
        let unknown = all.is_empty();
        let auto = (None, t!("settings-default-model-reasoning-auto"));
        let levels = all.into_iter().map(|o| (Some(o.id), o.name.into()));
        let mut seg = ui::segmented().self_start();
        for (i, (level, name)) in std::iter::once(auto).chain(levels).enumerate() {
            let on = self.agent.effort == level;
            seg = seg.child(
                ui::segment(("bot-form-level", i), None, name, on)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.agent.effort.clone_from(&level);
                        cx.notify();
                    })),
            );
        }
        let field = div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .child(seg)
            .when(unknown, |d| d.child(quiet(t!("bots-form-levels-later"))));
        Some(labelled(t!("menu-model-reasoning"), field))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_a_bot_works_on() {
        let mut a = Agent::default();
        assert_eq!(works_on(&a), "Claude Code · Default");
        assert!(picks(&a).is_empty());
        // One the agent has not named goes by its id.
        a.model = Some("some-model".into());
        a.effort = Some("some-level".into());
        assert_eq!(works_on(&a), "Claude Code · some-model · some-level");
        assert_eq!(
            picks(&a),
            [
                (Setting::Model, "some-model".to_string()),
                (Setting::Effort, "some-level".to_string())
            ]
        );
    }
}
