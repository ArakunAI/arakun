//! What the app and a paired server say to each other about the automations
//! the server runs itself.
//!
//! App → server: `automation_sync` asks for all of them now and on every
//! change; `automation_call` asks for one thing to be done, with a `ref`.
//! Server → app:
//! - `automation_sync`: the list, and the runs this app does not have yet
//!   (the first one has all). The app keeps them, so a server that is away
//!   still shows how its automations went.
//! - `automation_answer`: what became of a call, by its `ref`.
//! - `automation_news`: a notice for the person.
//!
//! A server from before these messages answers with an error that names the
//! message. One that knows them, but not a call or a kind of trigger added
//! later, answers `unknown`. Either way the app says the server needs an
//! update. What a message leaves out that a newer side added has a default.

use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Automation, Cause, Engine, Entry, Run};

/// The form of the messages, for a later app that has to tell them apart.
pub const VERSION: u32 = 1;
/// The runs the app keeps of one automation, as many as the server does.
const RUNS_KEPT: usize = 50;
/// The bits of an id that are the server's own.
const OWN: u32 = 40;

/// The id the app gives automation or run `id` of its server `slot`, so it is
/// never taken for one of this computer or of another server. It stays below
/// 2^53, which is as far as JSON readers count.
pub fn id_here(slot: usize, id: u64) -> Option<u64> {
    let slot = u64::try_from(slot).ok()?.checked_add(1)?;
    (id >> OWN == 0 && slot >> 12 == 0).then_some(slot << OWN | id)
}

/// The server's slot and its own id, for one [`id_here`] made.
pub fn id_there(id: u64) -> Option<(usize, u64)> {
    let slot = usize::try_from(id >> OWN).ok()?.checked_sub(1)?;
    Some((slot, own_id(id)))
}

/// An id as the computer that has the automation counts it.
pub fn own_id(id: u64) -> u64 {
    id & ((1 << OWN) - 1)
}

/// One thing the app asks a server to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Call {
    /// Answered with its `id` there. Folders in it are the server's.
    Add {
        automation: Box<Automation>,
    },
    /// Replaces the one with its id.
    Change {
        automation: Box<Automation>,
    },
    Remove {
        id: u64,
    },
    SetOn {
        id: u64,
        on: bool,
    },
    /// Runs it now. Answered with the `run`.
    Run {
        id: u64,
        /// The pull request, for a trigger that names none.
        #[serde(default)]
        pull: Option<u64>,
        /// It was `arakun automation run`, by this session if any.
        #[serde(default)]
        command: Option<Asker>,
    },
    /// Stops run `run`, and the agent or the command at work in it.
    Stop {
        run: u64,
    },
}

/// Who typed `arakun automation run`; no session is a terminal of the
/// person's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asker {
    pub session: Option<String>,
}

impl Asker {
    /// Who a run with `cause` is for; None when it is no command's.
    pub fn of(cause: &Cause) -> Option<Self> {
        match cause {
            Cause::Command { session } => Some(Self {
                session: session.clone(),
            }),
            _ => None,
        }
    }

    /// The cause of the run a call asks for; a call without one is Run now.
    pub fn cause(asker: Option<Self>) -> Cause {
        asker.map_or(Cause::ByHand, |by| Cause::Command {
            session: by.session,
        })
    }
}

/// What a call gave: the automation's id, or the run's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Done {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
}

/// Why a call did nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// There is no such automation, or run.
    Gone,
    /// The server is older than what was asked.
    TooOld,
    /// In words for the person.
    Says(String),
}

/// The message that asks for `call`.
pub fn ask(reference: u64, call: &Call) -> Value {
    json!({ "type": "automation_call", "ref": reference, "call": call })
}

/// The answer to call `reference`.
pub fn answer(reference: u64, done: Result<Done, Refused>) -> String {
    let mut v = json!({ "type": "automation_answer", "ref": reference });
    match done {
        Ok(done) => v["done"] = json!(done),
        Err(Refused::Gone) => v["gone"] = true.into(),
        Err(Refused::TooOld) => v["unknown"] = true.into(),
        Err(Refused::Says(why)) => v["error"] = why.into(),
    }
    v.to_string()
}

/// The `ref` of an `automation_answer`, and what became of the call.
pub fn read_answer(msg: &Value) -> Option<(u64, Result<Done, Refused>)> {
    let reference = msg["ref"].as_u64()?;
    let done = if msg["gone"] == true {
        Err(Refused::Gone)
    } else if msg["unknown"] == true {
        Err(Refused::TooOld)
    } else if let Some(why) = msg["error"].as_str() {
        Err(Refused::Says(why.into()))
    } else {
        Ok(serde_json::from_value(msg["done"].clone()).unwrap_or_default())
    };
    Some((reference, done))
}

/// A notice about automation `id`, as the app shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub id: u64,
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// What a notice step says.
    Said,
    Done,
    Failed,
    TurnedOff,
}

impl Notice {
    pub fn message(&self) -> String {
        json!({ "type": "automation_news", "notice": self }).to_string()
    }

    pub fn read(msg: &Value) -> Option<Self> {
        serde_json::from_value(msg["notice"].clone()).ok()
    }
}

/// The server's side: which runs an app got, so a change sends only the runs
/// it does not have.
#[derive(Clone, Debug, Default)]
pub struct Sent {
    runs: HashMap<u64, u64>,
    /// It has the first, whole message.
    began: bool,
}

impl Sent {
    /// The message that brings an app up to date. `no_github`: the server
    /// can't read GitHub.
    pub fn next(&mut self, engine: &Engine, no_github: bool) -> String {
        let list: Vec<Value> = engine
            .store()
            .iter()
            .filter_map(|e| {
                let mut v = serde_json::to_value(e).ok()?;
                // Worked out there: a schedule follows the server's clock.
                v["next"] = json!(e.next());
                Some(v)
            })
            .collect();
        let whole = !std::mem::replace(&mut self.began, true);
        let mut have = HashMap::new();
        let mut runs = Vec::new();
        for run in engine.runs().iter() {
            let Ok(value) = serde_json::to_value(run) else {
                continue;
            };
            let mut hasher = std::hash::DefaultHasher::new();
            value.to_string().hash(&mut hasher);
            let hash = hasher.finish();
            if self.runs.get(&run.id) != Some(&hash) {
                runs.push(value);
            }
            have.insert(run.id, hash);
        }
        self.runs = have;
        json!({
            "type": "automation_sync",
            "version": VERSION,
            "whole": whole,
            "list": list,
            "runs": runs,
            "no_github": no_github,
            "unsaved": engine.unsaved(),
        })
        .to_string()
    }
}

/// The app's side: a server's automations as it last told them. Folders in
/// them are the server's, and so are the ids.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub list: Vec<Listed>,
    /// Oldest first.
    pub runs: Vec<Run>,
    pub no_github: bool,
    /// The server could not save them: it runs none until it can.
    pub unsaved: bool,
    /// When this was last known to be so, in unix seconds by the app's clock.
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    #[serde(flatten)]
    pub entry: Entry,
    /// When it runs next, by the server's clock.
    #[serde(default)]
    pub next: Option<u64>,
    /// When the app last knew this right, while it can't reach the server.
    #[serde(skip)]
    pub stale: Option<u64>,
    /// What a person types for its server when another one shares its name:
    /// the id the app gave it.
    #[serde(skip)]
    pub typed: Option<String>,
}

impl Known {
    /// Takes an `automation_sync`. What a newer server sends that this app
    /// can't read is left out.
    pub fn take(&mut self, msg: &Value) {
        fn each<T: serde::de::DeserializeOwned>(list: &Value) -> Vec<T> {
            let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
            list.iter().filter_map(|v| T::deserialize(v).ok()).collect()
        }
        if msg["whole"] == true {
            self.runs.clear();
        }
        self.list = each(&msg["list"]);
        self.no_github = msg["no_github"] == true;
        self.unsaved = msg["unsaved"] == true;
        for run in each::<Run>(&msg["runs"]) {
            match self.runs.binary_search_by_key(&run.id, |r| r.id) {
                Ok(at) => self.runs[at] = run,
                Err(at) => self.runs.insert(at, run),
            }
        }
        let mut newer: HashMap<u64, usize> = HashMap::new();
        for l in &self.list {
            newer.insert(l.entry.automation.id, 0);
        }
        let newest_first = std::mem::take(&mut self.runs).into_iter().rev();
        self.runs = newest_first
            .filter(|r| {
                newer.get_mut(&r.automation).is_some_and(|n| {
                    *n += 1;
                    *n <= RUNS_KEPT || r.ended.is_none()
                })
            })
            .collect();
        self.runs.reverse();
    }

    /// The runs of `automation`, newest first.
    pub fn of(&self, automation: u64) -> impl Iterator<Item = &Run> {
        let runs = self.runs.iter().rev();
        runs.filter(move |r| r.automation == automation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{Cause, RunState, Runs, Step, Store, Trigger};
    use crate::schedule::Schedule;
    use crate::stored::tests::scratch;

    const T0: u64 = 1_800_000_000;

    fn engine(name: &str) -> Engine {
        let dir = scratch(name);
        let runs = Runs::load_from(dir.join("automation-runs.json"));
        Engine::new(Store::load_from(dir.join("automations.json"), &runs), runs)
    }

    fn brief() -> Automation {
        Automation {
            name: "Brief".into(),
            trigger: Trigger::Schedule(Schedule::Hours { count: 1 }),
            steps: vec![Step::Notify { text: "Up".into() }],
            ..Default::default()
        }
    }

    fn read(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    /// A host whose notices work.
    struct Desk;

    impl crate::automation::Runner for Desk {
        fn start_agent(
            &mut self,
            _: &crate::automation::Job,
            _: &str,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<crate::automation::Started, String> {
            Err("no".into())
        }
        fn run_command(
            &mut self,
            _: &crate::automation::Job,
            _: &str,
            _: &[(&'static str, String)],
        ) -> Result<crate::automation::Started, String> {
            Err("no".into())
        }
        fn show_notice(
            &mut self,
            _: &crate::automation::Job,
            _: &str,
        ) -> Result<crate::automation::Started, String> {
            Ok(crate::automation::Started::Done)
        }
        fn merge(
            &mut self,
            _: &crate::automation::Job,
            _: &str,
        ) -> Result<crate::automation::Started, String> {
            Err("no".into())
        }
    }

    impl crate::automation::Host for Desk {
        fn folder(
            &mut self,
            _: &Run,
            _: &Automation,
            _: Option<&crate::automation::Event>,
        ) -> Result<crate::automation::Folder, crate::automation::NoFolder> {
            Ok(crate::automation::Folder::None)
        }
        fn nearly_used(&self, _: &Automation) -> bool {
            false
        }
        fn at_once(&self) -> usize {
            3
        }
        fn now(&self) -> u64 {
            T0
        }
    }

    #[test]
    fn an_app_hears_everything_once_and_then_what_changed() {
        let mut engine = engine("remote-sync");
        let id = engine.add(brief(), T0).unwrap();
        engine
            .run_now(
                id,
                Cause::ByHand,
                None,
                &crate::automation::Facts::default(),
                &mut Desk,
            )
            .unwrap();
        let (mut sent, mut known) = (Sent::default(), Known::default());
        let first = read(&sent.next(&engine, true));
        assert_eq!(
            (first["whole"].as_bool(), first["version"].as_u64()),
            (Some(true), Some(1))
        );
        known.take(&first);
        assert_eq!(known.list[0].entry, *engine.store().get(id).unwrap());
        assert!(known.list[0].next.is_some_and(|at| at > T0));
        assert_eq!(known.of(id).count(), 1);
        assert!(known.no_github);

        engine
            .run_now(
                id,
                Cause::ByHand,
                None,
                &crate::automation::Facts::default(),
                &mut Desk,
            )
            .unwrap();
        let second = read(&sent.next(&engine, false));
        assert_eq!(second["runs"].as_array().unwrap().len(), 1);
        known.take(&second);
        let have: Vec<&Run> = known.of(id).collect();
        assert_eq!(have, engine.runs().of(id).collect::<Vec<_>>());
        assert_eq!(have[0].state, RunState::Done);

        // Its runs go with it.
        engine.remove(id);
        known.take(&read(&sent.next(&engine, false)));
        assert_eq!(known, Known::default());
    }

    #[test]
    fn what_an_app_can_not_read_yet_is_left_out() {
        let mut known = Known::default();
        known.take(&json!({
            "whole": true,
            "list": [
                {"id": 1, "name": "New kind", "trigger": {"type": "full_moon"}},
                {"id": 2, "name": "Old kind"},
            ],
        }));
        assert_eq!(known.list.len(), 1);
        assert_eq!(known.list[0].entry.automation.name, "Old kind");
    }

    #[test]
    fn a_call_and_its_answer_read_back() {
        let call = Call::Run {
            id: 7,
            pull: Some(64),
            command: Some(Asker {
                session: Some("1a2b".into()),
            }),
        };
        let msg = ask(3, &call);
        assert_eq!(
            serde_json::from_value::<Call>(msg["call"].clone()).unwrap(),
            call
        );
        // One a server does not know is told apart by its `ref`.
        assert!(serde_json::from_value::<Call>(json!({"op": "paint"})).is_err());
        let ok = Ok(Done {
            run: Some(31),
            ..Default::default()
        });
        for done in [
            ok,
            Err(Refused::Gone),
            Err(Refused::TooOld),
            Err(Refused::Says("No room".into())),
        ] {
            let msg = read(&answer(3, done.clone()));
            assert_eq!(read_answer(&msg), Some((3, done)));
        }
        let notice = Notice {
            id: 7,
            kind: NoticeKind::Failed,
            title: "Tests".into(),
            body: "Stopped at step 1: exit code 1".into(),
        };
        assert_eq!(Notice::read(&read(&notice.message())), Some(notice));
    }

    #[test]
    fn a_server_knows_an_agents_run_from_a_persons() {
        let command = |session: Option<&str>| Cause::Command {
            session: session.map(Into::into),
        };
        for (cause, person) in [
            (Cause::ByHand, true),
            (command(None), true),
            (command(Some("1a2b")), false),
        ] {
            let call = Call::Run {
                id: 7,
                pull: Some(64),
                command: Asker::of(&cause),
            };
            let sent = ask(3, &call)["call"].take();
            let Ok(Call::Run { command, .. }) = serde_json::from_value(sent) else {
                panic!("{cause:?} did not arrive");
            };
            let there = Asker::cause(command);
            assert_eq!((there.by_a_person(), there), (person, cause));
        }
    }

    #[test]
    fn an_id_tells_whose_it_is() {
        assert_eq!(id_there(7), None, "this computer's own");
        let (first, second) = (id_here(0, 7).unwrap(), id_here(1, 7).unwrap());
        assert_ne!(first, second);
        assert_eq!(id_there(first), Some((0, 7)));
        assert_eq!(id_there(second), Some((1, 7)));
        assert_eq!((own_id(second), own_id(7)), (7, 7));
        // One that does not fit would be taken for another's.
        assert_eq!(id_here(0, 1 << 40), None);
        assert!(id_here(4094, (1 << 40) - 1).unwrap() < 1 << 53);
        assert_eq!(id_here(4095, 1), None);
    }
}
