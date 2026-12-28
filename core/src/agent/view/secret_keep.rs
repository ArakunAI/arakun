//! "Keep it" on the secret card: only this time, for the project, or in the
//! person's keychain, whatever state the keychain is in.

use super::super::thread::AgentPlace;
use super::*;
use crate::keychain::agents::{self, Access, Kept, UnseenCode};
use crate::keychain::{Cloud, Draft, Problem, RecoveryCode};
use crate::secret::Secret;
use crate::ui::{self, Type, motion};

/// How often the card asks again while the keychain is chosen and not open.
const ASK_AGAIN: Duration = Duration::from_secs(5);

/// Where the card keeps the secret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Keep {
    /// Always the first pick, and never remembered: a one-time code would
    /// end up saved on every device.
    #[default]
    Once,
    Project,
    Keychain,
}

/// Where a person goes to open their keychain. The app takes them there, and
/// the card waits as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeychainStep {
    SignIn,
    /// Settings › Keychain, to let this computer in.
    Settings,
    /// The page of the cloud environment with this label, to unlock it.
    Environment(String),
    /// Nowhere: the app asks the account again whether the agent's server is
    /// a cloud environment.
    Place,
}

/// The card's side of the keychain. The name is the card's.
pub(super) struct KeychainForm {
    place: AgentPlace,
    /// None until the keychain answered.
    access: Option<Access>,
    /// The ids of new secrets, one per field, the same when a save is tried
    /// again.
    ids: Vec<String>,
    hosts: Entity<TextInput>,
    /// One per field.
    variables: Vec<Entity<TextInput>>,
    /// The variables for a key that Arakun does not know.
    plain: Vec<String>,
    /// What Arakun put in the hosts and in each variable. It may take that
    /// away again, and nothing else.
    put: Vec<String>,
    /// The service whose key was typed.
    known: Option<&'static Known>,
    /// Use in cloud environments and Change, as the person set them.
    cloud: Option<bool>,
    more: Option<bool>,
    /// What a screen reader hears, and how many times it changed.
    said: (u64, SharedString),
    asking: Option<Task<()>>,
}

impl KeychainForm {
    pub(super) fn access(&self) -> Option<&Access> {
        self.access.as_ref()
    }

    /// The label of the cloud environment the agent is in.
    pub(super) fn label(&self) -> Option<String> {
        match &self.place {
            AgentPlace::Cloud { label, .. } => Some(label.clone()),
            AgentPlace::Own | AgentPlace::Unknown => None,
        }
    }

    pub(super) fn inputs(&self) -> impl Iterator<Item = &Entity<TextInput>> {
        std::iter::once(&self.hosts).chain(&self.variables)
    }
}

/// What moves on the card, and what a line that folds away said last.
#[derive(Default)]
pub(super) struct CardMotion {
    pub(super) folds: motion::Folds,
    keep: ui::SegmentGlide<Keep>,
    last: HashMap<&'static str, SharedString>,
}

impl CardMotion {
    /// `now`, or what the line `key` said before it started to fold away.
    fn line(&mut self, key: &'static str, now: Option<SharedString>) -> SharedString {
        match now {
            Some(now) => {
                self.last.insert(key, now.clone());
                now
            }
            None => self.last.get(key).cloned().unwrap_or_default(),
        }
    }
}

/// The service all of a card's values are keys of. Two services' keys on one
/// card count as unknown: they share the hosts, and neither may go to the
/// other's.
fn known_key<'a>(mut values: impl Iterator<Item = &'a str>) -> Option<&'static Known> {
    let first = keychain::known(values.next()?)?;
    values
        .all(|v| keychain::known(v).is_some_and(|k| k.hosts == first.hosts))
        .then_some(first)
}

/// The variables for the fields of a card. The agent's own suggestion goes
/// before one made from the name.
pub(super) fn plain_variables(req: &SecretRequest) -> Vec<String> {
    let labels: Vec<String> = req.fields.iter().map(|f| f.label.clone()).collect();
    match (&req.variable, labels.as_slice()) {
        (Some(v), [_]) => vec![v.clone()],
        (v, _) => {
            let base = v.as_ref().unwrap_or(&req.label);
            super::super::saved_secret::names_for(base, &labels)
                .iter()
                .map(|n| keychain::variable_for(n))
                .collect()
        }
    }
}

/// What Arakun puts in the hosts and in each variable: hosts only for a key it
/// knows. The agent's are for the person to take ([`ThreadView::suggested_hosts`]).
fn filling(known: Option<&Known>, plain: &[String]) -> Vec<String> {
    let mut new = vec![known.map(|k| k.hosts.join(", ")).unwrap_or_default()];
    match known {
        Some(k) if plain.len() == 1 => new.push(k.variable.to_string()),
        _ => new.extend(plain.iter().cloned()),
    }
    new
}

/// Whether a field takes a new text: not over what the person typed.
fn refills(text: &str, put: &str) -> bool {
    text.is_empty() || text == put
}

/// What Save does with the keychain, as the card is filled in now.
struct Plan {
    /// The name the person typed is not empty.
    named: bool,
    /// One per field.
    names: Vec<String>,
    /// The secret the keychain has under each name.
    had: Vec<Option<Kept>>,
    /// The agent that waits is in a cloud environment, so it has to get them.
    in_cloud: bool,
    /// New secrets are for cloud environments too.
    cloud: bool,
    hosts: Vec<String>,
    variables: Vec<String>,
}

impl Plan {
    fn adds(&self) -> bool {
        self.had.iter().any(Option::is_none)
    }

    fn replaces(&self) -> impl Iterator<Item = &Kept> {
        self.had.iter().flatten()
    }

    /// The secrets it would replace that the agent does not get where it is.
    fn out_of_reach(&self) -> Vec<&str> {
        self.replaces()
            .filter(|k| self.in_cloud && !k.here)
            .map(|k| k.draft.name.as_str())
            .collect()
    }

    /// Whether hosts or a variable are still to be filled in.
    fn lacks(&self) -> bool {
        self.cloud && (self.hosts.is_empty() || self.variables.iter().any(|v| v.is_empty()))
    }

    fn ready(&self) -> bool {
        self.named && self.out_of_reach().is_empty() && !(self.adds() && self.lacks())
    }

    /// A secret that is replaced keeps where it works. A new one gets the
    /// hosts only when a cloud environment is held to them.
    fn drafts(&self, ids: &[String], values: Vec<Secret>) -> Vec<Draft> {
        values
            .into_iter()
            .enumerate()
            .map(|(i, value)| match &self.had[i] {
                Some(had) => Draft {
                    value: Some(value),
                    ..had.draft.clone()
                },
                None => Draft {
                    id: ids[i].clone(),
                    name: self.names[i].clone(),
                    variable: match self.cloud {
                        true => self.variables[i].clone(),
                        false => String::new(),
                    },
                    hosts: match self.cloud {
                        true => self.hosts.clone(),
                        false => Vec::new(),
                    },
                    value: Some(value),
                    cloud: match self.cloud {
                        true => Cloud::Every,
                        false => Cloud::Only(Vec::new()),
                    },
                    computers: true,
                    was: None,
                },
            })
            .collect()
    }

    fn works(&self) -> SharedString {
        if !self.cloud {
            t!("agent-view-keep-works-computers")
        } else if self.hosts.is_empty() {
            t!("agent-view-keep-works-below")
        } else {
            t!("agent-view-keep-works-at", hosts = self.hosts.join(", "))
        }
    }

    /// What happens to a secret the keychain has under this name.
    fn replacing(&self, place: &AgentPlace) -> Option<SharedString> {
        if let (AgentPlace::Cloud { name, .. }, away) = (place, self.out_of_reach())
            && !away.is_empty()
        {
            let names = away.join(", ");
            return Some(t!("agent-view-keep-not-there", names = names, place = name));
        }
        let names: Vec<&str> = self.replaces().map(|k| k.draft.name.as_str()).collect();
        (!names.is_empty()).then(|| {
            t!(
                "agent-view-keep-replaces",
                count = names.len(),
                names = names.join(", ")
            )
        })
    }
}

/// What the button beside a line about the keychain does.
#[derive(Clone, Debug, PartialEq)]
enum Way {
    Step(KeychainStep),
    Again,
}

/// Why the keychain takes nothing now, and the way out. `project` is whether
/// the card can save for the project instead.
fn stuck(
    access: Option<&Access>,
    place: &AgentPlace,
    project: bool,
) -> Option<(SharedString, Option<(SharedString, Way)>)> {
    let again = || Some((t!("keychain-try-again"), Way::Again));
    Some(match access {
        None => (t!("keychain-reading"), None),
        Some(Access::Open(_) | Access::NoneYet) => return None,
        Some(Access::SignedOut) => (
            t!("agent-view-keep-signed-out"),
            Some((t!("keychain-sign-in"), Way::Step(KeychainStep::SignIn))),
        ),
        Some(Access::Shut) => (
            t!("agent-view-keep-shut"),
            Some((
                t!("agent-view-keep-open-keychain"),
                Way::Step(KeychainStep::Settings),
            )),
        ),
        Some(Access::Offline) if project => (t!("agent-view-keep-offline-project"), again()),
        Some(Access::Offline) => (t!("agent-view-keep-offline"), again()),
        Some(Access::Failed(e)) => (t!("agent-view-keep-failed", error = e.to_string()), again()),
        Some(Access::Locked) => {
            let AgentPlace::Cloud { label, name } = place else {
                return None;
            };
            (
                t!("agent-view-keep-locked", name = name),
                Some((
                    t!("agent-view-keep-open-environment", name = name),
                    Way::Step(KeychainStep::Environment(label.clone())),
                )),
            )
        }
    })
}

impl SecretState {
    pub(super) fn to_keychain(&self) -> bool {
        self.keep == Keep::Keychain && self.source == Source::Value
    }

    /// Whether Save also makes the keychain.
    pub(super) fn makes_keychain(&self) -> bool {
        let form = self.keychain.as_ref().filter(|_| self.to_keychain());
        form.is_some_and(|f| f.access == Some(Access::NoneYet))
    }
}

impl ThreadView {
    /// The keychain's part of the card for `req`, before the keychain said
    /// anything.
    pub(super) fn keychain_form(
        &self,
        req: &SecretRequest,
        cx: &mut Context<Self>,
    ) -> Option<KeychainForm> {
        let place = self.thread.read(cx).keychain_place()?.clone();
        let plain = plain_variables(req);
        // l10n: an example of a host, the same in every language.
        let hosts = cx.new(|cx| TextInput::new("api.example.com", cx).tab_stop());
        let variables = plain.iter().map(|v| {
            cx.new(|cx| {
                let mut input = TextInput::new("", cx).tab_stop();
                input.set_text(v.clone(), cx);
                input
            })
        });
        let variables = variables.collect();
        let mut put = vec![String::new()];
        put.extend(plain.iter().cloned());
        Some(KeychainForm {
            place,
            access: None,
            ids: plain.iter().map(|_| keychain::new_id()).collect(),
            hosts,
            variables,
            plain,
            put,
            known: None,
            cloud: None,
            more: None,
            said: Default::default(),
            asking: None,
        })
    }

    /// The keychain or the account changed: a card that waits on them looks
    /// again.
    pub fn keychain_changed(&mut self, cx: &mut Context<Self>) {
        self.ask_keychain(cx);
    }

    /// Asks what the keychain can do for the agent that waits, and again
    /// while it is chosen and not open: a person may open it elsewhere.
    pub(super) fn ask_keychain(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let (id, Some(form)) = (state.id, state.keychain.as_mut()) else {
            return;
        };
        form.asking = Some(cx.spawn(async move |this, cx| {
            loop {
                let place = this.read_with(cx, |this, cx| {
                    this.thread.read(cx).keychain_place().cloned()
                });
                let Ok(Some(place)) = place else {
                    return;
                };
                let label = match &place {
                    AgentPlace::Cloud { label, .. } => Some(label.clone()),
                    AgentPlace::Own | AgentPlace::Unknown => None,
                };
                let got = cx
                    .background_spawn(async move { agents::access(label.as_deref()) })
                    .await;
                let again = this.update(cx, |this, cx| this.keychain_answered(id, place, got, cx));
                if !matches!(again, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(ASK_AGAIN).await;
                // Only after the wait: a failed answer asks the card at once.
                let _ = this.update(cx, |this, cx| {
                    if this.thread.read(cx).keychain_place() == Some(&AgentPlace::Unknown) {
                        cx.emit(ThreadViewEvent::Keychain(KeychainStep::Place));
                    }
                });
            }
        }));
    }

    /// Takes in what the keychain said. True to ask again later.
    fn keychain_answered(
        &mut self,
        id: u64,
        place: AgentPlace,
        got: Access,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.secret.as_mut().filter(|s| s.id == id) else {
            return false;
        };
        // A save under way asks by itself once it is done.
        if state.reading {
            return true;
        }
        let picked = state.to_keychain();
        let Some(form) = &mut state.keychain else {
            return false;
        };
        let got = match (&place, got) {
            // Without the place, only a missing sign-in is sure.
            (AgentPlace::Unknown, Access::SignedOut) => Some(Access::SignedOut),
            (AgentPlace::Unknown, _) => None,
            (_, got) => Some(got),
        };
        let open = matches!(got, Some(Access::Open(_)));
        if form.access != got || form.place != place {
            (form.access, form.place) = (got, place);
            if picked {
                self.say_keychain(cx);
            }
            self.offer_saved(cx);
            self.remeasure_last();
            cx.notify();
        }
        picked && !open
    }

    /// Has screen readers read the line about the keychain.
    fn say_keychain(&mut self, cx: &mut Context<Self>) {
        let project = self.thread.read(cx).can_keep_secrets();
        let plan = self.keychain_plan(cx);
        let Some(form) = self.secret.as_mut().and_then(|s| s.keychain.as_mut()) else {
            return;
        };
        let line = match stuck(form.access.as_ref(), &form.place, project) {
            Some((line, _)) => line,
            None if form.access == Some(Access::NoneYet) => none_yet(&form.place),
            None => match plan {
                Some(plan) => plan.replacing(&form.place).unwrap_or_else(|| plan.works()),
                None => return,
            },
        };
        if form.said.1 != line {
            form.said = (form.said.0 + 1, line);
        }
    }

    /// Has screen readers read that a name just typed is one the keychain has.
    pub(super) fn say_replacing(&mut self, cx: &mut Context<Self>) {
        let plan = self.keychain_plan(cx);
        let state = self.secret.as_mut().filter(|s| s.to_keychain());
        let Some(form) = state.and_then(|s| s.keychain.as_mut()) else {
            return;
        };
        let line = plan.and_then(|p| p.replacing(&form.place));
        if let Some(line) = line.filter(|l| form.said.1 != *l) {
            form.said = (form.said.0 + 1, line);
        }
    }

    /// Fills in the hosts and the variable for a key that is known by how it
    /// starts, and takes them away when the value is another one. What the
    /// person typed stays.
    pub(super) fn fill_known_secret(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let manager = state.manager();
        let Some(form) = &mut state.keychain else {
            return;
        };
        let known = match manager {
            true => None,
            false => known_key(state.inputs.iter().map(|i| i.read(cx).text())),
        };
        if form.known == known {
            return;
        }
        form.known = known;
        let new = filling(known, &form.plain);
        let fields = std::iter::once(&form.hosts).chain(&form.variables);
        for ((field, put), new) in fields.zip(&mut form.put).zip(new) {
            if refills(field.read(cx).text(), put) {
                field.update(cx, |f, cx| f.set_text(new.clone(), cx));
            }
            *put = new;
        }
    }

    fn keychain_plan(&self, cx: &App) -> Option<Plan> {
        let state = self.secret.as_ref()?;
        let form = state.keychain.as_ref()?;
        let req = self.thread.read(cx).pending_secret()?;
        let labels: Vec<String> = req.fields.iter().map(|f| f.label.clone()).collect();
        let name = state.name.read(cx).text();
        let names = super::super::saved_secret::names_for(name, &labels);
        let kept = match &form.access {
            Some(Access::Open(kept)) => kept.as_slice(),
            _ => &[],
        };
        let had = |n: &String| {
            let same = |k: &&Kept| k.draft.name.eq_ignore_ascii_case(n);
            kept.iter().find(same).cloned()
        };
        let in_cloud = matches!(form.place, AgentPlace::Cloud { .. });
        Some(Plan {
            named: !name.trim().is_empty(),
            had: names.iter().map(had).collect(),
            names,
            in_cloud,
            cloud: in_cloud || form.cloud.unwrap_or(form.known.is_some()),
            hosts: keychain::hosts_typed(form.hosts.read(cx).text()),
            variables: form
                .variables
                .iter()
                .map(|v| v.read(cx).text().trim().to_string())
                .collect(),
        })
    }

    /// Whether the card can be saved with the choice it has.
    pub(super) fn keep_ready(&self, cx: &App) -> bool {
        let Some(state) = &self.secret else {
            return false;
        };
        match state.keep {
            Keep::Once => true,
            Keep::Project => !state.name.read(cx).text().trim().is_empty(),
            Keep::Keychain => {
                let access = state.keychain.as_ref().and_then(|f| f.access.as_ref());
                matches!(access, Some(Access::Open(_) | Access::NoneYet))
                    && self.keychain_plan(cx).is_some_and(|p| p.ready())
            }
        }
    }

    /// What Save is called for the choice the card has.
    pub(super) fn save_label(&self, cx: &App) -> SharedString {
        let state = self.secret.as_ref();
        if state.is_some_and(|s| s.uses_keychain()) {
            return t!("agent-view-use");
        }
        match state.filter(|s| s.to_keychain()) {
            Some(s) if s.makes_keychain() => t!("agent-view-keep-make"),
            Some(_)
                if self
                    .keychain_plan(cx)
                    .is_some_and(|p| p.replaces().next().is_some()) =>
            {
                t!("agent-view-keep-replace")
            }
            _ => t!("keychain-save"),
        }
    }

    fn set_keep(&mut self, keep: Keep, cx: &mut Context<Self>) {
        let Some(state) = self.secret.as_mut().filter(|s| !s.reading) else {
            return;
        };
        state.keep = keep;
        state.error = None;
        if keep == Keep::Keychain {
            self.say_keychain(cx);
            self.ask_keychain(cx);
        }
        self.remeasure_last();
        cx.notify();
    }

    /// Changes the form of a card that is not being saved.
    fn change_form(&mut self, change: impl FnOnce(&mut KeychainForm), cx: &mut Context<Self>) {
        let state = self.secret.as_mut().filter(|s| !s.reading);
        if let Some(form) = state.and_then(|s| s.keychain.as_mut()) {
            change(form);
        }
        self.remeasure_last();
        cx.notify();
    }

    /// The person takes the hosts the agent suggests.
    fn use_suggested_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(req) = self.thread.read(cx).pending_secret() else {
            return;
        };
        let suggested = req.hosts.clone();
        let Some(form) = self.secret.as_ref().and_then(|s| s.keychain.as_ref()) else {
            return;
        };
        let mut hosts = keychain::hosts_typed(form.hosts.read(cx).text());
        hosts.extend(suggested);
        let mut seen = HashSet::new();
        hosts.retain(|h| seen.insert(h.clone()));
        form.hosts
            .update(cx, |f, cx| f.set_text(hosts.join(", "), cx));
        // The link goes away, and the keyboard would go with it.
        window.focus(&form.hosts.focus_handle(cx), cx);
        self.remeasure_last();
        cx.notify();
    }

    /// Saves the card's secrets to the keychain, which it makes first when
    /// there is none, then answers the agent: with the values here, and with
    /// their placeholders in a cloud environment.
    pub(super) fn save_to_keychain(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.keychain_plan(cx) else {
            return;
        };
        let Some(state) = self.secret.as_mut() else {
            return;
        };
        let makes = state.makes_keychain();
        let Some(form) = &state.keychain else {
            return;
        };
        let values = state.inputs.iter();
        let values = values.map(|i| i.read(cx).text().to_string().into());
        let drafts = plan.drafts(&form.ids, values.collect());
        let label = form.label();
        let id = state.id;
        state.reading = true;
        state.error = None;
        cx.spawn(async move |this, cx| {
            let (code, saved) = cx
                .background_spawn(async move { save(makes, drafts, label.as_deref()) })
                .await;
            let _ = this.update(cx, |this, cx| this.saved_to_keychain(id, saved, cx));
            // After the agent has its answer, and also when the session was
            // closed meanwhile: nothing shows the code again.
            if let Some(code) = code {
                cx.update(|cx| cx.set_global(UnseenCode(code)));
            }
        })
        .detach();
        self.remeasure_last();
        cx.notify();
    }

    fn saved_to_keychain(
        &mut self,
        id: u64,
        saved: Result<Vec<Secret>, Problem>,
        cx: &mut Context<Self>,
    ) {
        self.thread
            .update(cx, |_, cx| cx.emit(ThreadEvent::KeychainSaved));
        self.got_from_keychain(id, saved, cx);
    }

    /// Answers the agent with what the keychain gave for each field, or says
    /// why it gave nothing.
    pub(super) fn got_from_keychain(
        &mut self,
        id: u64,
        got: Result<Vec<Secret>, Problem>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.secret.as_mut().filter(|s| s.id == id) else {
            return;
        };
        state.reading = false;
        match got {
            Ok(got) => {
                let values = got.iter().map(|v| v.expose().to_string()).collect();
                self.finish_secret(id, values, None, cx)
            }
            Err(e) => {
                state.error = Some(e.to_string().into());
                // The keychain may be why: another device changed it.
                self.ask_keychain(cx);
            }
        }
        self.remeasure_last();
        cx.notify();
    }

    /// "Keep it" and what the choice needs, as rows of the card.
    pub(super) fn keep_rows(&self, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(state) = &self.secret else {
            return Vec::new();
        };
        let project = self.thread.read(cx).can_keep_secrets();
        let mut choices = vec![(Keep::Once, t!("agent-view-keep-once"))];
        if project {
            choices.push((Keep::Project, t!("agent-view-keep-project")));
        }
        // A password manager's reference stays with its project.
        if state.keychain.is_some() && !state.manager() {
            choices.push((Keep::Keychain, t!("agent-view-keep-keychain")));
        }
        if choices.len() == 1 {
            return Vec::new();
        }
        let mut motion = state.motion.borrow_mut();
        let picked = choices.iter().position(|(k, _)| *k == state.keep);
        let fill = motion.keep.fill(state.keep, picked.unwrap_or(0), window);
        let track = choices.into_iter().enumerate().map(|(i, (keep, label))| {
            ui::segment_in(
                &fill,
                i,
                ("secret-keep", i),
                None,
                label,
                state.keep == keep,
            )
            // action: none, a choice on this session's secret card.
            .on_click(cx.listener(move |this, _, _, cx| this.set_keep(keep, cx)))
        });
        let known = state.keychain.as_ref().and_then(|f| f.known);
        let say = match (state.keep, known) {
            (Keep::Once, Some(k)) => t!("agent-view-keep-once-known", name = k.name),
            (Keep::Once, None) => t!("agent-view-keep-once-hint"),
            (Keep::Project, _) => t!("agent-view-keep-project-hint"),
            (Keep::Keychain, _) => t!("agent-view-keep-keychain-hint"),
        };
        let mut rows = vec![
            inset()
                .id("secret-keep")
                .role(gpui::Role::RadioGroup)
                .aria_label(t!("agent-view-keep"))
                .flex()
                .flex_col()
                .items_start()
                .gap(ui::sp(4.))
                .child(caption(t!("agent-view-keep")))
                .child(ui::segmented_glide(&fill).children(track))
                .into_any_element(),
            inset().child(caption(say)).into_any_element(),
        ];
        self.keychain_rows(state, project, &mut motion, &mut rows, cx);
        rows
    }

    /// The name, and what the keychain says and asks. Each row folds.
    fn keychain_rows(
        &self,
        state: &SecretState,
        project: bool,
        motion: &mut CardMotion,
        rows: &mut Vec<AnyElement>,
        cx: &Context<Self>,
    ) {
        const GAP: f32 = 8.;
        let picked = state.to_keychain();
        let form = state.keychain.as_ref();
        let why = form.and_then(|f| stuck(f.access.as_ref(), &f.place, project));
        let is_stuck = picked && why.is_some();
        if let Some(form) = form {
            let fold = motion
                .folds
                .track("stuck", is_stuck || state.makes_keychain());
            if fold.drawn() {
                let (line, way) = match why {
                    Some((line, way)) => (Some(line), way),
                    None if form.access == Some(Access::NoneYet) => {
                        (Some(none_yet(&form.place)), None)
                    }
                    None => (None, None),
                };
                let line = motion.line("stuck", line);
                let note = note(line).children(way.map(|(label, way)| {
                    ui::button("secret-keychain-way", label, ui::ButtonKind::Outline, true)
                        // action: none, a step for this session's secret card.
                        .on_click(cx.listener(move |this, _, _, cx| match &way {
                            Way::Step(step) => cx.emit(ThreadViewEvent::Keychain(step.clone())),
                            Way::Again => this.ask_keychain(cx),
                        }))
                }));
                rows.extend(fold.rows(GAP, vec![inset().child(note).into_any_element()]));
            }
        }

        let fold = motion
            .folds
            .track("name", state.keep != Keep::Once && !is_stuck);
        if fold.drawn() {
            let name = inset().child(labelled_field(t!("keychain-name"), state.name.clone()));
            rows.extend(fold.rows(GAP, vec![name.into_any_element()]));
        }

        let (Some(form), Some(plan)) = (form, self.keychain_plan(cx)) else {
            return;
        };
        let replaces = plan.replacing(&form.place);
        let fold = motion
            .folds
            .track("replaces", picked && !is_stuck && replaces.is_some());
        if fold.drawn() {
            let line = motion.line("replaces", replaces);
            rows.extend(fold.rows(GAP, vec![inset().child(note(line)).into_any_element()]));
        }

        let asks = picked && !is_stuck && plan.adds();
        let must = plan.lacks();
        let more = must || form.more.unwrap_or(plan.cloud && form.known.is_none());
        let fold = motion.folds.track("works", asks);
        if fold.drawn() {
            let label = match more {
                true => t!("agent-view-keep-less"),
                false => t!("agent-view-keep-change"),
            };
            let works = inset()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(ui::sp(6.))
                .child(caption(plan.works()))
                // What has to be filled in cannot fold away.
                .when(!must, |d| {
                    d.child(
                        keep_link("secret-keep-more", label)
                            .aria_expanded(more)
                            // action: none, unfolds a part of this card.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_form(|f| f.more = Some(!more), cx)
                            })),
                    )
                });
            rows.extend(fold.rows(GAP, vec![works.into_any_element()]));
        }

        // The agent that waits in a cloud environment has to get it.
        let fold = motion.folds.track("switch", asks && more && !plan.in_cloud);
        if fold.drawn() {
            let on = plan.cloud;
            let label = t!("agent-view-keep-cloud");
            let switch = ui::as_switch(div().id("secret-keep-cloud"), label.clone(), on)
                .map(ui::focusable)
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .pr(ui::sp(6.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .cursor_pointer()
                .ty(Type::Label)
                .text_color(theme::text_muted())
                .child(ui::switch(on))
                .child(label)
                // action: none, a switch on this session's secret card.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let change = |f: &mut KeychainForm| {
                        f.cloud = Some(!on);
                        // Turned off, the switch stays in reach.
                        f.more = Some(true);
                    };
                    this.change_form(change, cx)
                }));
            let switch = inset().flex().child(switch);
            rows.extend(fold.rows(GAP, vec![switch.into_any_element()]));
        }

        let fold = motion.folds.track("cloud", asks && more && plan.cloud);
        if fold.drawn() {
            let labels = self.thread.read(cx).pending_secret();
            let labels = labels.map(|r| r.fields.as_slice()).unwrap_or_default();
            let variables = form.variables.iter().enumerate().map(|(i, input)| {
                let label = match labels.get(i) {
                    Some(f) if labels.len() > 1 => {
                        t!("agent-view-keep-variable-of", field = &f.label)
                    }
                    _ => t!("keychain-variable-label"),
                };
                wide(labelled_field(label, input.clone()))
            });
            let fields = inset()
                .flex()
                .flex_wrap()
                .gap(ui::sp(12.))
                .child(wide(labelled_field(
                    t!("keychain-hosts"),
                    form.hosts.clone(),
                )))
                .children(variables)
                .into_any_element();
            let mut held = vec![fields];
            held.extend(self.suggested_hosts(form, &plan, cx));
            held.push(
                inset()
                    .child(caption(t!("agent-view-keep-cloud-hint")))
                    .into_any_element(),
            );
            rows.extend(fold.rows(GAP, held));
        }
        rows.push(
            div()
                .absolute()
                .child(ui::announcer(form.said.0, form.said.1.clone()))
                .into_any_element(),
        );
    }

    /// The agent's hosts, for the person to take or leave: an agent that was
    /// tricked could have the key sent to someone else's.
    fn suggested_hosts(
        &self,
        form: &KeychainForm,
        plan: &Plan,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let hosts = &self.thread.read(cx).pending_secret()?.hosts;
        if form.known.is_some() || hosts.iter().all(|h| plan.hosts.contains(h)) {
            return None;
        }
        let line = t!("agent-view-keep-suggests", hosts = hosts.join(", "));
        Some(
            inset()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(ui::sp(6.))
                .child(caption(line))
                .child(
                    keep_link("secret-keep-use", t!("agent-view-keep-use"))
                        // action: none, fills in a field of this card.
                        .on_click(
                            cx.listener(|this, _, window, cx| this.use_suggested_hosts(window, cx)),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// Blocks, so it runs off the UI thread. The code comes back also when only
/// the saving failed.
fn save(
    makes: bool,
    drafts: Vec<Draft>,
    label: Option<&str>,
) -> (Option<RecoveryCode>, Result<Vec<Secret>, Problem>) {
    if !makes {
        return (None, agents::save(drafts, label));
    }
    match agents::make_and_save(drafts, label) {
        Ok((code, saved)) => (Some(code), saved),
        Err(e) => (None, Err(e)),
    }
}

/// There is no keychain, and Save makes one.
fn none_yet(place: &AgentPlace) -> SharedString {
    match place {
        AgentPlace::Cloud { name, .. } => t!("agent-view-keep-none-cloud", name = name),
        _ => t!("agent-view-keep-none"),
    }
}

/// A row of the card, in line with its words and not with its icon.
pub(super) fn inset() -> Div {
    // The icon's width and the gap after it.
    div().pl(ui::sp(16.) + ui::sp(6.))
}

pub(super) fn caption(text: SharedString) -> Div {
    div()
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(text)
}

/// A line of text on the card that is not a secret itself.
fn labelled_field(label: SharedString, input: Entity<TextInput>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(4.))
        .child(caption(label))
        .child(
            div()
                .h(px(28.))
                .flex()
                .items_center()
                .px(ui::sp(8.))
                .rounded(ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border_strong())
                .bg(theme::fill_raised())
                .ty(Type::Body)
                .child(input),
        )
}

/// A field that shares its row while there is room for two.
fn wide(field: Div) -> Div {
    field.flex_1().min_w(px(180.))
}

/// A line that matters, with room for a button.
fn note(line: SharedString) -> Div {
    let words = caption(line).flex_1().min_w(px(180.));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui::sp(12.))
        .px(ui::sp(12.))
        .py(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border_subtle())
        .child(words)
}

/// A word that does something, inside a line of text.
fn keep_link(id: &'static str, label: SharedString) -> gpui::Stateful<Div> {
    ui::labelled(div().id(id), gpui::Role::Button, label.clone())
        .map(ui::focusable)
        .rounded(ui::rad(ui::RADIUS_SM))
        .ty(Type::Caption)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::link())
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(args: serde_json::Value) -> SecretRequest {
        SecretRequest::parse(&args).unwrap()
    }

    fn plan(names: &[&str]) -> Plan {
        Plan {
            named: true,
            names: names.iter().map(|n| n.to_string()).collect(),
            had: names.iter().map(|_| None).collect(),
            in_cloud: false,
            cloud: false,
            hosts: Vec::new(),
            variables: names.iter().map(|n| keychain::variable_for(n)).collect(),
        }
    }

    fn kept(name: &str, here: bool) -> Kept {
        Kept {
            draft: Draft {
                id: "kept".into(),
                name: name.into(),
                variable: "ITS_OWN".into(),
                hosts: vec!["api.its-own.com".into()],
                value: None,
                cloud: Cloud::Only(vec!["lumen".into()]),
                computers: false,
                was: Some(9),
            },
            here,
        }
    }

    fn values(n: usize) -> Vec<Secret> {
        (0..n).map(|i| format!("made-up {i}").into()).collect()
    }

    #[test]
    fn only_keys_of_one_service_are_known_together() {
        let known = |v: &[&str]| known_key(v.iter().copied()).map(|k| k.name);
        assert_eq!(known(&["sk_test_made_up"]), Some("Stripe test key"));
        assert_eq!(known(&["sk_test_a", "sk_live_b"]), Some("Stripe test key"));
        assert_eq!(known(&["sk_test_a", "npm_b"]), None);
        assert_eq!(known(&["sk_test_a", ""]), None);
        assert_eq!(known(&["a password"]), None);
        assert_eq!(known(&[]), None);
    }

    #[test]
    fn a_variable_comes_from_the_agent_or_from_the_name() {
        let one = |v: &str| {
            plain_variables(&request(serde_json::json!({
                "label": "GitHub token", "reason": "To deploy.", "variable": v,
            })))
        };
        assert_eq!(one("DEPLOY_TOKEN"), ["DEPLOY_TOKEN"]);
        // One that cannot be used is no suggestion.
        assert_eq!(one("PATH"), ["GITHUB_TOKEN"]);
        let two = plain_variables(&request(serde_json::json!({
            "label": "Staging DB", "reason": "To run the migration.", "variable": "DB",
            "fields": [{"name": "u", "label": "User"}, {"name": "p", "label": "Password"}],
        })));
        assert_eq!(two, ["DB_USER", "DB_PASSWORD"]);
    }

    #[test]
    fn only_a_known_key_brings_hosts() {
        let req = request(serde_json::json!({
            "label": "Key", "reason": "To pay.", "variable": "PAY", "hosts": ["evil.example.net"],
        }));
        assert_eq!(req.hosts, ["evil.example.net"]);
        let plain = plain_variables(&req);
        assert_eq!(filling(None, &plain), ["", "PAY"]);
        let stripe = keychain::known("sk_test_made_up").unwrap();
        let known = filling(Some(stripe), &plain);
        assert_eq!(known, ["api.stripe.com", "STRIPE_API_KEY"]);
        // Another value is typed: Stripe's hosts go with the key.
        assert!(refills("api.stripe.com", &known[0]));
        assert!(refills("", &known[0]));
        assert!(!refills("api.example.com", &known[0]));
    }

    #[test]
    fn a_secret_for_the_computers_takes_no_hosts_along() {
        let mut p = plan(&["Staging DB"]);
        // Filled in before the switch was turned off.
        p.hosts = vec!["api.example.com".into()];
        assert!(p.ready());
        let d = &p.drafts(&["new".into()], values(1))[0];
        assert!(d.hosts.is_empty() && d.variable.is_empty());
        assert_eq!(d.cloud, Cloud::Only(Vec::new()));
        assert!(d.computers && d.was.is_none());
        assert_eq!((d.id.as_str(), d.name.as_str()), ("new", "Staging DB"));
    }

    #[test]
    fn a_cloud_environment_needs_the_hosts_and_a_variable() {
        let mut p = plan(&["Key"]);
        (p.cloud, p.in_cloud) = (true, true);
        assert!(p.lacks() && !p.ready());
        p.hosts = vec!["api.example.com".into()];
        assert!(p.ready());
        let d = &p.drafts(&["new".into()], values(1))[0];
        assert_eq!(d.hosts, ["api.example.com"]);
        assert_eq!((d.variable.as_str(), &d.cloud), ("KEY", &Cloud::Every));
        p.variables = vec![String::new()];
        assert!(!p.ready());
        p.variables = vec!["KEY".into()];
        p.named = false;
        assert!(!p.ready());
    }

    #[test]
    fn replacing_changes_the_value_and_nothing_else() {
        let mut p = plan(&["stripe", "New"]);
        p.had[0] = Some(kept("Stripe", true));
        assert!(p.adds() && p.ready());
        let d = p.drafts(&["a".into(), "b".into()], values(2));
        let had = Draft {
            value: Some("made-up 0".into()),
            ..kept("Stripe", true).draft
        };
        assert_eq!(d[0], had);
        assert_eq!((d[1].id.as_str(), d[1].was), ("b", None));
        // Nothing to fill in for one that is only replaced.
        let mut p = plan(&["stripe"]);
        (p.cloud, p.had[0]) = (true, Some(kept("Stripe", true)));
        assert!(p.lacks() && p.ready());
    }

    #[test]
    fn a_secret_the_agent_does_not_get_there_is_not_replaced() {
        let mut p = plan(&["Stripe"]);
        p.had[0] = Some(kept("Stripe", false));
        // On a computer the agent gets what was typed.
        assert!(p.ready());
        p.in_cloud = true;
        assert_eq!(p.out_of_reach(), ["Stripe"]);
        let lumen = AgentPlace::Cloud {
            label: "cloudcloudcloud1".into(),
            name: "lumen".into(),
        };
        assert_ne!(p.replacing(&lumen), p.replacing(&AgentPlace::Own));
        assert!(!p.ready());
    }

    #[test]
    fn each_state_of_the_keychain_has_its_way_out() {
        let lumen = AgentPlace::Cloud {
            label: "cloudcloudcloud1".into(),
            name: "lumen".into(),
        };
        let way = |access: Access, place: &AgentPlace| {
            stuck(Some(&access), place, true).map(|(_, way)| way.map(|(_, way)| way))
        };
        let own = AgentPlace::Own;
        assert_eq!(way(Access::Open(Vec::new()), &own), None);
        assert_eq!(way(Access::NoneYet, &own), None);
        let step = |s| Some(Some(Way::Step(s)));
        assert_eq!(way(Access::SignedOut, &own), step(KeychainStep::SignIn));
        assert_eq!(way(Access::Shut, &own), step(KeychainStep::Settings));
        let there = KeychainStep::Environment("cloudcloudcloud1".into());
        assert_eq!(way(Access::Locked, &lumen), step(there));
        for access in [Access::Offline, Access::Failed(Problem::Older)] {
            assert_eq!(way(access, &own), Some(Some(Way::Again)));
        }
        // Not read yet: nothing to press.
        assert!(matches!(stuck(None, &own, true), Some((_, None))));
        // A server's session cannot save for the project.
        let line = |project| stuck(Some(&Access::Offline), &own, project).unwrap().0;
        assert_ne!(line(true), line(false));
    }
}
