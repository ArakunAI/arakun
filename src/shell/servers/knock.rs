//! Waking a sleeping cloud environment when a task starts there. This app
//! connects to the account's servers with `wake=0`, so its connections wake
//! nothing and keep nothing awake. It asks for a wake (`POST
//! /cloud/machines/<label>/wake`) when the person types in the composer,
//! sends a prompt, starts a session, or opens a session or a terminal there.
//! A prompt or a start sent meanwhile is held and goes out once the server
//! is back; a refused wake puts it back in the composer with the service's
//! sentence.

use std::time::{Duration, Instant};

use super::*;
use crate::cloud::{self, CloudAct};

/// How long after a knock another is not asked for: the wake route is rate
/// limited, and a start takes seconds to a minute.
const KNOCK_AGAIN: Duration = Duration::from_secs(60);

/// A message for a waking server, sent once it is connected.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    server: String,
    msg: Value,
    /// For a start: who asked for it. It joins the starts that wait on an
    /// answer only once it goes out, so a drop while it waits loses nothing.
    by: Option<Asker>,
}

/// The knocks under way and the messages waiting on them.
#[derive(Default)]
pub(in crate::shell) struct Knocks {
    /// Labels knocked on, and when.
    at: HashMap<String, Instant>,
    held: Vec<Held>,
}

impl Knocks {
    /// Whether `label` may be knocked on at `now`, and notes it if so.
    fn knock(&mut self, label: &str, now: Instant) -> bool {
        let due = self
            .at
            .get(label)
            .is_none_or(|was| now.saturating_duration_since(*was) >= KNOCK_AGAIN);
        if due {
            self.at.insert(label.to_string(), now);
        }
        due
    }

    /// The wake of `label` was refused: the next task may knock at once.
    fn refused(&mut self, label: &str) {
        self.at.remove(label);
    }

    pub(super) fn hold(&mut self, server: &str, msg: Value, by: Option<Asker>) {
        self.held.push(Held {
            server: server.to_string(),
            msg,
            by,
        });
    }

    /// What waits on `server`, oldest first, taken out.
    fn release(&mut self, server: &str) -> Vec<Held> {
        self.held.extract_if(.., |h| h.server == server).collect()
    }

    /// Whether anything waits on `server`.
    fn holds(&self, server: &str) -> bool {
        self.held.iter().any(|h| h.server == server)
    }

    /// A phone left: a start it asked for is answered to nobody.
    pub(super) fn phone_left(&mut self, client: Option<ClientId>) {
        for h in &mut self.held {
            if matches!(h.by, Some(Asker::Phone(c)) if client.is_none_or(|left| left == c)) {
                h.by = Some(Asker::Gone);
            }
        }
    }
}

/// The label of a server of the account that is one of its cloud
/// environments, when it is not connected now. A refused connection is left
/// out: a wake does not bring that one back.
fn sleeping_label<'a>(
    saved: &'a Saved,
    reach: Option<&Reach>,
    cloud_labels: &[String],
) -> Option<&'a str> {
    let servers::Way::Account { label } = &saved.way else {
        return None;
    };
    let away = matches!(reach, Some(Reach::Away(_) | Reach::Connecting));
    (away && cloud_labels.iter().any(|l| l == label)).then_some(label.as_str())
}

impl Shell {
    /// The label of `server` when it is a cloud environment of the account
    /// that is not connected now.
    pub(super) fn servers_sleeping(&self, server: &str) -> Option<String> {
        let link = self.servers.as_ref()?;
        let saved = link.saved.iter().find(|s| s.id == server)?;
        let reach = link.conns.get(server).map(|c| &c.reach);
        sleeping_label(saved, reach, &self.servers_cloud_labels()).map(String::from)
    }

    /// Asks for a wake of `server` when it is a sleeping cloud environment.
    /// Whether it is one: what is meant for it can wait.
    pub(in crate::shell) fn servers_knock(&mut self, server: &str, cx: &mut Context<Self>) -> bool {
        let Some(label) = self.servers_sleeping(server) else {
            return false;
        };
        let Some((base, token)) = self.teams.read(cx).session() else {
            return false;
        };
        let Some(link) = &mut self.servers else {
            return false;
        };
        if !link.knocks.knock(&label, Instant::now()) {
            return true;
        }
        let server = server.to_string();
        cx.spawn(async move |this, cx| {
            let done = if crate::arakun_teams::fixture().is_some() {
                Ok(())
            } else {
                let label = label.clone();
                cx.background_spawn(async move {
                    cloud::cloud_machine_act(&base, &token, &label, CloudAct::Wake)
                })
                .await
            };
            let _ = this.update(cx, |this, cx| {
                this.servers_knocked(&server, &label, done, cx)
            });
        })
        .detach();
        true
    }

    /// Asks for a wake of the server of the environment at `env_path`, as
    /// the person types there or opens something of it.
    pub(in crate::shell) fn servers_knock_env(&mut self, env_path: &Path, cx: &mut Context<Self>) {
        if let Some(server) = self
            .find_env(env_path)
            .and_then(|e| e.remote.as_ref())
            .map(|r| r.server.clone())
        {
            self.servers_knock(&server, cx);
        }
    }

    /// The wake call came back. One that went through leaves what is held
    /// to the connection, which sends it once the server is back. One the
    /// service refused puts it back, with its sentence.
    fn servers_knocked(
        &mut self,
        server: &str,
        label: &str,
        done: Result<(), cloud::Error>,
        cx: &mut Context<Self>,
    ) {
        let why = match done {
            Ok(()) => return,
            // It may still be starting: the connection says when it is back.
            Err(cloud::Error::Unreachable(_)) => return,
            Err(cloud::Error::SignedOut) => {
                self.teams.update(cx, |t, cx| t.session_ended(cx));
                cloud::Error::SignedOut.to_string()
            }
            Err(e) => e.to_string(),
        };
        let Some(link) = &mut self.servers else {
            return;
        };
        link.knocks.refused(label);
        self.servers_give_back(server, &why, cx);
    }

    /// Holds `msg` for `server` when it is a sleeping cloud environment,
    /// and knocks. Whether it was held.
    pub(in crate::shell) fn servers_hold(
        &mut self,
        server: &str,
        msg: &Value,
        by: Option<Asker>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.servers_knock(server, cx) {
            return false;
        }
        let Some(link) = &mut self.servers else {
            return false;
        };
        link.knocks.hold(server, msg.clone(), by);
        true
    }

    /// Sends what waited on `server`, which is connected again. A start
    /// joins the starts that wait on an answer as it goes.
    pub(super) fn servers_send_held(link: &mut ServersLink, server: &str) {
        let held = link.knocks.release(server);
        let Some(conn) = link.conns.get(server) else {
            link.knocks.held.extend(held);
            return;
        };
        for h in held {
            if let (Some(by), Some(reference)) = (h.by, h.msg["ref"].as_u64()) {
                link.starts.held_sent(server, by, reference);
            }
            conn.client.send(&h.msg);
        }
    }

    /// What waited on `server` will not go: each prompt goes back where it
    /// was written, or the phone that sent it hears why.
    pub(super) fn servers_give_back(&mut self, server: &str, why: &str, cx: &mut Context<Self>) {
        let Some(link) = &mut self.servers else {
            return;
        };
        if !link.knocks.holds(server) {
            return;
        }
        for h in link.knocks.release(server) {
            match h.by {
                Some(Asker::Phone(client)) => self.phone_send(client, wire::error(why)),
                Some(Asker::Gone) => {}
                _ => self.servers_not_sent(server, &h.msg, Some(why), cx),
            }
        }
    }

    /// What `server`'s machine is called, for a notice.
    pub(in crate::shell) fn server_machine(&self, server: &str) -> String {
        self.servers
            .as_ref()
            .and_then(|l| l.saved.iter().find(|s| s.id == server))
            .map(Self::server_name)
            .unwrap_or_default()
    }

    /// Whether a task waits on `server` to wake.
    pub(in crate::shell) fn servers_waking(&self, server: &str) -> bool {
        self.servers
            .as_ref()
            .is_some_and(|l| l.knocks.holds(server))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved(way: servers::Way) -> Saved {
        Saved {
            id: "s1".into(),
            name: "c".into(),
            origin: "https://app.arakun.dev".into(),
            way,
            device: String::new(),
            key: String::new(),
            token: Default::default(),
            removed: false,
            sign_ins: false,
            holds_sign_ins: false,
        }
    }

    fn account(label: &str) -> servers::Way {
        servers::Way::Account {
            label: label.into(),
        }
    }

    #[test]
    fn only_a_cloud_environment_of_the_account_that_is_not_connected_is_knocked_on() {
        let cloud = vec!["aaaa".to_string()];
        let away = Reach::Away("away".into());
        let s = saved(account("aaaa"));
        assert_eq!(sleeping_label(&s, Some(&away), &cloud), Some("aaaa"));
        assert_eq!(
            sleeping_label(&s, Some(&Reach::Connecting), &cloud),
            Some("aaaa")
        );
        assert_eq!(sleeping_label(&s, Some(&Reach::Connected), &cloud), None);
        // Refused: a wake would not bring the connection back.
        let refused = Reach::Refused("signed out".into());
        assert_eq!(sleeping_label(&s, Some(&refused), &cloud), None);
        assert_eq!(sleeping_label(&s, None, &cloud), None);
        // A server of the account on a computer of its own does not sleep.
        assert_eq!(
            sleeping_label(&saved(account("bbbb")), Some(&away), &cloud),
            None
        );
    }

    #[test]
    fn a_label_is_knocked_on_once_a_minute_unless_its_wake_was_refused() {
        let mut k = Knocks::default();
        let t0 = Instant::now();
        assert!(k.knock("aaaa", t0));
        assert!(!k.knock("aaaa", t0 + Duration::from_secs(30)));
        assert!(k.knock("bbbb", t0 + Duration::from_secs(30)));
        assert!(k.knock("aaaa", t0 + KNOCK_AGAIN));
        k.refused("aaaa");
        assert!(k.knock("aaaa", t0 + KNOCK_AGAIN));
    }

    #[test]
    fn what_is_held_goes_to_its_own_server_in_the_order_it_came() {
        let mut k = Knocks::default();
        k.hold("s1", json!({ "n": 1 }), None);
        k.hold("s2", json!({ "n": 2 }), None);
        k.hold("s1", json!({ "n": 3 }), Some(Asker::Phone(7)));
        assert!(k.holds("s1"));
        k.phone_left(Some(7));
        let out = k.release("s1");
        let ns: Vec<_> = out.iter().map(|h| h.msg["n"].as_u64()).collect();
        assert_eq!(ns, [Some(1), Some(3)]);
        assert_eq!(out[1].by, Some(Asker::Gone));
        assert!(!k.holds("s1"));
        assert!(k.holds("s2"));
    }
}
