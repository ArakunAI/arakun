//! "Keychain" as a source on the secret card: a secret the person already
//! has, in place of typing it. The agent gets that one, for one use.

use super::secret_keep::{caption, inset};
use super::*;
use crate::keychain::agents::{self, Access, Kept};
use crate::ui::{self, Type};

/// A search field shows from this many secrets on, as in Settings.
const SEARCH_FROM: usize = 10;

/// Where the card's secret comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Source {
    #[default]
    Value,
    /// The inputs take password manager references, not values.
    Manager,
    Keychain,
}

/// The card's side of picking a secret.
pub(super) struct UseForm {
    /// The id of the secret picked for each field.
    picks: Vec<Option<String>>,
    pub(super) search: Entity<TextInput>,
    /// The card opened on the keychain, or the person chose a source: it does
    /// not move by itself any more.
    settled: bool,
    /// An input had the keyboard when the card was last drawn. The card does
    /// not take it away: what is typed next would go to the composer.
    pub(super) typing: Cell<bool>,
}

impl UseForm {
    pub(super) fn new(fields: usize, cx: &mut Context<ThreadView>) -> Self {
        Self {
            picks: vec![None; fields],
            search: cx.new(|cx| TextInput::new(t!("keychain-search"), cx).tab_stop()),
            settled: false,
            typing: Cell::new(false),
        }
    }
}

/// The secrets an agent in the card's place can get.
fn usable(access: Option<&Access>) -> Vec<&Kept> {
    match access {
        Some(Access::Open(kept)) => kept.iter().filter(|k| k.here).collect(),
        _ => Vec::new(),
    }
}

/// The secret asked for in each field: by the name the card would save it
/// under, or else by the variable the agent gave.
fn asked_for(req: &SecretRequest, list: &[&Kept]) -> Vec<Option<String>> {
    let labels: Vec<String> = req.fields.iter().map(|f| f.label.clone()).collect();
    let names = super::super::saved_secret::names_for(&req.label, &labels);
    let variables = secret_keep::plain_variables(req);
    let find = |(name, variable): (&String, &String)| {
        let named = list
            .iter()
            .find(|k| k.draft.name.eq_ignore_ascii_case(name));
        let same = |k: &&&Kept| req.variable.is_some() && k.draft.variable == *variable;
        let found = named.or_else(|| list.iter().find(same));
        found.map(|k| k.draft.id.clone())
    };
    names.iter().zip(&variables).map(find).collect()
}

/// Whether a search finds this secret.
fn matches(k: &Kept, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    k.draft.name.to_lowercase().contains(&query)
        || k.draft.variable.to_lowercase().contains(&query)
        || k.draft.hosts.iter().any(|h| h.contains(&query))
}

/// What a search leaves, with the secret that was asked for first. The picked
/// one always stays, on top: Use it never gives a secret that is out of sight.
fn listed<'a>(
    list: &[&'a Kept],
    query: &str,
    asked: Option<&str>,
    picked: Option<&str>,
) -> Vec<&'a Kept> {
    let is = |k: &Kept, id: Option<&str>| id == Some(k.draft.id.as_str());
    let mut out: Vec<&Kept> = list.to_vec();
    out.retain(|k| matches(k, query) || is(k, picked));
    out.sort_by_key(|k| {
        let name = k.draft.name.to_lowercase();
        (matches(k, query), !is(k, asked), name)
    });
    out
}

impl SecretState {
    pub(super) fn manager(&self) -> bool {
        self.source == Source::Manager
    }

    pub(super) fn uses_keychain(&self) -> bool {
        self.source == Source::Keychain
    }

    fn usable(&self) -> Vec<&Kept> {
        usable(self.keychain.as_ref().and_then(|f| f.access()))
    }

    /// The sources the card offers now.
    pub(super) fn sources(&self) -> Vec<(Source, SharedString)> {
        let mut out = vec![
            (Source::Value, t!("agent-view-cards-secret-value")),
            (Source::Manager, t!("agent-view-cards-secret-manager")),
        ];
        if !self.usable().is_empty() {
            out.push((Source::Keychain, t!("agent-view-keep-keychain")));
        }
        out
    }

    /// The secret picked for each field, once every field has one.
    fn picked(&self) -> Option<Vec<Kept>> {
        let list = self.usable();
        let get = |id: &Option<String>| {
            let found = list.iter().find(|k| Some(&k.draft.id) == id.as_ref());
            found.map(|k| (*k).clone())
        };
        self.uses.picks.iter().map(get).collect()
    }

    pub(super) fn use_ready(&self) -> bool {
        self.picked().is_some()
    }
}

impl ThreadView {
    /// The keychain answered: picks what the agent asked for, and opens the
    /// card on it while the person has not touched the card.
    pub(super) fn offer_saved(&mut self, cx: &mut Context<Self>) {
        let Some(req) = self.thread.read(cx).pending_secret() else {
            return;
        };
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let list = state.usable();
        let has = |id: &String| list.iter().any(|k| k.draft.id == *id);
        let asked = asked_for(req, &list);
        let none = list.is_empty();
        let picks = state.uses.picks.iter().zip(asked);
        let picks: Vec<_> = picks
            .map(|(old, asked)| old.clone().filter(has).or(asked))
            .collect();
        let every = picks.iter().all(Option::is_some);
        state.uses.picks = picks;
        if none && state.uses_keychain() {
            state.source = Source::Value;
            return;
        }
        let untouched = !state.uses.settled
            && !state.uses.typing.get()
            && state.source == Source::Value
            && state.keep == Keep::Once
            && state.inputs.iter().all(|i| i.read(cx).text().is_empty());
        if every && untouched {
            state.uses.settled = true;
            state.source = Source::Keychain;
        }
    }

    /// Switches where the secret comes from. What was typed goes when the
    /// inputs change between values and password manager references, so a
    /// value never shows as a reference does.
    pub(super) fn set_secret_source(&mut self, source: Source, cx: &mut Context<Self>) {
        let Some(state) = self
            .secret
            .as_mut()
            .filter(|s| s.source != source && !s.reading)
        else {
            return;
        };
        let had = state.manager();
        state.source = source;
        state.uses.settled = true;
        state.error = None;
        state.note = None;
        let manager = state.manager();
        // A reference stays with its project.
        if manager && state.keep == Keep::Keychain {
            state.keep = Keep::Once;
        }
        if manager != had {
            for (input, shown) in state.inputs.iter().zip(state.revealed.iter_mut()) {
                *shown = false;
                input.update(cx, |i, cx| {
                    i.clear(cx);
                    i.set_revealed(manager, cx);
                    i.set_placeholder(if manager { "op://vault/item/field" } else { "" }, cx);
                });
            }
        }
        self.remeasure_last();
        cx.notify();
    }

    fn pick_saved(&mut self, field: usize, id: &str, cx: &mut Context<Self>) {
        let state = self.secret.as_mut().filter(|s| !s.reading);
        if let Some(state) = state {
            state.error = None;
            if let Some(pick) = state.uses.picks.get_mut(field) {
                *pick = Some(id.to_string());
            }
        }
        cx.notify();
    }

    /// Answers the agent with the picked secrets, as if they were typed. The
    /// project's own answer about the keychain stays as it is.
    pub(super) fn use_saved(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let (Some(picked), Some(form)) = (state.picked(), state.keychain.as_ref()) else {
            return;
        };
        let label = form.label();
        let id = state.id;
        state.reading = true;
        state.error = None;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(async move { agents::use_kept(&picked, label.as_deref()) })
                .await;
            let _ = this.update(cx, |this, cx| this.got_from_keychain(id, got, cx));
        })
        .detach();
        self.remeasure_last();
        cx.notify();
    }

    /// The person's secrets to pick from, a list for each field.
    pub(super) fn saved_rows(&self, req: &SecretRequest, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(state) = &self.secret else {
            return Vec::new();
        };
        let list = state.usable();
        let asked = asked_for(req, &list);
        let many = list.len() >= SEARCH_FROM;
        let query = match many {
            true => state.uses.search.read(cx).text(),
            false => "",
        };
        let mut rows = Vec::new();
        if many {
            let search = ui::field().child(state.uses.search.clone());
            rows.push(inset().child(search).into_any_element());
        }
        for (i, field) in req.fields.iter().enumerate() {
            let first = asked.get(i).cloned().flatten();
            let picked = state.uses.picks.get(i).cloned().flatten();
            let found = listed(&list, query, first.as_deref(), picked.as_deref());
            let none = !found.iter().any(|k| matches(k, query));
            let none = none.then(|| caption(t!("keychain-no-match", query = query)).p(ui::sp(8.)));
            let options = found.into_iter().enumerate().map(|(n, k)| {
                let id = k.draft.id.clone();
                let on = picked.as_ref() == Some(&id);
                option(("secret-saved", i * 1000 + n), k, on)
                    // action: none, picks an answer on this session's secret card.
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_saved(i, &id, cx)))
            });
            let options = div()
                .id(("secret-saved-list", i))
                .role(gpui::Role::RadioGroup)
                .aria_label(field.label.clone())
                .flex()
                .flex_col()
                .max_h(px(LIST_H))
                .overflow_y_scroll()
                .p(ui::sp(4.))
                .children(options)
                .children(none);
            // The border is around what scrolls, or a cut row draws over it.
            let options = div()
                .rounded(ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border_strong())
                .child(options);
            let several = req.fields.len() > 1;
            let row = inset()
                .flex()
                .flex_col()
                .gap(ui::sp(4.))
                .children(several.then(|| caption(field.label.clone().into())))
                .child(options);
            rows.push(row.into_any_element());
        }
        let hint = inset().child(caption(t!("agent-view-use-hint")));
        rows.push(hint.into_any_element());
        rows
    }
}

/// How tall one option is, and the list at most, with the padding above its
/// first row: the half row at its end says that it scrolls.
const OPTION_H: f32 = 28.;
const LIST_H: f32 = 4. + OPTION_H * 5.5;

/// One of the person's secrets: its name, and where it works. Never its value.
fn option(id: (&'static str, usize), k: &Kept, on: bool) -> gpui::Stateful<Div> {
    let name: SharedString = k.draft.name.clone().into();
    let works: SharedString = match k.draft.hosts.as_slice() {
        [] => t!("keychain-works-computers"),
        hosts => hosts.join(", ").into(),
    };
    let label = t!(
        "agent-view-use-option",
        name = name.as_ref(),
        place = works.as_ref()
    );
    ui::labelled(div().id(id), gpui::Role::RadioButton, label)
        .aria_toggled(ui::toggled(on))
        .map(ui::focusable)
        .flex()
        .flex_none()
        .items_center()
        .gap(ui::sp(8.))
        .h(px(OPTION_H))
        .px(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS_SM))
        .cursor_pointer()
        .map(|d| match on {
            true => d.bg(theme::fill_selected()),
            false => d.hover(|s| s.bg(theme::fill_hover())),
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .ty(Type::Label)
                .text_color(match on {
                    true => theme::text(),
                    false => theme::text_muted(),
                })
                .child(name),
        )
        .child(caption(works).min_w_0().truncate())
        .child(
            div()
                .flex_none()
                .w(px(14.))
                .children(on.then(|| icon("tick02", 14.).text_color(theme::text_muted()))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::{Cloud, Draft};

    fn kept(name: &str, variable: &str, here: bool) -> Kept {
        Kept {
            draft: Draft {
                id: format!("id of {name}"),
                name: name.into(),
                variable: variable.into(),
                hosts: vec![format!("api.{}.com", name.to_lowercase())],
                value: None,
                cloud: Cloud::Every,
                computers: true,
                was: Some(1),
            },
            here,
        }
    }

    fn request(args: serde_json::Value) -> SecretRequest {
        SecretRequest::parse(&args).unwrap()
    }

    #[test]
    fn only_secrets_that_work_there_are_offered_and_only_while_open() {
        let open = Access::Open(vec![kept("Here", "A", true), kept("Away", "B", false)]);
        let names: Vec<&str> = usable(Some(&open)).iter().map(|k| &*k.draft.name).collect();
        assert_eq!(names, ["Here"]);
        for shut in [Access::Offline, Access::Locked, Access::NoneYet] {
            assert!(usable(Some(&shut)).is_empty());
        }
        assert!(usable(None).is_empty());
    }

    #[test]
    fn the_secret_asked_for_is_found_by_name_and_then_by_variable() {
        let all = [
            kept("Other", "STRIPE_API_KEY", true),
            kept("Stripe test key", "PAY", true),
        ];
        let list: Vec<&Kept> = all.iter().collect();
        let find = |args| asked_for(&request(args), &list);
        let named = find(serde_json::json!({
            "label": "stripe TEST key", "reason": "To pay.", "variable": "STRIPE_API_KEY",
        }));
        assert_eq!(named, [Some("id of Stripe test key".to_string())]);
        let variable = find(serde_json::json!({
            "label": "A key", "reason": "To pay.", "variable": "STRIPE_API_KEY",
        }));
        assert_eq!(variable, [Some("id of Other".to_string())]);
        // A variable made from the name is not one the agent asked for.
        let made = find(serde_json::json!({"label": "Pay", "reason": "To pay."}));
        assert_eq!(made, [None]);
    }

    #[test]
    fn several_fields_find_what_such_a_card_saved() {
        let all = [
            kept("Staging DB (Password)", "DB_PASSWORD", true),
            kept("Staging DB (User)", "DB_USER", true),
        ];
        let list: Vec<&Kept> = all.iter().collect();
        let req = request(serde_json::json!({
            "label": "Staging DB", "reason": "To run the migration.",
            "fields": [{"name": "u", "label": "User"}, {"name": "p", "label": "Password"}],
        }));
        let found = asked_for(&req, &list);
        let ids = ["id of Staging DB (User)", "id of Staging DB (Password)"];
        assert_eq!(found, ids.map(|id| Some(id.to_string())));
    }

    #[test]
    fn a_search_finds_names_variables_and_hosts_with_the_asked_one_first() {
        let all = [
            kept("Beta", "TOKEN_B", true),
            kept("alpha", "TOKEN_A", true),
            kept("Zeta", "KEY", true),
        ];
        let list: Vec<&Kept> = all.iter().collect();
        let names = |query, first| -> Vec<String> {
            let found = listed(&list, query, first, None);
            found.iter().map(|k| k.draft.name.clone()).collect()
        };
        assert_eq!(names("", None), ["alpha", "Beta", "Zeta"]);
        assert_eq!(names("", Some("id of Zeta")), ["Zeta", "alpha", "Beta"]);
        assert_eq!(names("token", None), ["alpha", "Beta"]);
        assert_eq!(names(" api.zeta ", None), ["Zeta"]);
        assert!(names("nothing", None).is_empty());
    }

    #[test]
    fn a_search_never_hides_the_picked_secret() {
        let all = [kept("Beta", "B", true), kept("Zeta", "Z", true)];
        let list: Vec<&Kept> = all.iter().collect();
        let names = |query| -> Vec<String> {
            let found = listed(&list, query, None, Some("id of Zeta"));
            found.iter().map(|k| k.draft.name.clone()).collect()
        };
        assert_eq!(names(""), ["Beta", "Zeta"]);
        assert_eq!(names("beta"), ["Zeta", "Beta"]);
        assert_eq!(names("nothing"), ["Zeta"]);
    }
}
