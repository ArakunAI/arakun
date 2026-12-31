//! The model and reasoning level an agent's new sessions start on, when the
//! user set one (`settings::ModelDefault`), and what an agent offers before it
//! has a session. With a default, a pick counts for one session; without one,
//! an environment remembers it.

use std::sync::Arc;

use crate::agent::{AgentKind, ConfigOption, NativeSettings, Setting, SettingOption, catalog};
use crate::model::Environment;
use crate::settings::ModelDefault;

pub type Picks = Vec<(Setting, String)>;

/// The built-in agents. What one from the registry offers is not known before
/// its first session.
pub fn supported(agent: AgentKind) -> bool {
    !matches!(agent, AgentKind::Registry(_) | AgentKind::Unknown(_))
}

/// Whether a pick for `agent` in `env` counts for its next session only. A
/// server's models are its own, and it remembers them itself. A bot's are in
/// its settings, so a pick in its folder is for one chat.
pub fn picks_are_spent(env: &Environment, agent: AgentKind) -> bool {
    env.remote.is_none()
        && (crate::settings::model_default(agent).is_some()
            || crate::model::is_bot_folder(&env.path))
}

/// Forgets the model and reasoning picked for `agent`'s next session.
pub fn drop_picks(picks: &mut Picks) {
    picks.retain(|(s, _)| !matches!(s, Setting::Model | Setting::Effort));
}

/// `agent`'s default, unless the agent stopped offering its model.
pub fn usable(agent: AgentKind) -> Option<ModelDefault> {
    crate::settings::model_default(agent).filter(|d| offered(agent, &d.model))
}

/// Whether `agent` offers `model`. A list not loaded yet rules nothing out.
pub fn offered(agent: AgentKind, model: &str) -> bool {
    choices(agent, &Vec::new(), Setting::Model).is_none_or(|(_, options)| {
        options.is_empty()
            || options
                .iter()
                .any(|o| o.id == model && o.disabled.is_none())
    })
}

/// Puts `default` under the picks: its reasoning only goes with its model.
pub fn fill(picks: &mut Picks, default: &ModelDefault) {
    let picked = |s: Setting| picks.iter().find(|(d, _)| *d == s).map(|(_, v)| v);
    let own_model = picked(Setting::Model);
    let needs_effort =
        picked(Setting::Effort).is_none() && own_model.is_none_or(|m| *m == default.model);
    if own_model.is_none() {
        picks.push((Setting::Model, default.model.clone()));
    }
    if needs_effort && let Some(effort) = &default.reasoning {
        picks.push((Setting::Effort, effort.clone()));
    }
}

/// The options `agent` last offered; `None` for Droid, which has a catalog,
/// and for an agent of the registry.
fn cached_options(agent: AgentKind, picks: &Picks) -> Option<Arc<Vec<ConfigOption>>> {
    Some(match agent {
        AgentKind::Claude => catalog::claude_options(),
        AgentKind::OpenCode => catalog::opencode_options(),
        AgentKind::Codex => catalog::codex_options(),
        AgentKind::Devin => catalog::devin_options(),
        AgentKind::GrokBuild => catalog::grok_build_options(),
        AgentKind::Antigravity => catalog::antigravity_options(),
        AgentKind::WorkersAi => Arc::new(crate::agent::workers_ai::draft_options(picks)),
        AgentKind::Droid | AgentKind::Registry(_) | AgentKind::Unknown(_) => return None,
    })
}

/// What a session of `agent` started with `picks` is on for a setting, and
/// its choices.
pub fn choices(
    agent: AgentKind,
    picks: &Picks,
    s: Setting,
) -> Option<(String, Vec<SettingOption>)> {
    if agent == AgentKind::Droid {
        if s == Setting::Fast {
            return None;
        }
        let settings = droid_settings(picks)?;
        let models = &catalog::current().models;
        if s == Setting::Model && models.is_empty() {
            return None;
        }
        return Some(crate::agent::setting_options(&settings, models, s));
    }
    let options = cached_options(agent, picks)?;
    let picked = |s: Setting| picks.iter().find(|(d, _)| *d == s).map(|(_, v)| v);
    // Reasoning levels are per model: the cached ones are the default
    // model's. Claude's are the same for all, and Workers AI's follow `picks`.
    if s == Setting::Effort
        && !matches!(agent, AgentKind::Claude | AgentKind::WorkersAi)
        && let Some(model) = picked(Setting::Model)
        && crate::agent::acp_option(&options, Setting::Model).is_some_and(|o| o.current != *model)
    {
        return None;
    }
    let o = crate::agent::acp_option(&options, s)?;
    let (mut current, choices) = crate::agent::acp_setting_options(o, s);
    if let Some(v) = picked(s).filter(|v| choices.iter().any(|c| c.id == **v)) {
        current = v.clone();
    }
    Some((current, choices))
}

/// Droid's own defaults with `picks` over them. Values Droid would reject (an
/// unknown model) are left empty.
pub fn droid_settings(picks: &Picks) -> Option<NativeSettings> {
    if !catalog::droid_native() {
        return None;
    }
    let catalog = catalog::current();
    let mut settings = catalog.defaults.clone();
    for (s, v) in picks {
        crate::agent::apply_setting(&mut settings, &catalog.models, *s, v);
    }
    if !catalog.models.is_empty() {
        let model = catalog
            .models
            .iter()
            .find(|m| m.id == settings.model_id && m.disabled.is_none());
        match model {
            None => {
                settings.model_id.clear();
                settings.reasoning_effort.clear();
            }
            Some(m) if !m.efforts.is_empty() && !m.efforts.contains(&settings.reasoning_effort) => {
                settings.reasoning_effort = m.default_effort.clone().unwrap_or_default();
            }
            Some(_) => {}
        }
    }
    Some(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default() -> ModelDefault {
        ModelDefault {
            model: "opus".into(),
            reasoning: Some("high".into()),
        }
    }

    fn filled(picks: &[(Setting, &str)]) -> Picks {
        let mut picks: Picks = picks.iter().map(|(s, v)| (*s, v.to_string())).collect();
        fill(&mut picks, &default());
        picks
    }

    #[test]
    fn a_default_fills_what_was_not_picked() {
        let (m, e) = (Setting::Model, Setting::Effort);
        let (opus, high) = ((m, "opus".to_string()), (e, "high".to_string()));
        assert_eq!(filled(&[]), [opus.clone(), high.clone()]);
        assert_eq!(filled(&[(m, "opus")]), [opus.clone(), high]);
        // Another level on the default model keeps that model.
        assert_eq!(filled(&[(e, "low")]), [(e, "low".into()), opus]);
    }

    #[test]
    fn another_model_does_not_take_the_default_s_reasoning() {
        let picked = filled(&[(Setting::Model, "haiku")]);
        assert_eq!(picked, [(Setting::Model, "haiku".to_string())]);
    }

    #[test]
    fn dropping_picks_keeps_the_permission_level() {
        let mut picks = vec![
            (Setting::Mode, "plan".to_string()),
            (Setting::Model, "haiku".to_string()),
            (Setting::Effort, "low".to_string()),
        ];
        drop_picks(&mut picks);
        assert_eq!(picks, [(Setting::Mode, "plan".to_string())]);
    }
}
