//! The search of the composer's setup menu: the models of every agent on
//! offer, found by a model's name or id or by its agent's name.

use std::ops::Range;

use super::{AgentKind, SettingOption};

/// The most rows a search shows; past this the query wants more letters.
pub const MAX_ROWS: usize = 50;

/// An agent and its models. `None` before its first session, when nobody
/// knows them yet.
pub struct AgentModels {
    pub agent: AgentKind,
    pub label: String,
    pub models: Option<Vec<SettingOption>>,
}

/// A model that matches, and where in its name: byte ranges to set in
/// semibold.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub option: SettingOption,
    pub marks: Vec<Range<usize>>,
}

/// An agent's matches. Without hits it is an agent that was named and has no
/// list to show yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub agent: AgentKind,
    pub hits: Vec<Hit>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    pub groups: Vec<Group>,
    /// How many models match, the ones past [`MAX_ROWS`] too.
    pub total: usize,
    /// How many agents were searched.
    pub searched: usize,
}

impl Results {
    /// The rows in the order they show.
    pub fn rows(&self) -> impl Iterator<Item = (AgentKind, &Hit)> {
        self.groups
            .iter()
            .flat_map(|g| g.hits.iter().map(move |h| (g.agent, h)))
    }
}

/// The models that match every word of `query`, grouped by agent in the
/// order of `agents`. In a group a match at the start of a word comes before
/// one inside a word; otherwise the agent's own order stays.
pub fn search(query: &str, agents: &[AgentModels]) -> Results {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut results = Results {
        searched: agents.len(),
        ..Results::default()
    };
    if words.is_empty() {
        return results;
    }
    let mut room = MAX_ROWS;
    for agent in agents {
        let label = agent.label.to_lowercase();
        let Some(models) = &agent.models else {
            // Its name still finds it, to say why it lists nothing.
            if words.iter().all(|w| label.contains(w)) {
                results.groups.push(Group {
                    agent: agent.agent,
                    hits: Vec::new(),
                });
            }
            continue;
        };
        let mut hits: Vec<(bool, Hit)> = models
            .iter()
            .filter_map(|o| matched(o, &label, &words))
            .collect();
        if hits.is_empty() {
            continue;
        }
        results.total += hits.len();
        // Stable: inside a rank the agent's own order stays.
        hits.sort_by_key(|(inside, _)| *inside);
        hits.truncate(room);
        room -= hits.len();
        if !hits.is_empty() {
            results.groups.push(Group {
                agent: agent.agent,
                hits: hits.into_iter().map(|(_, hit)| hit).collect(),
            });
        }
    }
    results
}

/// `option` as a hit, when every word is in its name, its id or its agent's
/// name. The flag says that no word starts a word of the name or the id.
fn matched(option: &SettingOption, label: &str, words: &[&str]) -> Option<(bool, Hit)> {
    let name = option.name.to_lowercase();
    let id = option.id.to_lowercase();
    // Lowercasing can change a letter's length; then the ranges would not
    // fit the name as it is shown, and it goes without marks.
    let markable = name.len() == option.name.len();
    let mut marks: Vec<Range<usize>> = Vec::new();
    let mut at_start = false;
    let mut in_model = false;
    for word in words {
        let in_name = find(&name, word);
        let in_id = find(&id, word);
        if in_name.is_none() && in_id.is_none() && !label.contains(word) {
            return None;
        }
        in_model |= in_name.is_some() || in_id.is_some();
        at_start |= [in_name, in_id].iter().flatten().any(|(_, start)| *start);
        if let Some((at, _)) = in_name.filter(|_| markable) {
            marks.push(at..at + word.len());
        }
    }
    marks.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for mark in marks {
        match merged.last_mut() {
            Some(last) if mark.start <= last.end => last.end = last.end.max(mark.end),
            _ => merged.push(mark),
        }
    }
    Some((
        // Found by its agent's name alone, it keeps its place.
        in_model && !at_start,
        Hit {
            option: option.clone(),
            marks: merged,
        },
    ))
}

/// Where `word` is in `text`, and whether there it starts a word. An
/// occurrence at the start of a word wins over an earlier one inside a word.
fn find(text: &str, word: &str) -> Option<(usize, bool)> {
    let mut first = None;
    for (at, _) in text.match_indices(word) {
        let starts = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        if starts {
            return Some((at, true));
        }
        first.get_or_insert((at, false));
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(id: &str, name: &str) -> SettingOption {
        SettingOption {
            id: id.into(),
            name: name.into(),
            detail: None,
            description: None,
            disabled: None,
        }
    }

    fn agents() -> Vec<AgentModels> {
        vec![
            AgentModels {
                agent: AgentKind::Claude,
                label: "Claude Code".into(),
                models: Some(vec![
                    option("default", "Default"),
                    option("opus", "Opus 5.5"),
                    option("sonnet", "Sonnet 5"),
                ]),
            },
            AgentModels {
                agent: AgentKind::OpenCode,
                label: "OpenCode".into(),
                models: Some(vec![
                    option("openrouter/anthropic/claude-sonnet", "Claude Sonnet"),
                    option("openrouter/x/personal", "Personal"),
                    option("openai/gpt", "GPT"),
                ]),
            },
            AgentModels {
                agent: AgentKind::GrokBuild,
                label: "Grok Build".into(),
                models: None,
            },
        ]
    }

    fn names(results: &Results) -> Vec<(AgentKind, String)> {
        results
            .rows()
            .map(|(agent, hit)| (agent, hit.option.name.clone()))
            .collect()
    }

    #[test]
    fn it_finds_a_model_by_name_whatever_the_case() {
        let found = search("OPUS", &agents());
        assert_eq!(names(&found), [(AgentKind::Claude, "Opus 5.5".into())]);
        assert_eq!(found.total, 1);
        assert_eq!(found.searched, 3);
    }

    #[test]
    fn every_word_has_to_match_and_the_agents_name_counts() {
        let found = search("open son", &agents());
        // "son" starts Sonnet and is inside Personal; GPT has no "son".
        assert_eq!(
            names(&found),
            [
                (AgentKind::OpenCode, "Claude Sonnet".into()),
                (AgentKind::OpenCode, "Personal".into())
            ]
        );
        // The agent's name alone finds all its models, in its own order.
        let found = search("claude code", &agents());
        let all: Vec<&str> = found.groups[0]
            .hits
            .iter()
            .map(|h| h.option.name.as_str())
            .collect();
        assert_eq!(found.groups[0].agent, AgentKind::Claude);
        assert_eq!(all, ["Default", "Opus 5.5", "Sonnet 5"]);
    }

    #[test]
    fn the_id_matches_too() {
        let found = search("openrouter/x", &agents());
        assert_eq!(names(&found), [(AgentKind::OpenCode, "Personal".into())]);
    }

    #[test]
    fn a_word_start_comes_before_a_match_inside_a_word() {
        // "son" is inside "Personal" and starts "Sonnet"; Personal is listed
        // first by the agent.
        let listed = vec![AgentModels {
            agent: AgentKind::OpenCode,
            label: "OpenCode".into(),
            models: Some(vec![
                option("a", "Personal"),
                option("b", "Sonnet"),
                option("c", "Sonar"),
            ]),
        }];
        let found = search("son", &listed);
        let all: Vec<String> = names(&found).into_iter().map(|(_, n)| n).collect();
        assert_eq!(all, ["Sonnet", "Sonar", "Personal"]);
    }

    #[test]
    fn the_groups_keep_the_agents_order() {
        let found = search("sonnet", &agents());
        let order: Vec<AgentKind> = found.groups.iter().map(|g| g.agent).collect();
        assert_eq!(order, [AgentKind::Claude, AgentKind::OpenCode]);
    }

    #[test]
    fn an_agent_without_a_list_shows_only_when_named() {
        assert!(
            search("sonnet", &agents())
                .groups
                .iter()
                .all(|g| !g.hits.is_empty())
        );
        let found = search("grok", &agents());
        assert_eq!(
            found.groups,
            [Group {
                agent: AgentKind::GrokBuild,
                hits: Vec::new()
            }]
        );
        assert_eq!(found.total, 0);
    }

    #[test]
    fn it_shows_fifty_rows_and_counts_them_all() {
        let many = |agent, label: &str| AgentModels {
            agent,
            label: label.into(),
            models: Some(
                (0..40)
                    .map(|i| option(&format!("m{i}"), &format!("Model {i}")))
                    .collect(),
            ),
        };
        let found = search(
            "model",
            &[many(AgentKind::Claude, "A"), many(AgentKind::Codex, "B")],
        );
        assert_eq!(found.rows().count(), MAX_ROWS);
        assert_eq!(found.total, 80);
        assert_eq!(found.groups[1].hits.len(), 10);
    }

    #[test]
    fn the_typed_letters_are_marked_in_the_name() {
        let found = search("son cl", &agents()[1..2]);
        let hit = found.rows().next().map(|(_, hit)| hit.clone());
        let hit = hit.expect("OpenCode's Claude Sonnet");
        assert_eq!(hit.option.name, "Claude Sonnet");
        assert_eq!(hit.marks, [0..2, 7..10]);
        // Overlapping words mark once.
        let found = search("opus opu", &agents());
        let marks = found.rows().next().map(|(_, h)| h.marks.clone());
        let whole = std::iter::once(0..4).collect::<Vec<_>>();
        assert_eq!(marks, Some(whole));
        // A word found in the id alone marks nothing.
        let found = search("openrouter/x", &agents());
        assert_eq!(
            found.rows().next().map(|(_, h)| h.marks.clone()),
            Some(vec![])
        );
    }

    #[test]
    fn a_model_out_of_reach_stays_with_its_reason() {
        let listed = vec![AgentModels {
            agent: AgentKind::Claude,
            label: "Claude Code".into(),
            models: Some(vec![SettingOption {
                disabled: Some("Needs a Max plan".into()),
                ..option("opus", "Opus")
            }]),
        }];
        let found = search("opus", &listed);
        let reason = found
            .rows()
            .next()
            .and_then(|(_, h)| h.option.disabled.clone());
        assert_eq!(reason.as_deref(), Some("Needs a Max plan"));
    }

    #[test]
    fn nothing_typed_finds_nothing() {
        assert_eq!(search("  ", &agents()).rows().count(), 0);
    }
}
