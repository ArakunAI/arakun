//! Signing in to an agent from the ACP registry (ADR 0009). Arakun has no
//! sign-in command for these agents, so it asks each one: the `authMethods`
//! of its `initialize` answer. A method of the default `agent` type signs in
//! through ACP `authenticate`; a `terminal` method runs the agent's own
//! program in a terminal, in the agent's private home; a legacy `env_var`
//! method takes a key, which Arakun keeps in the secret store and sets only
//! in that agent's environment.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::AgentKind;
use super::rpc::{Connection, RpcError};
use crate::connection::Status;

/// Variables to set, by name.
pub type Env = Vec<(String, String)>;

/// One of the `authMethods` an agent lists when it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    /// What `authenticate` takes as `methodId`.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub how: How,
}

#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// `authenticate` signs in, over the ACP connection.
    Agent,
    /// The agent's own program with `args` and `env`, run in a terminal.
    /// Never passed to `authenticate`: the terminal is not the connection.
    Terminal {
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
    /// Keys the agent reads from its environment.
    Key { vars: Vec<Var> },
}

/// A variable a [`How::Key`] method reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    pub name: String,
    pub label: Option<String>,
    pub secret: bool,
    pub optional: bool,
}

/// The `authMethods` of an `initialize` answer. Protocol version 1 names a
/// method `id` and a terminal's `env` as an object; version 2 says
/// `methodId` and a list of `{name, value}`. `env_var` lists `vars`, or one
/// `varName` before March 2026.
pub fn parse(init: &Value) -> Vec<Method> {
    let Some(list) = init["authMethods"].as_array() else {
        return Vec::new();
    };
    list.iter().filter_map(method).collect()
}

fn method(m: &Value) -> Option<Method> {
    let text = |k: &str| m[k].as_str().map(str::to_string);
    let id = text("id").or_else(|| text("methodId"))?;
    let how = match m["type"].as_str().unwrap_or("agent") {
        "agent" => How::Agent,
        "terminal" => How::Terminal {
            args: m["args"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            env: terminal_env(&m["env"]),
        },
        "env_var" => {
            let vars: Vec<Var> = match m["vars"].as_array() {
                Some(vars) => vars
                    .iter()
                    .filter_map(|v| {
                        Some(Var {
                            name: v["name"].as_str()?.to_string(),
                            label: v["label"].as_str().map(str::to_string),
                            secret: v["secret"].as_bool().unwrap_or(true),
                            optional: v["optional"].as_bool().unwrap_or(false),
                        })
                    })
                    .collect(),
                None => text("varName")
                    .map(|name| Var {
                        name,
                        label: None,
                        secret: true,
                        optional: false,
                    })
                    .into_iter()
                    .collect(),
            };
            if vars.is_empty() {
                return None;
            }
            How::Key { vars }
        }
        // A type this Arakun does not know: it can't offer it.
        _ => return None,
    };
    Some(Method {
        name: text("name").unwrap_or_else(|| id.clone()),
        id,
        description: text("description"),
        how,
    })
}

fn terminal_env(env: &Value) -> Vec<(String, String)> {
    match env {
        Value::Object(map) => map
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect(),
        Value::Array(list) => {
            // The last entry with a name wins.
            let mut out: Vec<(String, String)> = Vec::new();
            for e in list {
                let (Some(k), Some(v)) = (e["name"].as_str(), e["value"].as_str()) else {
                    continue;
                };
                out.retain(|(name, _)| name != k);
                out.push((k.to_string(), v.to_string()));
            }
            out
        }
        _ => Vec::new(),
    }
}

/// What the running agents said about signing in, by agent.
#[derive(Default)]
struct Known {
    methods: Vec<Method>,
    status: Option<Status>,
}

fn known() -> std::sync::MutexGuard<'static, HashMap<AgentKind, Known>> {
    static KNOWN: OnceLock<Mutex<HashMap<AgentKind, Known>>> = OnceLock::new();
    KNOWN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Keeps the methods `kind` listed, for its connection and the next sign-in.
pub fn remember(kind: AgentKind, methods: Vec<Method>) {
    known().entry(kind).or_default().methods = methods;
}

/// The methods `kind` listed the last time it started.
pub fn methods(kind: AgentKind) -> Vec<Method> {
    known()
        .get(&kind)
        .map(|k| k.methods.clone())
        .unwrap_or_default()
}

/// Notes how `kind` stands, as it said or as its last session showed.
pub fn report(kind: AgentKind, status: Status) {
    known().entry(kind).or_default().status = Some(status);
}

/// How `kind` stands, when it said since Arakun started.
pub fn reported(kind: AgentKind) -> Option<Status> {
    known().get(&kind).and_then(|k| k.status.clone())
}

/// Reads an `_auth/status_update` and notes it for `kind`. Returns the label
/// to show while the agent is signed out.
pub fn status_update(kind: AgentKind, params: &Value) -> Option<String> {
    let s = &params["authStatus"];
    let signed_out = s["kind"].as_str() == Some("none");
    report(
        kind,
        if signed_out {
            Status::NeedsSignIn
        } else {
            Status::Ready { who: None }
        },
    );
    signed_out
        .then(|| s["label"].as_str().map(str::to_string))
        .flatten()
}

/// The method to call `authenticate` with once the agent has started: the
/// one the person just chose, else `kept`, the one whose key Arakun keeps.
/// Only when the agent lists it, and never a terminal method.
pub fn chosen(choice: Option<&str>, kept: Option<&str>, methods: &[Method]) -> Option<String> {
    [choice, kept]
        .into_iter()
        .flatten()
        .find(|want| {
            methods
                .iter()
                .any(|m| m.id == *want && !matches!(m.how, How::Terminal { .. }))
        })
        .map(str::to_string)
}

/// Calls `authenticate` with `method`, when there is one, then `session/new`.
/// A failed `authenticate` is the error: the session is not asked for.
pub(crate) async fn new_session(
    conn: &Connection,
    method: Option<&str>,
    params: Value,
) -> Result<Value, RpcError> {
    if let Some(method) = method {
        conn.request("authenticate", json!({"methodId": method}))
            .await?;
    }
    conn.request("session/new", params).await
}

/// The command line and environment of a `terminal` method, to run in a
/// terminal: the agent's own program, in its private home. Blocking: it may
/// install the agent first.
pub fn terminal(
    kind: AgentKind,
    args: &[String],
    env: &[(String, String)],
) -> anyhow::Result<(Vec<String>, Env)> {
    let spec = super::launch::registry_sign_in(kind, args, env)?;
    let mut command = vec![spec.program.display().to_string()];
    command.extend(spec.args);
    let env = spec
        .env
        .into_iter()
        .map(|(k, v)| (k, v.to_string_lossy().into_owned()))
        .collect();
    Ok((command, env))
}

/// What Arakun keeps for one agent: the keys of one method.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub method: String,
    pub vars: BTreeMap<String, String>,
}

/// The secret store account for `id`'s keys.
fn account(id: &str) -> String {
    crate::secret_store::account(&format!("registry-agent:{id}"))
}

/// The keys Arakun keeps for the registry agent `id`.
pub fn kept(id: &str) -> Option<Kept> {
    kept_in(id, &|account| {
        crate::secret_store::get(account).ok().flatten()
    })
}

fn kept_in(id: &str, get: &dyn Fn(&str) -> Option<String>) -> Option<Kept> {
    serde_json::from_str(&get(&account(id))?).ok()
}

/// Keeps the keys typed for `method` of the registry agent `id`, in place
/// of any kept before.
pub fn keep(id: &str, label: &str, kept: &Kept) -> Result<(), String> {
    let json = serde_json::to_string(kept).map_err(|e| e.to_string())?;
    crate::secret_store::set(&account(id), &format!("arakun: {label}"), &json)
}

/// Forgets the keys kept for `id`.
pub fn forget(id: &str) {
    crate::secret_store::forget(&account(id));
}

/// The variables the registry agent `id` starts with: its own kept keys,
/// and nobody else's.
pub fn env(id: &str) -> Vec<(String, OsString)> {
    env_in(id, &|account| {
        crate::secret_store::get(account).ok().flatten()
    })
}

fn env_in(id: &str, get: &dyn Fn(&str) -> Option<String>) -> Vec<(String, OsString)> {
    kept_in(id, get)
        .map(|k| {
            k.vars
                .into_iter()
                .map(|(name, value)| (name, OsString::from(value)))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use futures::executor::block_on;

    use super::*;

    fn registry(id: &str) -> AgentKind {
        AgentKind::Registry(super::super::RegistryId::new(id))
    }

    /// What a fake agent lists: one method of each kind, as protocol
    /// version 1 writes them.
    fn listed() -> Value {
        json!({"authMethods": [
            {"id": "oauth", "name": "Sign in with Google"},
            {"id": "login", "name": "Log in from the terminal", "type": "terminal",
             "args": ["--login"], "env": {"ACP_INTERACTIVE_LOGIN": "1"}},
            {"id": "api-key", "name": "Use an API key", "type": "env_var",
             "vars": [{"name": "FAKE_API_KEY", "label": "API key"}]},
        ]})
    }

    #[test]
    fn each_kind_of_method_is_read() {
        let methods = parse(&listed());
        let hows: Vec<&How> = methods.iter().map(|m| &m.how).collect();
        assert_eq!(
            hows,
            [
                &How::Agent,
                &How::Terminal {
                    args: vec!["--login".into()],
                    env: vec![("ACP_INTERACTIVE_LOGIN".into(), "1".into())],
                },
                &How::Key {
                    vars: vec![Var {
                        name: "FAKE_API_KEY".into(),
                        label: Some("API key".into()),
                        secret: true,
                        optional: false,
                    }],
                },
            ]
        );
        assert_eq!(methods[0].name, "Sign in with Google");
    }

    #[test]
    fn version_two_and_older_shapes_are_read_too() {
        let methods = parse(&json!({"authMethods": [
            {"methodId": "login", "name": "Log in", "type": "terminal",
             "env": [{"name": "A", "value": "1"}, {"name": "A", "value": "2"}]},
            {"id": "key", "name": "Key", "type": "env_var", "varName": "OLD_KEY"},
            {"id": "x", "name": "Unknown", "type": "carrier-pigeon"},
        ]}));
        assert_eq!(methods.len(), 2);
        assert_eq!(methods[0].id, "login");
        assert_eq!(
            methods[0].how,
            How::Terminal {
                args: vec![],
                env: vec![("A".into(), "2".into())],
            }
        );
        assert!(matches!(&methods[1].how, How::Key { vars } if vars[0].name == "OLD_KEY"));
        assert!(parse(&json!({})).is_empty());
    }

    #[test]
    fn a_terminal_method_is_never_authenticated() {
        let methods = parse(&listed());
        assert_eq!(chosen(Some("login"), None, &methods), None);
        assert_eq!(
            chosen(Some("oauth"), Some("api-key"), &methods).as_deref(),
            Some("oauth")
        );
        // The kept key's method when nothing was chosen, and only when listed.
        assert_eq!(
            chosen(None, Some("api-key"), &methods).as_deref(),
            Some("api-key")
        );
        assert_eq!(chosen(Some("gone"), None, &methods), None);
    }

    /// A fake ACP agent: `session/new` needs a sign-in until `authenticate`
    /// with a method it lists succeeds; `fails` makes `authenticate` fail.
    fn fake_agent(fails: bool) -> (Connection, Arc<AtomicBool>) {
        let asked_session = Arc::new(AtomicBool::new(false));
        let asked = asked_session.clone();
        let (conn, _events) = Connection::in_process(registry("auth-test-fake"), move |rx, out| {
            let mut signed_in = false;
            while let Ok(line) = rx.recv() {
                let msg: Value = serde_json::from_str(&line).unwrap();
                let id = msg["id"].clone();
                let error = |message: &str| {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": RpcError::AUTH_REQUIRED, "message": message}})
                };
                let reply = match msg["method"].as_str().unwrap_or("") {
                    "initialize" => json!({"jsonrpc": "2.0", "id": id, "result": listed()}),
                    "authenticate" if fails => error("the browser sign-in was cancelled"),
                    "authenticate" => {
                        let m = msg["params"]["methodId"].as_str();
                        signed_in = matches!(m, Some("oauth" | "api-key"));
                        json!({"jsonrpc": "2.0", "id": id, "result": {}})
                    }
                    "session/new" => {
                        asked.store(true, Ordering::SeqCst);
                        if signed_in {
                            json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": "s1"}})
                        } else {
                            error("Authentication required")
                        }
                    }
                    _ => continue,
                };
                out(reply);
            }
        })
        .unwrap();
        (conn, asked_session)
    }

    #[test]
    fn the_session_is_asked_for_again_after_authenticate() {
        let (conn, _) = fake_agent(false);
        let init = block_on(conn.request("initialize", json!({}))).unwrap();
        let methods = parse(&init);
        let without = block_on(new_session(&conn, None, json!({})));
        assert_eq!(without.unwrap_err().code, RpcError::AUTH_REQUIRED);
        let method = chosen(Some("oauth"), None, &methods);
        let with = block_on(new_session(&conn, method.as_deref(), json!({}))).unwrap();
        assert_eq!(with["sessionId"], "s1");
    }

    #[test]
    fn a_failed_authenticate_is_the_error_and_asks_for_no_session() {
        let (conn, asked) = fake_agent(true);
        let e = block_on(new_session(&conn, Some("oauth"), json!({}))).unwrap_err();
        assert!(e.message.contains("cancelled"), "{e}");
        assert!(!asked.load(Ordering::SeqCst));
    }

    #[test]
    fn a_key_reaches_only_its_own_agent() {
        let store: HashMap<String, String> = [(
            account("alpha"),
            serde_json::to_string(&Kept {
                method: "api-key".into(),
                vars: [("FAKE_API_KEY".to_string(), "sk-alpha".to_string())].into(),
            })
            .unwrap(),
        )]
        .into();
        let get = |a: &str| store.get(a).cloned();
        assert_eq!(
            env_in("alpha", &get),
            [("FAKE_API_KEY".to_string(), OsString::from("sk-alpha"))]
        );
        assert!(env_in("beta", &get).is_empty());
        assert!(std::env::var_os("FAKE_API_KEY").is_none());
    }

    #[test]
    fn a_status_update_is_noted_for_the_agent() {
        let kind = registry("auth-test-status");
        assert_eq!(reported(kind), None);
        let hint = status_update(
            kind,
            &json!({"authStatus": {"kind": "none", "label": "Sign in to Fake"}}),
        );
        assert_eq!(hint.as_deref(), Some("Sign in to Fake"));
        assert_eq!(reported(kind), Some(Status::NeedsSignIn));
        assert_eq!(
            status_update(kind, &json!({"authStatus": {"kind": "oauth"}})),
            None
        );
        assert_eq!(reported(kind), Some(Status::Ready { who: None }));
    }
}
