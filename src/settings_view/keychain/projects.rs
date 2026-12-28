//! This computer's projects in Settings › Keychain: the secrets saved in
//! them, which can move to the keychain, and which of them may use it.

use super::*;

/// A project on this computer, as far as its secrets go.
#[derive(Clone, PartialEq)]
pub struct KeyProject {
    pub path: PathBuf,
    pub name: SharedString,
    pub secrets: Vec<Saved>,
    /// Its agents may use the keychain.
    pub keychain: bool,
}

/// A secret saved in a project.
#[derive(Clone)]
pub(super) struct InProject {
    path: PathBuf,
    project: SharedString,
    saved: Saved,
}

impl InProject {
    /// Whether Move all takes it. A move would end the variable a project's
    /// agents start with, and copy what a password manager keeps.
    fn moves_with_all(&self) -> bool {
        self.saved.env.is_none() && self.saved.reference.is_none()
    }

    fn hint(&self) -> SharedString {
        let project = &*self.project;
        match (&self.saved.reference, &self.saved.env) {
            (Some(_), _) => t!("keychain-saved-manager", project = project),
            (None, Some(variable)) => {
                t!(
                    "keychain-saved-variable",
                    project = project,
                    variable = variable
                )
            }
            (None, None) => t!("keychain-saved-here", project = project),
        }
    }
}

/// What is on its way to the keychain now.
pub(super) enum Moving {
    One(String),
    All,
}

/// The two groups, and what a move did.
#[derive(Default)]
pub(super) struct Projects {
    list: Vec<KeyProject>,
    moving: Option<Moving>,
    /// What the last move did, and whether that line is a failure.
    said: Vec<(SharedString, bool)>,
    /// Counts the moves that said something, for screen readers.
    moves: u64,
    saved: RefCell<motion::Rows<InProject>>,
    allowed: RefCell<motion::Rows<(PathBuf, SharedString)>>,
}

impl Projects {
    fn saved(&self) -> Vec<InProject> {
        let of = |p: &KeyProject| {
            let (path, project) = (p.path.clone(), p.name.clone());
            p.secrets.clone().into_iter().map(move |saved| InProject {
                path: path.clone(),
                project: project.clone(),
                saved,
            })
        };
        self.list.iter().flat_map(of).collect()
    }

    pub(super) fn forget_said(&mut self) {
        self.said.clear();
    }

    pub(super) fn drawn(&self, window: &Window) {
        self.saved.borrow_mut().drawn(window);
        self.allowed.borrow_mut().drawn(window);
    }

    pub(super) fn announcer(&self) -> impl IntoElement {
        let said: Vec<&str> = self.said.iter().map(|(text, _)| &**text).collect();
        ui::announcer(self.moves, said.join(" ").into())
    }
}

/// How the secrets of one move did.
#[derive(Default)]
struct Outcome {
    moved: usize,
    /// The name each had, and the one it has now.
    renamed: Vec<(String, String)>,
    /// Those still in their project, and why.
    stayed: Vec<(InProject, String)>,
}

impl Outcome {
    fn say(&self) -> Vec<(SharedString, bool)> {
        let mut said = Vec::new();
        if self.moved > 0 {
            said.push((t!("keychain-moved", count = self.moved), false));
        }
        for (name, new) in &self.renamed {
            said.push((t!("keychain-moved-renamed", name = name, new = new), false));
        }
        // One line for each reason, not for each secret.
        let mut reasons: Vec<(&str, Vec<String>)> = Vec::new();
        for (s, why) in &self.stayed {
            let name = format!("{} ({})", s.saved.name, s.project);
            match reasons.iter_mut().find(|(r, _)| r == why) {
                Some((_, names)) => names.push(name),
                None => reasons.push((why, vec![name])),
            }
        }
        for (why, names) in reasons {
            let line = t!(
                "keychain-move-stayed",
                count = names.len(),
                names = names.join(", "),
                why = why
            );
            said.push((line, true));
        }
        said
    }
}

/// Whether the next secret would fail the same way.
fn ends_all(problem: &Problem) -> bool {
    !matches!(problem, Problem::Refused(why) if *why != Refused::Full)
}

/// Saves a project's secret as a new one, without a question: at its service's
/// hosts when Arakun knows the key, else for the computers only. Gives the
/// name it got if that is another one.
fn put(k: &Handle, name: &str, project: &str, value: Secret) -> Result<Option<String>, Problem> {
    let known = core::known(value.expose());
    let mut draft = Draft {
        id: core::new_id(),
        name: name.to_string(),
        variable: known.map(|k| k.variable.to_string()).unwrap_or_default(),
        hosts: known.map_or(Vec::new(), |k| {
            k.hosts.iter().map(|h| h.to_string()).collect()
        }),
        value: Some(value.clone()),
        cloud: known.map_or(Cloud::Only(Vec::new()), |_| Cloud::Every),
        computers: true,
        was: None,
    };
    loop {
        let refused = match k.change(&Change::Save(draft.clone())) {
            Ok(_) => return Ok((draft.name != name).then_some(draft.name)),
            Err(Problem::Refused(why)) => why,
            Err(e) => return Err(e),
        };
        match &refused {
            // Another secret has the variable in the cloud environments. On
            // the computers both work.
            Refused::VariableTaken { .. } if !draft.cloud.is_none() => {
                draft.cloud = Cloud::Only(Vec::new());
            }
            Refused::NameTaken(_) if draft.name == name => {
                if has(k, name, &value)? {
                    return Ok(None);
                }
                draft.name = format!("{name} ({project})");
                if draft.name.chars().count() > core::MAX_NAME {
                    return Err(Problem::Refused(refused));
                }
            }
            _ => return Err(Problem::Refused(refused)),
        }
    }
}

/// Whether the keychain has the same secret for the computers: a move that
/// was cut short, or two projects with the same key.
fn has(k: &Handle, name: &str, value: &Secret) -> Result<bool, Problem> {
    let State::Open(open) = k.state()? else {
        return Ok(false);
    };
    Ok(open.contents.secrets.iter().any(|s| {
        s.computers
            && s.name.eq_ignore_ascii_case(name)
            && s.value.expose() == value.expose().trim()
    }))
}

impl KeychainPage {
    /// The projects on this computer, whenever one changes.
    pub fn set_projects(&mut self, list: Vec<KeyProject>, cx: &mut Context<Self>) {
        if self.projects.list != list {
            self.projects.list = list;
            cx.notify();
        }
    }

    /// Moves `list` to the keychain, one after the other. Each leaves its
    /// project only once the keychain has it.
    fn move_saved(&mut self, moving: Moving, list: Vec<InProject>, cx: &mut Context<Self>) {
        if self.busy || list.is_empty() {
            return;
        }
        self.busy = true;
        self.note = None;
        self.projects.forget_said();
        self.projects.moving = Some(moving);
        // The button that was pressed goes with its row.
        self.refocus = true;
        cx.spawn(async move |this, cx| {
            let mut outcome = Outcome::default();
            let mut list = list.into_iter();
            while let Some(s) = list.next() {
                let read = s.saved.clone();
                let value = cx
                    .background_spawn(crate::guard::task(
                        async move { saved_secret::value(&read) },
                    ))
                    .await;
                let Ok(value) = value else {
                    outcome
                        .stayed
                        .push((s, t!("keychain-move-no-value").to_string()));
                    continue;
                };
                let (name, project) = (s.saved.name.clone(), s.project.clone());
                let run = this.update(cx, |this, cx| {
                    this.store.update(cx, |store, cx| {
                        store.run(move |k| put(k, &name, &project, value), cx)
                    })
                });
                let Ok(run) = run else {
                    return;
                };
                match run.await {
                    Ok(renamed) => {
                        outcome.moved += 1;
                        if let Some(new) = renamed {
                            outcome.renamed.push((s.saved.name.clone(), new));
                        }
                        let _ = this.update(cx, |_, cx| {
                            cx.emit(KeychainEvent::Moved {
                                project: s.path,
                                saved: s.saved,
                            })
                        });
                    }
                    Err(e) => {
                        let why = e.to_string();
                        outcome.stayed.push((s, why.clone()));
                        if ends_all(&e) {
                            let rest = list.by_ref().map(|s| (s, why.clone()));
                            outcome.stayed.extend(rest);
                        }
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.projects.moving = None;
                this.projects.said = outcome.say();
                this.projects.moves += 1;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The groups about projects. One with nothing in it is not there.
    pub(super) fn render_projects(&self, open: &Open, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let saved = self.projects.saved();
        let allowed: Vec<_> = (self.projects.list.iter())
            .filter(|p| p.keychain)
            .map(|p| (p.path.clone(), p.name.clone()))
            .collect();
        let mut folds = self.folds.borrow_mut();
        let saved_at = folds.track("saved-in-projects", !saved.is_empty());
        let said_at = folds.track("moved", !self.projects.said.is_empty());
        let allowed_at = folds.track("projects-allowed", !allowed.is_empty());
        drop(folds);

        let mut parts = saved_at.rows(GAP, vec![self.render_saved(saved, open, cx)]);
        let said = div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .px(ui::sp(4.))
            .children(self.projects.said.iter().map(note));
        parts.extend(said_at.rows(GAP, vec![said.into_any_element()]));
        parts.extend(allowed_at.rows(GAP, vec![self.render_allowed(allowed, cx)]));
        parts
    }

    fn render_saved(
        &self,
        saved: Vec<InProject>,
        open: &Open,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let can = !open.offline;
        let with_all: Vec<InProject> = (saved.iter())
            .filter(|s| s.moves_with_all())
            .cloned()
            .collect();
        let some_stay = with_all.len() < saved.len();
        let keyed = |s: InProject| (SharedString::from(s.saved.id.clone()), s);
        let tracked = (self.projects.saved.borrow_mut())
            .track("saved", saved.into_iter().map(keyed).collect());
        let rows = tracked.into_iter().enumerate().map(|(i, at)| {
            let s = at.row.clone();
            let leaving = at.leaving;
            // What a password manager keeps stays there.
            let control = if s.saved.reference.is_some() {
                div().into_any_element()
            } else {
                self.move_button(&s, can, cx)
            };
            let id = SharedString::from(format!("keychain-saved-{}", s.saved.id));
            let row = line(id, s.saved.name.clone().into(), s.hint(), control);
            at.draw(0., vec![part(i, row, leaving)])
        });
        let card = ui::surface_card().children(rows);

        let moving_all = matches!(self.projects.moving, Some(Moving::All));
        // With one to move, its row says the same.
        let all_at = (self.folds.borrow_mut()).track("move-all", with_all.len() > 1 || moving_all);
        let label = if moving_all {
            t!("keychain-moving")
        } else {
            t!("keychain-move-all", count = with_all.len())
        };
        let all = self.button(
            "keychain-move-all",
            label,
            ButtonKind::Outline,
            can,
            cx,
            move |this, _, cx| this.move_saved(Moving::All, with_all.clone(), cx),
        );
        let all = div()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .child(all)
            .children(some_stay.then(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .ty(Type::Caption)
                    .line_height(px(16.))
                    .text_color(theme::text_subtle())
                    .child(t!("keychain-move-all-leaves"))
            }))
            .into_any_element();
        captioned(t!("keychain-saved"), card)
            .children(all_at.rows(8., vec![all]))
            .into_any_element()
    }

    fn move_button(&self, s: &InProject, can: bool, cx: &mut Context<Self>) -> AnyElement {
        let mine = matches!(&self.projects.moving, Some(Moving::One(id)) if *id == s.saved.id);
        let moved = s.clone();
        self.button(
            SharedString::from(format!("keychain-move-{}", s.saved.id)),
            if mine {
                t!("keychain-moving")
            } else {
                t!("keychain-move")
            },
            ButtonKind::Ghost,
            can,
            cx,
            move |this, window, cx| {
                let s = moved.clone();
                if s.saved.env.is_some() {
                    // The variable ends with the move, so the form asks.
                    this.open_move(s.path, s.saved, window, cx);
                } else {
                    this.move_saved(Moving::One(s.saved.id.clone()), vec![s], cx);
                }
            },
        )
        .aria_label(t!(
            "keychain-move-named",
            name = &s.saved.name,
            project = &*s.project
        ))
        .into_any_element()
    }

    fn render_allowed(
        &self,
        allowed: Vec<(PathBuf, SharedString)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let keyed = |p: (PathBuf, SharedString)| (p.0.to_string_lossy().into_owned().into(), p);
        let tracked = (self.projects.allowed.borrow_mut())
            .track("allowed", allowed.into_iter().map(keyed).collect());
        let rows = tracked.into_iter().enumerate().map(|(i, at)| {
            let (path, name) = at.row.clone();
            let leaving = at.leaving;
            let key = path.display().to_string();
            let stop = self
                .button(
                    SharedString::from(format!("keychain-stop-{key}")),
                    t!("keychain-project-stop"),
                    ButtonKind::Ghost,
                    true,
                    cx,
                    move |this, _, cx| {
                        this.refocus = true;
                        cx.emit(KeychainEvent::Stop(path.clone()));
                        cx.notify();
                    },
                )
                .aria_label(t!("keychain-project-stop-named", name = &*name));
            let id = SharedString::from(format!("keychain-allowed-{key}"));
            let row = line(
                id,
                name,
                t!("keychain-project-hint"),
                stop.into_any_element(),
            );
            at.draw(0., vec![part(i, row, leaving)])
        });
        let card = ui::surface_card().children(rows);
        captioned(t!("keychain-projects"), card).into_any_element()
    }
}

/// A row of a card whose rows come and go: `group` draws its lines around
/// them, which would stay while a row leaves.
fn part(i: usize, row: AnyElement, leaving: bool) -> AnyElement {
    let row = div()
        .when(i > 0, |d| {
            d.border_t_1().border_color(theme::border_subtle())
        })
        .child(row);
    if leaving {
        motion::inert(row)
    } else {
        row.into_any_element()
    }
}

/// `titled` for a card of its own.
fn captioned(caption: SharedString, card: gpui::Div) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(8.))
        .child(ui::overline(&caption).px(ui::sp(4.)))
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::Keychain;
    use crate::keychain::pretend::{ACCOUNT, Drawer, Line};

    fn made() -> (Handle, Line) {
        let line = Line::default();
        let k = Keychain::new(ACCOUNT, line.clone(), Drawer::default()).boxed();
        k.make("Laptop").unwrap();
        (k, line)
    }

    fn secrets(k: &Handle) -> Vec<Entry> {
        match k.state().unwrap() {
            State::Open(open) => open.contents.secrets,
            _ => panic!("it is open"),
        }
    }

    fn in_project(name: &str, project: &str) -> InProject {
        InProject {
            path: format!("/code/{project}").into(),
            project: project.to_string().into(),
            saved: Saved {
                id: format!("{project}-{name}"),
                name: name.into(),
                env: None,
                reference: None,
            },
        }
    }

    #[test]
    fn a_moved_secret_works_where_arakun_can_tell() {
        let (k, _) = made();
        assert_eq!(
            put(&k, "Stripe", "otter", "sk_test_made_up".into()).unwrap(),
            None
        );
        assert_eq!(
            put(&k, "Staging DB", "otter", "made up".into()).unwrap(),
            None
        );
        let all = secrets(&k);
        assert_eq!(all[0].hosts, ["api.stripe.com"]);
        assert_eq!(all[0].variable, "STRIPE_API_KEY");
        assert_eq!((&all[0].cloud, all[0].computers), (&Cloud::Every, true));
        assert!(all[1].hosts.is_empty() && all[1].variable.is_empty());
        assert!(all[1].cloud.is_none() && all[1].computers);
    }

    #[test]
    fn a_second_key_of_a_service_moves_for_the_computers_only() {
        let (k, _) = made();
        put(&k, "Stripe", "otter", "sk_test_one".into()).unwrap();
        put(&k, "Stripe live", "otter", "sk_live_two".into()).unwrap();
        let all = secrets(&k);
        assert_eq!(all[0].cloud, Cloud::Every);
        assert!(all[1].cloud.is_none() && all[1].computers);
        assert_eq!(all[1].hosts, ["api.stripe.com"]);
    }

    #[test]
    fn a_name_the_keychain_has_is_never_written_over() {
        let (k, _) = made();
        put(&k, "DB", "otter", "one".into()).unwrap();
        let new = put(&k, "db", "heron", "two".into()).unwrap();
        assert_eq!(new.as_deref(), Some("db (heron)"));
        let values = |k: &Handle| -> Vec<String> {
            let all = secrets(k);
            all.iter().map(|s| s.value.expose().to_string()).collect()
        };
        assert_eq!(values(&k), ["one", "two"]);

        // The same secret again is the one it has.
        assert_eq!(put(&k, "DB", "crane", "one".into()).unwrap(), None);
        // A name that has no room for the project, and one that is taken too.
        let long = "x".repeat(core::MAX_NAME);
        put(&k, &long, "otter", "three".into()).unwrap();
        for (name, project) in [(long.as_str(), "heron"), ("db", "heron")] {
            let e = put(&k, name, project, "four".into()).unwrap_err();
            assert!(matches!(e, Problem::Refused(Refused::NameTaken(_))));
            assert!(!ends_all(&e));
        }
        assert_eq!(values(&k), ["one", "two", "three"]);
    }

    #[test]
    fn what_a_keychain_does_not_take_stays_and_a_lost_connection_ends_the_rest() {
        let (k, line) = made();
        let e = put(&k, "Notes", "otter", "two\nlines".into()).unwrap_err();
        assert!(matches!(e, Problem::Refused(Refused::ValueNotOneLine)));
        assert!(!ends_all(&e));
        line.cut(true);
        assert!(ends_all(&put(&k, "DB", "otter", "one".into()).unwrap_err()));
        assert!(ends_all(&Problem::Refused(Refused::Full)));
        line.cut(false);
        assert!(secrets(&k).is_empty());
    }

    #[test]
    fn move_all_leaves_what_a_move_would_end() {
        let plain = in_project("Sentry", "otter");
        let (mut variable, mut manager) = (plain.clone(), plain.clone());
        variable.saved.env = Some("MAPS_KEY".into());
        manager.saved.reference = Some("op://Dev/maps/key".into());
        assert!(plain.moves_with_all());
        assert!(!variable.moves_with_all() && !manager.moves_with_all());
        assert_eq!(plain.hint(), "otter, on this computer");
        assert!(variable.hint().contains("MAPS_KEY"));
        assert!(manager.hint().contains("password manager"));
    }

    #[test]
    fn a_move_says_what_moved_and_which_stayed() {
        let outcome = Outcome {
            moved: 2,
            renamed: vec![("DB".into(), "DB (heron)".into())],
            stayed: vec![
                (in_project("A", "otter"), "No connection.".into()),
                (in_project("B", "heron"), "Too long.".into()),
                (in_project("C", "otter"), "No connection.".into()),
            ],
        };
        let said = outcome.say();
        let failed: Vec<bool> = said.iter().map(|(_, failed)| *failed).collect();
        assert_eq!(failed, [false, false, true, true]);
        assert_eq!(said[0].0, "Moved 2 secrets to your keychain.");
        assert!(said[1].0.contains("DB (heron)"));
        assert_eq!(
            said[2].0,
            "A (otter), C (otter) stayed where they were. No connection."
        );
        assert_eq!(said[3].0, "B (heron) stayed where it was. Too long.");
        assert!(Outcome::default().say().is_empty());
    }

    #[test]
    fn every_project_with_secrets_is_listed_with_its_own() {
        let of = |name: &str, secrets: &[&str]| KeyProject {
            path: format!("/code/{name}").into(),
            name: name.to_string().into(),
            secrets: (secrets.iter())
                .map(|s| in_project(s, name).saved)
                .collect(),
            keychain: false,
        };
        let projects = Projects {
            list: vec![
                of("otter", &["A", "B"]),
                of("empty", &[]),
                of("heron", &["A"]),
            ],
            ..Projects::default()
        };
        let all = projects.saved();
        let got: Vec<String> = (all.iter())
            .map(|s| format!("{} {}", s.project, s.saved.name))
            .collect();
        assert_eq!(got, ["otter A", "otter B", "heron A"]);
    }
}
