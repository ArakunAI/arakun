//! The account's cloud environments in the Computers tab: `arakun-server` in
//! a container Arakun runs, which keeps working with the computer off. They
//! run on CPU Arakun pays for, so an account asks for access first and the
//! operator grants it by hand. With access, the tab lists them by name, makes
//! another while the plan has room (3 on the free plan), wakes, stops and
//! removes each, and says how many hours they have left this month together
//! and why one stopped. Once one runs, it is in the list as one of the
//! account's servers, and is reached like any other.

use super::*;
use crate::cloud::{self, CloudAct};
use crate::servers_view::{CloudRow, CloudState};
use std::time::Duration;

/// How soon to ask again while a new environment starts.
const STARTING_POLL: Duration = Duration::from_secs(10);

/// The cloud environments, as last asked.
#[derive(Default)]
pub(in crate::shell) struct Cloud {
    /// The service and session it was asked with; an answer for another one
    /// is dropped.
    asked: Option<(String, String)>,
    row: CloudRow,
    _task: Option<Task<()>>,
    _poll: Option<Task<()>>,
}

/// Whether a new environment is still on its first start, which the
/// service does in the background.
fn starting(state: &CloudState) -> bool {
    matches!(state, CloudState::Ready { machines, .. }
        if machines.iter().any(|m| !m.running && !m.snapshot && !m.disk_gone && m.stopped.is_none()))
}

/// The relay labels of the account's cloud environments, once known.
fn labels(state: &CloudState) -> Vec<String> {
    match state {
        CloudState::Ready { machines, .. } => machines.iter().map(|m| m.label.clone()).collect(),
        _ => Vec::new(),
    }
}

/// What the account says now: where its request stands, or, with access,
/// its environments and this month's hours. Hidden where the service has
/// none set up.
fn read(base: &str, token: &str) -> Result<CloudState, cloud::Error> {
    // The fixture's session is made up: the service would answer 401.
    if crate::arakun_teams::fixture().is_some() {
        return Ok(fixture());
    }
    let access = cloud::cloud_access(base, token)?;
    // Granted without GitHub (unlinked since, or granted by hand): the
    // environment won't start, so the tab offers the link instead.
    if access.status != "granted" || !access.github {
        return Ok(CloudState::Ask(access));
    }
    let Some(list) = cloud::cloud_machines(base, token)? else {
        return Ok(CloudState::Hidden);
    };
    // The hours are a line under it; the environment shows without them.
    let usage = cloud::cloud_usage(base, token).ok();
    Ok(CloudState::Ready {
        machines: list,
        usage,
    })
}

/// Made-up environments for the test fixture: one stopped at the task cap
/// and one awake, of the free plan's three.
fn fixture() -> CloudState {
    CloudState::Ready {
        machines: vec![
            fixture_machine(Some(120), true),
            cloud::CloudMachine {
                label: "cloudcloudcloud3".into(),
                name: "Cloud 2".into(),
                running: true,
                stopped: None,
                ..fixture_machine(Some(240), false)
            },
        ],
        usage: Some(cloud::CloudUsage {
            allowance_ms: 20 * 3_600_000,
            left_ms: 13 * 3_600_000 + 1_800_000,
            task_cap_ms: 2 * 3_600_000,
            max_machines: Some(3),
            stopped: None,
            message: None,
        }),
    }
}

/// The fixture's environment with a run limit, as the service answers it.
fn fixture_machine(minutes: Option<u32>, plan: bool) -> cloud::CloudMachine {
    cloud::CloudMachine {
        label: "cloudcloudcloud2".into(),
        name: "Cloud".into(),
        running: false,
        snapshot: true,
        disk_gone: false,
        stopped: Some("task_cap".into()),
        run_limit_minutes: Some(minutes),
        run_limit_default: plan,
    }
}

/// What the fixture answers to a new run limit: the environment asked about
/// with the limit chosen, or the first one's when it is not shown.
fn fixture_answer(shown: Option<cloud::CloudMachine>, minutes: Option<u32>) -> cloud::CloudMachine {
    cloud::CloudMachine {
        run_limit_minutes: Some(minutes),
        run_limit_default: false,
        ..shown.unwrap_or_else(|| fixture_machine(minutes, false))
    }
}

/// Puts the environment the service answered in place of the one with its
/// label, keeping the others and the hours: it has its new run limit.
fn answered(state: &mut CloudState, answer: cloud::CloudMachine) {
    if let CloudState::Ready { machines, .. } = state
        && let Some(m) = machines.iter_mut().find(|m| m.label == answer.label)
    {
        *m = answer;
    }
}

impl Shell {
    pub(in crate::shell) fn servers_cloud_row(&self) -> CloudRow {
        self.servers
            .as_ref()
            .map(|l| l.cloud.row.clone())
            .unwrap_or_default()
    }

    /// The labels of the account's cloud environments, once they are known.
    pub(in crate::shell) fn servers_cloud_labels(&self) -> Vec<String> {
        self.servers
            .as_ref()
            .map(|l| labels(&l.cloud.row.state))
            .unwrap_or_default()
    }

    /// Asks the account about its cloud environments, when signed in.
    pub(in crate::shell) fn servers_ask_cloud(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.teams.read(cx).session();
        let Some(link) = &mut self.servers else {
            return;
        };
        let cloud = &mut link.cloud;
        if cloud.asked != session {
            cloud.row = CloudRow::default();
        }
        cloud.asked = session.clone();
        cloud._poll = None;
        let Some((base, token)) = session else {
            cloud._task = None;
            return;
        };
        let asked = (base.clone(), token.clone());
        cloud._task = Some(cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn(async move { read(&base, &token) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.servers_cloud_read(asked, read, window, cx)
            });
        }));
    }

    fn servers_cloud_read(
        &mut self,
        asked: (String, String),
        read: Result<CloudState, cloud::Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let cloud = &mut link.cloud;
        if cloud.asked.as_ref() != Some(&asked) {
            return;
        }
        cloud._task = None;
        match read {
            Ok(state) => {
                cloud.row.state = state;
                cloud.row.error = None;
            }
            Err(cloud::Error::SignedOut) => {
                self.teams.update(cx, |t, cx| t.session_ended(cx));
                return;
            }
            // What was shown stays, under the reason it could not be asked.
            Err(e) => cloud.row.error = Some(e.to_string()),
        }
        if starting(&cloud.row.state) {
            cloud._poll = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(STARTING_POLL).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.servers_ask_cloud(window, cx);
                    // It joins the list of servers once it runs.
                    this.servers_list_machines(window, cx);
                });
            }));
        }
        self.sync_servers_view(cx);
    }

    /// Asks for access, makes an environment, or wakes, stops or removes
    /// one, then asks the account again.
    pub(in crate::shell) fn servers_cloud_event(
        &mut self,
        ev: &ServersEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((base, token)) = self.teams.read(cx).session() else {
            return;
        };
        let Some(link) = &mut self.servers else {
            return;
        };
        if link.cloud.row.busy {
            return;
        }
        if let ServersEvent::CloudRunLimit { label, minutes } = ev {
            self.servers_cloud_run_limit(base, token, label.clone(), *minutes, window, cx);
            return;
        }
        // Whether the list of servers changes with it.
        let listed = matches!(
            ev,
            ServersEvent::CloudMake
                | ServersEvent::Cloud {
                    act: CloudAct::Remove,
                    ..
                }
        );
        let call: Box<dyn FnOnce() -> Result<(), cloud::Error> + Send> = match ev {
            ServersEvent::CloudAsk(reason) => {
                let reason = reason.clone();
                // The version of the terms the card linked to, as the service named it.
                let terms = match &link.cloud.row.state {
                    CloudState::Ask(access) => access.terms.clone(),
                    _ => None,
                };
                Box::new(move || {
                    cloud::ask_cloud_access(&base, &token, &reason, terms.as_deref()).map(|_| ())
                })
            }
            ServersEvent::CloudMake => {
                Box::new(move || cloud::make_cloud_machine(&base, &token).map(|_| ()))
            }
            ServersEvent::Cloud { label, act } => {
                let (label, act) = (label.clone(), *act);
                Box::new(move || cloud::cloud_machine_act(&base, &token, &label, act))
            }
            _ => return,
        };
        link.cloud.row.busy = true;
        link.cloud.row.error = None;
        self.sync_servers_view(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = if crate::arakun_teams::fixture().is_some() {
                Ok(())
            } else {
                cx.background_spawn(async move { call() }).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(link) = &mut this.servers {
                    link.cloud.row.busy = false;
                    match done {
                        Err(cloud::Error::SignedOut) => {
                            this.teams.update(cx, |t, cx| t.session_ended(cx));
                            return;
                        }
                        Err(e) => link.cloud.row.error = Some(e.to_string()),
                        Ok(()) => {}
                    }
                }
                this.servers_ask_cloud(window, cx);
                if listed {
                    this.servers_list_machines(window, cx);
                }
                this.sync_servers_view(cx);
            });
        })
        .detach();
    }

    /// Chooses how long one task may run, and shows the environment the
    /// service answers. Nothing else changes, so the account is not asked
    /// again.
    fn servers_cloud_run_limit(
        &mut self,
        base: String,
        token: String,
        label: String,
        minutes: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.servers else {
            return;
        };
        link.cloud.row.busy = true;
        link.cloud.row.error = None;
        let asked = link.cloud.asked.clone();
        // The fixture answers with the environment asked about, as the service does.
        let shown = match &link.cloud.row.state {
            CloudState::Ready { machines, .. } => {
                machines.iter().find(|m| m.label == label).cloned()
            }
            _ => None,
        };
        self.sync_servers_view(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = if crate::arakun_teams::fixture().is_some() {
                Ok(fixture_answer(shown, minutes))
            } else {
                cx.background_spawn(async move {
                    cloud::set_cloud_run_limit(&base, &token, &label, minutes)
                })
                .await
            };
            let _ = this.update_in(cx, |this, _, cx| {
                let Some(link) = &mut this.servers else {
                    return;
                };
                // Signed in again as someone else meanwhile: not their card.
                if link.cloud.asked != asked {
                    return;
                }
                link.cloud.row.busy = false;
                match done {
                    Ok(machine) => answered(&mut link.cloud.row.state, machine),
                    Err(cloud::Error::SignedOut) => {
                        this.teams.update(cx, |t, cx| t.session_ended(cx));
                        return;
                    }
                    Err(e) => link.cloud.row.error = Some(e.to_string()),
                }
                this.sync_servers_view(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(
        label: &str,
        running: bool,
        snapshot: bool,
        stopped: Option<&str>,
    ) -> cloud::CloudMachine {
        cloud::CloudMachine {
            label: label.into(),
            name: "Cloud".into(),
            running,
            snapshot,
            disk_gone: false,
            stopped: stopped.map(str::to_string),
            run_limit_minutes: Some(Some(120)),
            run_limit_default: true,
        }
    }

    fn ready(machines: Vec<cloud::CloudMachine>) -> CloudState {
        CloudState::Ready {
            machines,
            usage: None,
        }
    }

    fn machine(running: bool, snapshot: bool, stopped: Option<&str>) -> CloudState {
        ready(vec![env("abcdefghijklmnop", running, snapshot, stopped)])
    }

    #[test]
    fn a_run_limit_answer_replaces_its_environment_in_the_list() {
        let mut state = ready(vec![
            env("aaaaaaaaaaaaaaaa", false, true, None),
            env("abcdefghijklmnop", false, true, Some("task_cap")),
        ]);
        let answer = cloud::CloudMachine {
            label: "abcdefghijklmnop".into(),
            ..fixture_machine(None, false)
        };
        answered(&mut state, answer);
        let CloudState::Ready { machines, .. } = &state else {
            panic!("{state:?}");
        };
        assert_eq!(machines[1].run_limit_minutes, Some(None));
        assert!(!machines[1].run_limit_default);
        // The other one keeps its own.
        assert_eq!(machines[0], env("aaaaaaaaaaaaaaaa", false, true, None));

        // An answer for an environment not in the list changes nothing.
        let mut other = machine(false, true, None);
        answered(&mut other, fixture_machine(Some(60), false));
        assert_eq!(other, machine(false, true, None));
        let mut empty = ready(Vec::new());
        answered(&mut empty, fixture_machine(Some(60), false));
        assert_eq!(empty, ready(Vec::new()));
    }

    #[test]
    fn only_a_first_start_is_asked_about_again_soon() {
        assert!(starting(&machine(false, false, None)));
        assert!(!starting(&machine(true, false, None)));
        assert!(!starting(&machine(false, true, None)));
        assert!(!starting(&machine(false, false, Some("held"))));
        // Its disk was removed after 30 days: it sleeps until a wake.
        assert!(!starting(&ready(vec![cloud::CloudMachine {
            disk_gone: true,
            ..env("abcdefghijklmnop", false, false, None)
        }])));
        assert!(!starting(&CloudState::Hidden));
        assert!(!starting(&ready(Vec::new())));
        // Any one of several on its first start.
        assert!(starting(&ready(vec![
            env("aaaaaaaaaaaaaaaa", true, true, None),
            env("abcdefghijklmnop", false, false, None),
        ])));
    }

    #[test]
    fn the_fixture_answers_a_run_limit_for_the_environment_asked_about() {
        let second = env("cloudcloudcloud3", true, true, None);
        let answer = fixture_answer(Some(second.clone()), Some(60));
        assert_eq!(answer.label, "cloudcloudcloud3");
        assert_eq!(answer.run_limit_minutes, Some(Some(60)));
        assert!(!answer.run_limit_default);
        assert!(answer.running);
        assert_eq!(fixture_answer(None, None).label, "cloudcloudcloud2");
    }

    #[test]
    fn every_environment_of_the_account_is_marked_in_the_list_of_servers() {
        let state = ready(vec![
            env("aaaaaaaaaaaaaaaa", true, true, None),
            env("abcdefghijklmnop", false, false, None),
        ]);
        assert_eq!(labels(&state), ["aaaaaaaaaaaaaaaa", "abcdefghijklmnop"]);
        assert!(labels(&CloudState::Hidden).is_empty());
    }
}
