//! A client for the canvas backend (canvas.arakun.ai): typed calls for its routes, errors
//! that say what went wrong and what to do about it, and retries with backoff when the
//! server is busy or failing. `arakun canvas …` runs on it; the Canvas tab can too.
//!
//! When canvas.arakun.ai does not resolve, the default server is reached by its former
//! name, canvas.arakun.dev, which stays an alias (docs/adr/0008) for the rest of the
//! process.
//!
//! The session is the one the app keeps for the Arakun account, read from the keyring
//! the same way (`crate::arakun_teams::canvas_session`), through `session` so parallel
//! runs share one read. It goes only in the
//! `Authorization` header and never in an error or the output.

use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

pub const DEFAULT_URL: &str = "https://canvas.arakun.ai";
/// The default server's name before arakun.ai.
const FORMER_DEFAULT_URL: &str = "https://canvas.arakun.dev";
/// Points the client at another server (a `wrangler dev` one, say).
pub const URL_ENV: &str = "ARAKUN_CANVAS_URL";
/// A file holding a session to use instead of the keyring's, for tests and scripts on
/// machines without a keyring. The file, not the session, goes in the environment.
pub const SESSION_FILE_ENV: &str = "ARAKUN_CANVAS_SESSION_FILE";

/// Frames can be 1.5 MB of HTML and a canvas's index a few hundred KB.
const BODY_LIMIT: u64 = 64 << 20;

/// What went wrong, worded for the person or agent that has to act on it.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// No session in the keyring.
    SignedOut,
    /// The keyring could not be read.
    Keyring(String),
    /// The keyring did not answer in time (it is locked, or waiting for a prompt).
    KeyringLocked(String),
    /// 401: the server refused the session.
    Unauthorized(String),
    /// 403: not on the allowlist, or read-only on this canvas.
    Forbidden(String),
    /// 404.
    NotFound(String),
    /// 409 `conflict`: the frame changed since `base`; nothing was applied.
    Conflict {
        message: String,
        frame: Option<String>,
        rev: Option<u64>,
    },
    /// 409 `exists`.
    Exists(String),
    /// 422 (or a 404 on one op): op `index` of the batch failed; nothing was applied.
    Op {
        index: Option<usize>,
        /// The `op` field of the failing op, filled in from the batch sent.
        op: Option<String>,
        code: String,
        message: String,
        /// Which find of a patch_html did not match exactly once.
        edit: Option<usize>,
    },
    /// 400 and other answers the request itself caused.
    Invalid(String),
    /// 413.
    TooLarge(String),
    /// 429 or 5xx after the last retry.
    Busy {
        status: u16,
        message: String,
        tries: u32,
    },
    /// A 5xx other than 503 to a batch, which is not retried: the server may have
    /// applied it before it failed.
    Unsure { status: u16, message: String },
    /// The request never got an answer.
    Network(String),
    /// An answer this client does not understand.
    Decode(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::SignedOut => write!(
                f,
                "not signed in: sign in to Arakun in the app (Settings → Account), then re-run"
            ),
            Error::Keyring(e) => write!(
                f,
                "could not read the Arakun session from the keyring ({e}); unlock it and re-run"
            ),
            Error::KeyringLocked(m) => f.write_str(m),
            Error::Unauthorized(m) => write!(
                f,
                "the server refused the Arakun session ({m}); sign in to Arakun again, then re-run"
            ),
            Error::Forbidden(m) => write!(f, "not allowed: {m}"),
            Error::NotFound(m) => write!(f, "{m}; check the id with `arakun canvas ls` or `show`"),
            Error::Conflict {
                message,
                frame,
                rev,
            } => {
                write!(f, "conflict: {message}")?;
                if let Some(rev) = rev {
                    write!(f, " (it is at rev {rev} now)")?;
                }
                write!(f, "; nothing was applied. ")?;
                match frame {
                    Some(fr) => write!(f, "Re-read it with `arakun canvas cat {fr}` and re-run"),
                    None => write!(f, "Re-read it and re-run"),
                }
            }
            Error::Exists(m) => write!(f, "{m}"),
            Error::Op {
                index,
                op,
                code,
                message,
                ..
            } => {
                match (index, op) {
                    (Some(i), Some(op)) => write!(f, "op {i} ({op}) failed: ")?,
                    (Some(i), None) => write!(f, "op {i} failed: ")?,
                    _ => write!(f, "the batch failed: ")?,
                }
                write!(f, "{code}: {message}; nothing was applied")
            }
            Error::Invalid(m) => write!(f, "bad request: {m}"),
            Error::TooLarge(m) => write!(f, "too large: {m}"),
            Error::Busy {
                status,
                message,
                tries,
            } => {
                write!(f, "the canvas server answered {status} ({message})")?;
                if *tries > 1 {
                    write!(f, " {tries} times")?;
                }
                write!(f, "; try again in a minute")
            }
            Error::Unsure { status, message } => write!(
                f,
                "the canvas server answered {status} ({message}), and the batch may have been \
                 applied; read the canvas again with `arakun canvas show` or `cat` before \
                 re-running"
            ),
            Error::Network(e) => write!(
                f,
                "could not reach the canvas server: {e}; check the connection and re-run"
            ),
            Error::Decode(e) => write!(f, "unexpected answer from the canvas server: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

// ── what the server answers ─────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
pub struct CanvasSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub frames: u64,
    #[serde(default)]
    pub pages: u64,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub role: String,
    /// The canvas's edit counter: a cover drawn at one seq is still right at the same one.
    #[serde(default)]
    pub seq: u64,
    /// Milliseconds since the epoch.
    #[serde(default, rename = "updatedAt")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PageRef {
    pub id: String,
    pub name: String,
}

/// A frame in a canvas's index: everything but its source.
#[derive(Debug, Clone, Deserialize)]
pub struct FrameInfo {
    pub id: String,
    pub page: String,
    pub name: String,
    #[serde(default = "html_kind")]
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub z: i64,
    /// The seq of the last change to its source.
    #[serde(default)]
    pub rev: u64,
}

fn html_kind() -> String {
    "html".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ComponentInfo {
    pub id: String,
    pub name: String,
    pub signature: Option<String>,
    #[serde(default)]
    pub instances: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Token {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub themes: std::collections::BTreeMap<String, String>,
}

/// `GET /canvases/:id`: a canvas without its sources.
#[derive(Debug, Clone, Deserialize)]
pub struct CanvasState {
    pub id: String,
    pub name: String,
    pub seq: u64,
    #[serde(default)]
    pub pages: Vec<PageRef>,
    #[serde(default)]
    pub frames: Vec<FrameInfo>,
    #[serde(default)]
    pub components: Vec<ComponentInfo>,
    #[serde(default)]
    pub tokens: Vec<Token>,
    #[serde(default)]
    pub themes: Vec<String>,
}

/// `GET /canvases/:id/brief`: a canvas's guidelines and decisions with their text. The
/// canvas's index (`GET /canvases/:id`) has the same lists without the text.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Brief {
    #[serde(default)]
    pub guidelines: Vec<Guideline>,
    #[serde(default)]
    pub decisions: Vec<Decision>,
}

/// A named note on how to design for the canvas (brand, voice, layout rules).
#[derive(Debug, Clone, Deserialize)]
pub struct Guideline {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// The body's size, where the text itself was left out (the index).
    #[serde(default)]
    pub bytes: Option<u64>,
}

/// What was chosen and why, maybe about one frame.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub frame: Option<String>,
    /// Unix milliseconds.
    #[serde(default)]
    pub created_at: Option<u64>,
}

/// `GET /frames/:id`: a frame with its source and the canvas it is on.
#[derive(Debug, Clone, Deserialize)]
pub struct Frame {
    pub canvas: String,
    #[serde(flatten)]
    pub info: FrameInfo,
    #[serde(default)]
    pub source: String,
}

/// One source from `GET /canvases/:id/frames?ids=…`.
#[derive(Debug, Clone, Deserialize)]
pub struct FrameSource {
    pub id: String,
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub source: String,
}

/// `GET /canvases/:id/components/:name`: a component with its source.
#[derive(Debug, Clone, Deserialize)]
pub struct Component {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub source: String,
    pub signature: Option<String>,
    pub description: Option<String>,
    pub usage: Option<String>,
    pub frame: Option<String>,
    #[serde(default)]
    pub instances: u64,
}

/// The most frames `frame_sources` asks for in one request (the server's limit).
pub const MAX_SOURCES_PER_READ: usize = 100;

#[derive(Debug, Clone, Deserialize)]
pub struct OpResult {
    pub id: Option<String>,
}

/// What an applied batch answers.
#[derive(Debug, Clone, Deserialize)]
pub struct Applied {
    pub seq: u64,
    #[serde(default)]
    pub results: Vec<OpResult>,
}

/// One op as a canvas's log keeps it.
#[derive(Debug, Clone, Deserialize)]
pub struct LoggedOp {
    pub seq: u64,
    /// Milliseconds since the epoch.
    #[serde(default)]
    pub at: u64,
    /// The id the sender gave: `cli-…` for one `arakun canvas` run, `app-…` for the
    /// Canvas tab.
    #[serde(default)]
    pub client: Option<String>,
    /// The account that sent it.
    #[serde(default)]
    pub account: Option<String>,
    /// The op as applied, with the ids the server made filled in.
    pub op: Value,
}

/// The ops after a seq. `reset` means some of them are gone: the log keeps only the
/// last ones, and an import starts it over.
#[derive(Debug, Clone, Deserialize)]
pub struct OpLog {
    pub seq: u64,
    #[serde(default)]
    pub reset: bool,
    #[serde(default)]
    pub ops: Vec<LoggedOp>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub url: String,
    /// Where frames refer to it: `/assets/<sha256>.<ext>`.
    #[serde(default)]
    pub path: Option<String>,
    pub bytes: u64,
    #[serde(default)]
    pub deduped: bool,
}

/// An answer with both its parsed form and the JSON it came from, for `--json`.
pub struct Answer<T> {
    pub value: T,
    pub json: Value,
}

// ── operations ──────────────────────────────────────────────────────────────

/// The edits the command line makes, as the backend's ops (`cloud/src/ops.ts`).
/// `arakun canvas apply` sends any op as JSON instead.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    CreateFrame {
        page: Option<String>,
        name: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        html: String,
    },
    SetHtml {
        frame: String,
        html: String,
    },
    /// A scene frame: a Rhai scene (`canvas::scene`).
    CreateSceneFrame {
        page: Option<String>,
        name: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        scene: String,
    },
    SetScene {
        frame: String,
        scene: String,
    },
    PatchHtml {
        frame: String,
        edits: Vec<(String, String)>,
    },
    Move {
        frame: String,
        x: f64,
        y: f64,
    },
    Resize {
        frame: String,
        w: f64,
        h: f64,
    },
    SetPage {
        frame: String,
        page: String,
    },
    Delete {
        frame: String,
    },
    CreatePage {
        name: String,
        index: Option<usize>,
    },
    RenamePage {
        page: String,
        name: String,
    },
    ReorderPages {
        order: Vec<String>,
    },
    UpsertComponent {
        id: Option<String>,
        name: String,
        source: Option<String>,
        signature: Option<String>,
        description: Option<String>,
        usage: Option<String>,
        frame: Option<String>,
    },
    /// Writes a guideline; a field left `None` keeps what it was.
    SetGuideline {
        name: String,
        title: Option<String>,
        summary: Option<String>,
        body: Option<String>,
    },
    DeleteGuideline {
        name: String,
    },
    SaveDecision {
        title: String,
        body: String,
        frame: Option<String>,
    },
}

impl Op {
    pub fn to_json(&self) -> Value {
        let mut v = match self {
            Op::CreateFrame {
                page,
                name,
                x,
                y,
                w,
                h,
                html,
            } => {
                let mut v = json!({"op": "create_frame", "name": name, "x": x, "y": y, "w": w, "h": h, "html": html});
                if let Some(p) = page {
                    v["page"] = json!(p);
                }
                v
            }
            Op::SetHtml { frame, html } => json!({"op": "set_html", "frame": frame, "html": html}),
            Op::CreateSceneFrame {
                page,
                name,
                x,
                y,
                w,
                h,
                scene,
            } => {
                let mut v = json!({"op": "create_scene_frame", "name": name, "x": x, "y": y, "w": w, "h": h, "scene": scene});
                if let Some(p) = page {
                    v["page"] = json!(p);
                }
                v
            }
            Op::SetScene { frame, scene } => {
                json!({"op": "set_scene", "frame": frame, "scene": scene})
            }
            Op::PatchHtml { frame, edits } => json!({
                "op": "patch_html",
                "frame": frame,
                "edits": edits.iter().map(|(f, r)| json!({"find": f, "replace": r})).collect::<Vec<_>>(),
            }),
            Op::Move { frame, x, y } => json!({"op": "move", "frame": frame, "x": x, "y": y}),
            Op::Resize { frame, w, h } => json!({"op": "resize", "frame": frame, "w": w, "h": h}),
            Op::SetPage { frame, page } => json!({"op": "set_page", "frame": frame, "page": page}),
            Op::Delete { frame } => json!({"op": "delete", "frame": frame}),
            Op::CreatePage { name, index } => {
                let mut v = json!({"op": "create_page", "name": name});
                if let Some(i) = index {
                    v["index"] = json!(i);
                }
                v
            }
            Op::RenamePage { page, name } => {
                json!({"op": "rename_page", "page": page, "name": name})
            }
            Op::ReorderPages { order } => json!({"op": "reorder_pages", "order": order}),
            Op::UpsertComponent {
                id,
                name,
                source,
                signature,
                description,
                usage,
                frame,
            } => {
                let mut v = json!({"op": "upsert_component", "name": name});
                for (key, val) in [
                    ("id", id),
                    ("source", source),
                    ("signature", signature),
                    ("description", description),
                    ("usage", usage),
                    ("frame", frame),
                ] {
                    if let Some(val) = val {
                        v[key] = json!(val);
                    }
                }
                v
            }
            Op::SetGuideline {
                name,
                title,
                summary,
                body,
            } => {
                let mut v = json!({"op": "set_guideline", "name": name});
                for (key, val) in [("title", title), ("summary", summary), ("body", body)] {
                    if let Some(val) = val {
                        v[key] = json!(val);
                    }
                }
                v
            }
            Op::DeleteGuideline { name } => {
                json!({"op": "set_guideline", "name": name, "delete": true})
            }
            Op::SaveDecision { title, body, frame } => {
                let mut v = json!({"op": "save_decision", "title": title, "body": body});
                if let Some(f) = frame {
                    v["frame"] = json!(f);
                }
                v
            }
        };
        // Whole numbers go as integers: `1440` reads better than `1440.0` in --json.
        if let Some(obj) = v.as_object_mut() {
            for key in ["x", "y", "w", "h"] {
                if let Some(n) = obj.get(key).and_then(Value::as_f64)
                    && n.fract() == 0.
                    && n.abs() < 1e15
                {
                    obj.insert(key.into(), json!(n as i64));
                }
            }
        }
        v
    }
}

// ── the client ──────────────────────────────────────────────────────────────

pub struct Client {
    base: String,
    /// Where to go when `base`'s name does not resolve: only the default server has one.
    fallback: Option<String>,
    session: String,
    /// The session came from the keyring (or its shared cache), not from the caller.
    shared_session: bool,
    agent: ureq::Agent,
    /// One id per run, so the server can tell this run's edits from the app's.
    client: String,
    /// Tries after the first, and the first wait (doubled each time).
    pub retries: u32,
    pub backoff: Duration,
}

/// What a request carries.
enum Body<'a> {
    None,
    Json(String),
    Bytes(&'a [u8], &'a str),
}

impl Client {
    /// The client for the configured server, signed in with the app's session.
    pub fn from_env() -> Result<Client> {
        let explicit = configured_url();
        let base = explicit.as_deref().unwrap_or(DEFAULT_URL);
        let mut c = Client::new(base, session()?);
        c.fallback = fallback_for(base, explicit.is_some());
        c.shared_session = std::env::var_os(SESSION_FILE_ENV).is_none_or(|p| p.is_empty());
        Ok(c)
    }

    /// Like `from_env`, with its own kind of client id (`app-…` for the Canvas tab), so
    /// the server and other clients can tell its edits from a CLI run's.
    pub fn from_env_as(kind: &str) -> Result<Client> {
        let mut c = Client::from_env()?;
        c.client = format!("{kind}-{}", run_id());
        Ok(c)
    }

    /// The id this client sends with its ops.
    pub fn client_id(&self) -> &str {
        &self.client
    }

    /// The server this client talks to now: its fallback once its name did not resolve.
    pub fn base(&self) -> &str {
        match &self.fallback {
            Some(f) if has_moved(&self.base) => f,
            _ => &self.base,
        }
    }

    /// Whether the session is the app's, from the keyring or the cache beside it.
    pub(crate) fn shared_session(&self) -> bool {
        self.shared_session
    }

    /// The session, for the canvas's WebSocket handshake. Never print it.
    pub(crate) fn session(&self) -> &str {
        &self.session
    }

    pub fn new(base: &str, session: String) -> Client {
        let agent = crate::http::builder()
            .timeout_global(Some(Duration::from_secs(90)))
            .build()
            .into();
        Client {
            base: base.trim_end_matches('/').to_string(),
            fallback: None,
            session,
            shared_session: false,
            agent,
            client: format!("cli-{}", run_id()),
            retries: 4,
            backoff: Duration::from_millis(500),
        }
    }

    pub fn canvases(&self) -> Result<Answer<Vec<CanvasSummary>>> {
        let json = self.call_json("GET", "/canvases", Body::None)?;
        let value = decode(json.get("canvases").cloned().unwrap_or(Value::Null))?;
        Ok(Answer { value, json })
    }

    pub fn create_canvas(&self, name: &str, id: Option<&str>) -> Result<Answer<CanvasState>> {
        let mut body = json!({"name": name});
        if let Some(id) = id {
            body["id"] = json!(id);
        }
        let json = self.call_json("POST", "/canvases", Body::Json(body.to_string()))?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    pub fn canvas(&self, id: &str) -> Result<Answer<CanvasState>> {
        let json = self.call_json("GET", &format!("/canvases/{}", seg(id)), Body::None)?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    /// The canvas's guidelines and decisions with their text, or `None` from a server
    /// that predates the route (it answers "no such route").
    pub fn brief(&self, canvas: &str) -> Result<Option<Answer<Brief>>> {
        let path = format!("/canvases/{}/brief", seg(canvas));
        match self.call_json("GET", &path, Body::None) {
            Ok(json) => Ok(Some(Answer {
                value: decode(json.clone())?,
                json,
            })),
            Err(Error::NotFound(m)) if m == "no such route" => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A frame with its source. `canvas` skips the server's lookup in its index, which
    /// can lag a new frame by a second.
    pub fn frame(&self, id: &str, canvas: Option<&str>) -> Result<Answer<Frame>> {
        let json = self.call_json("GET", &frame_path(id, canvas, false), Body::None)?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    /// A frame as it was at `seq`, which the server rebuilds from its versions and log.
    /// Costs like a write: ask only for what the log here can't tell (`oplog::shown_at`).
    pub fn frame_at(&self, id: &str, canvas: &str, seq: u64) -> Result<Frame> {
        let path = format!("{}&at={seq}", frame_path(id, Some(canvas), false));
        decode(self.call_json("GET", &path, Body::None)?)
    }

    /// Only a frame's source (HTML or Rhai).
    pub fn frame_source(&self, id: &str, canvas: Option<&str>) -> Result<String> {
        let (status, bytes) = self.call("GET", &frame_path(id, canvas, true), &Body::None)?;
        if (200..300).contains(&status) {
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        } else {
            Err(error_for(status, &bytes, &[]))
        }
    }

    /// Several frames' sources in one request (at most `MAX_SOURCES_PER_READ`); frames the
    /// server doesn't know are left out.
    pub fn frame_sources(&self, canvas: &str, ids: &[String]) -> Result<Vec<FrameSource>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(MAX_SOURCES_PER_READ) {
            let list: Vec<String> = chunk.iter().map(|i| query(i)).collect();
            let path = format!("/canvases/{}/frames?ids={}", seg(canvas), list.join(","));
            let json = self.call_json("GET", &path, Body::None)?;
            out.extend(decode::<Vec<FrameSource>>(
                json.get("frames").cloned().unwrap_or(Value::Null),
            )?);
        }
        Ok(out)
    }

    /// A component by id or name, with its source, description and usage.
    pub fn component(&self, canvas: &str, name: &str) -> Result<Answer<Component>> {
        let path = format!("/canvases/{}/components/{}", seg(canvas), seg(name));
        let json = self.call_json("GET", &path, Body::None)?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    /// Deletes a canvas for good (owner only); the server keeps a last snapshot:
    /// `{deleted, snapshot:{id, seq, key}}`.
    pub fn delete_canvas(&self, canvas: &str) -> Result<Value> {
        self.call_json("DELETE", &format!("/canvases/{}", seg(canvas)), Body::None)
    }

    /// Saves the whole canvas as a version on the server: `{id, seq, bytes}`.
    pub fn snapshot(&self, canvas: &str, label: Option<&str>) -> Result<Value> {
        let body = match label {
            Some(l) => Body::Json(json!({"label": l}).to_string()),
            None => Body::None,
        };
        self.call_json("POST", &format!("/canvases/{}/versions", seg(canvas)), body)
    }

    /// The ops applied on `canvas` after seq `since`.
    pub fn ops_since(&self, canvas: &str, since: u64) -> Result<Answer<OpLog>> {
        let path = format!("/canvases/{}/ops?since={since}", seg(canvas));
        let json = self.call_json("GET", &path, Body::None)?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    /// Who has a role on a canvas (owner only): `{access:[{account, role, createdAt}]}`.
    pub fn access(&self, canvas: &str) -> Result<Value> {
        self.call_json(
            "GET",
            &format!("/canvases/{}/access", seg(canvas)),
            Body::None,
        )
    }

    /// Gives a GitHub account `editor` or `viewer` on a canvas (owner only).
    pub fn share(&self, canvas: &str, account: &str, role: &str) -> Result<Value> {
        let body = json!({"account": account, "role": role}).to_string();
        self.call_json(
            "PUT",
            &format!("/canvases/{}/access", seg(canvas)),
            Body::Json(body),
        )
    }

    /// Takes an account's role away (owner only).
    pub fn unshare(&self, canvas: &str, account: &str) -> Result<Value> {
        self.call_json(
            "DELETE",
            &format!("/canvases/{}/access/{}", seg(canvas), seg(account)),
            Body::None,
        )
    }

    /// Deletes an uploaded asset; refused while a canvas still uses it. Only the
    /// end-to-end test uses it so far.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn delete_asset(&self, hash: &str) -> Result<Value> {
        self.call_json("DELETE", &format!("/assets/{}", seg(hash)), Body::None)
    }

    /// Applies `ops` on `canvas` in one transaction. `base` is the seq the edits were
    /// made against: a patch_html on a frame another client changed after it is refused.
    pub fn submit(
        &self,
        canvas: &str,
        ops: &[Value],
        base: Option<u64>,
    ) -> Result<Answer<Applied>> {
        let mut body = json!({"client": self.client, "ops": ops});
        if let Some(b) = base {
            body["base"] = json!(b);
        }
        let path = format!("/canvases/{}/ops", seg(canvas));
        let (status, bytes) = self.call("POST", &path, &Body::Json(body.to_string()))?;
        if !(200..300).contains(&status) {
            return Err(match error_for(status, &bytes, ops) {
                // `call` retries 429 and 503; any other 5xx may have come after the batch
                // landed, so re-running it blindly could apply it twice.
                Error::Busy {
                    status, message, ..
                } if (500..=599).contains(&status) && status != 503 => {
                    Error::Unsure { status, message }
                }
                e => e,
            });
        }
        let json = parse(&bytes)?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    pub fn apply(&self, canvas: &str, ops: &[Op]) -> Result<Answer<Applied>> {
        let ops: Vec<Value> = ops.iter().map(Op::to_json).collect();
        self.submit(canvas, &ops, None)
    }

    /// Uploads a file; answers where it is served.
    pub fn upload(&self, name: &str, content_type: &str, data: &[u8]) -> Result<Answer<Asset>> {
        let path = format!("/assets?name={}", query(name));
        let json = self.call_json("POST", &path, Body::Bytes(data, content_type))?;
        Ok(Answer {
            value: decode(json.clone())?,
            json,
        })
    }

    /// Whether the server has the asset at `path` (`/assets/<sha256>[.ext]`). It asks
    /// with the asset's own ETag, so a present one answers 304 without its bytes. A path
    /// that is not shaped like that is not an asset the server could have.
    pub fn has_asset(&self, path: &str) -> Result<bool> {
        let Some(hash) = asset_hash(path) else {
            return Ok(false);
        };
        let etag = format!("\"{hash}\"");
        let (status, bytes) = self.call_with(
            "GET",
            &format!("/assets/{hash}"),
            &Body::None,
            &[("If-None-Match", etag.as_str())],
        )?;
        match status {
            200..=399 => Ok(true),
            404 => Ok(false),
            _ => Err(error_for(status, &bytes, &[])),
        }
    }

    fn call_json(&self, method: &str, path: &str, body: Body) -> Result<Value> {
        let (status, bytes) = self.call(method, path, &body)?;
        if (200..300).contains(&status) {
            parse(&bytes)
        } else {
            Err(error_for(status, &bytes, &[]))
        }
    }

    /// Sends, and sends again after a wait while the server is busy (429) or failing
    /// (5xx). A POST is only retried when the server surely did nothing with it (429 and
    /// 503, which it answers before running anything), so a batch never lands twice.
    fn call(&self, method: &str, path: &str, body: &Body) -> Result<(u16, Vec<u8>)> {
        self.call_with(method, path, body, &[])
    }

    fn call_with(
        &self,
        method: &str,
        path: &str,
        body: &Body,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Vec<u8>)> {
        let idempotent = method == "GET";
        let mut wait = self.backoff;
        let mut tries = 0;
        loop {
            tries += 1;
            let last = tries > self.retries;
            let base = self.base();
            let sent = match self.send(base, method, path, body, headers) {
                // Nothing was sent, so a write can go to the fallback too. It is remembered
                // only when the fallback answers: without a network both fail, and a
                // second later the default name may resolve again.
                Err(e) if e.unresolved && base == self.base => match &self.fallback {
                    Some(fallback) => self
                        .send(fallback, method, path, body, headers)
                        .inspect(|_| remember_moved(&self.base))
                        .map_err(|_| e),
                    None => Err(e),
                },
                sent => sent,
            };
            match sent {
                Ok((status, bytes, retry_after)) => {
                    let again = match status {
                        429 | 503 => true,
                        500..=599 => idempotent,
                        _ => false,
                    };
                    if status == 401 && self.shared_session {
                        // The cached session may be what the server refuses.
                        super::session::Store::user().forget();
                    }
                    if !again {
                        return Ok((status, bytes));
                    }
                    if last {
                        return Err(Error::Busy {
                            status,
                            message: message_of(&bytes).unwrap_or_else(|| reason(status).into()),
                            tries,
                        });
                    }
                    let pause = retry_after.map_or(wait, |s| Duration::from_secs(s.min(30)));
                    std::thread::sleep(pause);
                }
                Err(_) if idempotent && !last => std::thread::sleep(wait),
                Err(e) => return Err(Error::Network(e.message)),
            }
            wait = wait.saturating_mul(2);
        }
    }

    /// One request: (status, body, Retry-After in seconds).
    fn send(
        &self,
        base: &str,
        method: &str,
        path: &str,
        body: &Body,
        headers: &[(&str, &str)],
    ) -> std::result::Result<(u16, Vec<u8>, Option<u64>), Unsent> {
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{base}{path}"))
            .header("Authorization", format!("Bearer {}", self.session));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let sent = match body {
            Body::None => request
                .body(())
                .map_err(Unsent::other)
                .and_then(|r| self.agent.run(r).map_err(Unsent::from)),
            Body::Json(s) => request
                .header("Content-Type", "application/json")
                .body(s.as_str())
                .map_err(Unsent::other)
                .and_then(|r| self.agent.run(r).map_err(Unsent::from)),
            Body::Bytes(data, kind) => request
                .header("Content-Type", *kind)
                .body(*data)
                .map_err(Unsent::other)
                .and_then(|r| self.agent.run(r).map_err(Unsent::from)),
        }?;
        let (parts, mut body) = sent.into_parts();
        let retry_after = parts
            .headers
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        let bytes = body
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_vec()
            .map_err(|e| Unsent::other(format!("the answer was cut short: {e}")))?;
        Ok((parts.status.as_u16(), bytes, retry_after))
    }
}

/// Why a request got no answer.
struct Unsent {
    message: String,
    /// The server's name did not resolve.
    unresolved: bool,
}

impl Unsent {
    fn other(e: impl fmt::Display) -> Unsent {
        Unsent {
            message: e.to_string(),
            unresolved: false,
        }
    }
}

impl From<ureq::Error> for Unsent {
    fn from(e: ureq::Error) -> Unsent {
        Unsent {
            unresolved: unresolved(&e),
            message: e.to_string(),
        }
    }
}

/// Whether `e` says the host name did not resolve. std words a failed getaddrinfo as
/// "failed to lookup address information: …" (for no network, EAI_AGAIN, too); Windows
/// answers WSAHOST_NOT_FOUND or WSANO_DATA.
fn unresolved(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::HostNotFound => true,
        ureq::Error::Io(io) => {
            io.to_string().starts_with("failed to lookup address")
                || (cfg!(windows) && matches!(io.raw_os_error(), Some(11001 | 11004)))
        }
        _ => false,
    }
}

/// Servers whose name did not resolve in this process. Their clients use their fallback
/// from then on, so the run pays for the failed lookup once.
static MOVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn has_moved(base: &str) -> bool {
    MOVED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|b| b == base)
}

fn remember_moved(base: &str) {
    let mut moved = MOVED.lock().unwrap_or_else(PoisonError::into_inner);
    if !moved.iter().any(|b| b == base) {
        moved.push(base.to_string());
    }
}

/// The fallback for `base`: the default server's former name, unless `ARAKUN_CANVAS_URL`
/// chose the server (`explicit`), which then is the only one tried.
fn fallback_for(base: &str, explicit: bool) -> Option<String> {
    (!explicit && base == DEFAULT_URL).then(|| FORMER_DEFAULT_URL.to_string())
}

/// `ARAKUN_CANVAS_URL`, without the slash at the end, when set.
fn configured_url() -> Option<String> {
    std::env::var(URL_ENV)
        .ok()
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
}

/// The server: `ARAKUN_CANVAS_URL`, or canvas.arakun.ai (canvas.arakun.dev once that did
/// not resolve in this process). No slash at the end.
pub fn base_url() -> String {
    configured_url().unwrap_or_else(|| {
        let base = if has_moved(DEFAULT_URL) {
            FORMER_DEFAULT_URL
        } else {
            DEFAULT_URL
        };
        base.to_string()
    })
}

/// The canvas id in `url` when it is a canvas on the server `base`: `<base>/<id>`.
/// On the default server a link to either of its names counts: links and stored sources
/// from before the move name canvas.arakun.dev, which still serves the API
/// (docs/adr/0008), and `base` is that name once canvas.arakun.ai did not resolve.
pub fn canvas_in<'a>(url: &'a str, base: &str) -> Option<&'a str> {
    let on = |base: &str| {
        url.strip_prefix(base)?
            .strip_prefix('/')
            .map(|rest| rest.trim_end_matches('/'))
            .filter(|id| !id.is_empty() && !id.contains('/'))
    };
    let names = [DEFAULT_URL, FORMER_DEFAULT_URL];
    on(base).or_else(|| {
        names
            .contains(&base)
            .then(|| names.iter().find_map(|n| on(n)))
            .flatten()
    })
}

/// The sha256 in an asset path: `/assets/<64 hex>` with an optional `.ext`.
pub fn asset_hash(path: &str) -> Option<&str> {
    let name = path.strip_prefix("/assets/")?;
    let (hash, ext) = name.split_once('.').unwrap_or((name, ""));
    let shaped = hash.len() == 64
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && ext.len() <= 8
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    shaped.then_some(hash)
}

/// Eight random hex digits.
fn run_id() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The app's Arakun session: the keyring's, or the file `ARAKUN_CANVAS_SESSION_FILE`
/// names.
fn session() -> Result<String> {
    if let Some(path) = std::env::var_os(SESSION_FILE_ENV).filter(|p| !p.is_empty()) {
        let s = std::fs::read_to_string(&path).map_err(|e| {
            Error::Keyring(format!("{} ({e})", std::path::Path::new(&path).display()))
        })?;
        let s = s.trim().to_string();
        return if s.is_empty() {
            Err(Error::SignedOut)
        } else {
            Ok(s)
        };
    }
    super::session::Store::user()
        .get(crate::arakun_teams::canvas_session)?
        .ok_or(Error::SignedOut)
}

fn frame_path(id: &str, canvas: Option<&str>, raw: bool) -> String {
    let mut q = Vec::new();
    if let Some(c) = canvas {
        q.push(format!("canvas={}", query(c)));
    }
    if raw {
        q.push("raw=1".into());
    }
    let q = if q.is_empty() {
        String::new()
    } else {
        format!("?{}", q.join("&"))
    };
    format!("/frames/{}{q}", seg(id))
}

/// A path segment: ids are `[A-Za-z0-9_-]`, so anything else is escaped and the server
/// answers 404 instead of routing it somewhere else.
fn seg(s: &str) -> String {
    query(s)
}

fn query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|e| Error::Decode(e.to_string()))
}

fn decode<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| Error::Decode(e.to_string()))
}

fn message_of(bytes: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    v.pointer("/error/message")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn reason(status: u16) -> &'static str {
    match status {
        429 => "too many requests",
        500 => "internal error",
        502 => "bad gateway",
        503 => "unavailable",
        504 => "gateway timeout",
        _ => "error",
    }
}

/// The error an answer means. `ops` is the batch sent, to name the op that failed.
pub fn error_for(status: u16, bytes: &[u8], ops: &[Value]) -> Error {
    let v: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    let e = v.get("error").unwrap_or(&Value::Null);
    let code = e
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let message = e
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            let text = String::from_utf8_lossy(bytes);
            let text = text.trim();
            if text.is_empty() || text.len() > 300 {
                format!("HTTP {status}")
            } else {
                text.to_string()
            }
        });
    let index = e.get("index").and_then(Value::as_u64).map(|i| i as usize);
    let num = |k: &str| e.get(k).and_then(Value::as_u64);
    let text = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
    match (status, code.as_str()) {
        (409, "conflict") => Error::Conflict {
            message,
            frame: text("frame"),
            rev: num("rev"),
        },
        (409, _) => Error::Exists(message),
        // A bad op: 422, or a 404 that names the op (a missing frame or page).
        (422, _) | (404, _) if status == 422 || index.is_some() => Error::Op {
            op: index
                .and_then(|i| ops.get(i))
                .and_then(|o| o.get("op"))
                .and_then(Value::as_str)
                .map(str::to_string),
            index,
            code: if code.is_empty() {
                "invalid".into()
            } else {
                code
            },
            message,
            edit: num("edit").map(|i| i as usize),
        },
        (401, _) => Error::Unauthorized(message),
        (403, _) => Error::Forbidden(message),
        (404, _) => Error::NotFound(message),
        (413, _) => Error::TooLarge(message),
        (429, _) | (500..=599, _) => Error::Busy {
            status,
            message,
            tries: 1,
        },
        _ => Error::Invalid(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A server that answers `answers` in turn, one connection each, and records the
    /// requests it got.
    fn serve(answers: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(Vec::new()));
        let seen = got.clone();
        std::thread::spawn(move || {
            for answer in answers {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut req = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if req.len() >= end + 4 + length {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&req).to_string());
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        (url, got)
    }

    fn reply(status: u16, body: &str) -> String {
        format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn client(url: &str) -> Client {
        let mut c = Client::new(url, "sekrit-session-0000".into());
        c.backoff = Duration::from_millis(5);
        c.retries = 2;
        c
    }

    #[test]
    fn lists_canvases_with_the_session_in_the_header_only() {
        let (url, got) = serve(vec![reply(
            200,
            r#"{"canvases":[{"id":"a1","name":"Demo App","frames":3,"pages":1,"bytes":2048,"seq":9,"role":"owner"}]}"#,
        )]);
        let list = client(&url).canvases().unwrap();
        assert_eq!(list.value[0].name, "Demo App");
        assert_eq!(list.value[0].frames, 3);
        let req = got.lock().unwrap()[0].to_ascii_lowercase();
        assert!(req.starts_with("get /canvases "));
        assert!(req.contains("authorization: bearer sekrit-session-0000"));
    }

    #[test]
    fn shares_lists_and_unshares_through_the_access_routes() {
        let (url, got) = serve(vec![
            reply(
                201,
                r#"{"account":"65110807","role":"editor","previous":null}"#,
            ),
            reply(
                200,
                r#"{"access":[{"account":"1","role":"owner","createdAt":0}]}"#,
            ),
            reply(200, r#"{"removed":"65110807","role":"editor"}"#),
            reply(
                409,
                r#"{"error":{"code":"not_allowed","message":"account 9 is not on the canvas allowlist"}}"#,
            ),
        ]);
        let c = client(&url);
        assert_eq!(
            c.share("cv", "65110807", "editor").unwrap()["role"],
            "editor"
        );
        assert_eq!(c.access("cv").unwrap()["access"][0]["role"], "owner");
        assert_eq!(c.unshare("cv", "65110807").unwrap()["removed"], "65110807");
        let e = c.share("cv", "9", "viewer").err().unwrap();
        assert!(e.to_string().contains("not on the canvas allowlist"));
        let reqs = got.lock().unwrap();
        assert!(reqs[0].starts_with("PUT /canvases/cv/access "));
        assert!(reqs[0].contains(r#""account":"65110807""#));
        assert!(reqs[1].starts_with("GET /canvases/cv/access "));
        assert!(reqs[2].starts_with("DELETE /canvases/cv/access/65110807 "));
    }

    #[test]
    fn retries_a_get_on_5xx_and_429_then_succeeds() {
        let (url, got) = serve(vec![
            reply(502, ""),
            "HTTP/1.1 429 X\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .into(),
            reply(200, r#"{"canvases":[]}"#),
        ]);
        assert!(client(&url).canvases().unwrap().value.is_empty());
        assert_eq!(got.lock().unwrap().len(), 3);
    }

    #[test]
    fn gives_up_after_the_last_retry() {
        let (url, _) = serve(vec![
            reply(
                500,
                r#"{"error":{"code":"internal","message":"internal error"}}"#
            );
            3
        ]);
        let e = client(&url).canvases().err().unwrap();
        assert_eq!(
            e,
            Error::Busy {
                status: 500,
                message: "internal error".into(),
                tries: 3
            }
        );
        assert!(e.to_string().contains("try again"));
    }

    #[test]
    fn a_post_is_not_retried_on_a_500() {
        let (url, got) = serve(vec![
            reply(500, "{}"),
            reply(200, r#"{"seq":1,"results":[]}"#),
        ]);
        let ops = [Op::Delete { frame: "f".into() }];
        let e = client(&url).apply("c", &ops).err().unwrap();
        assert!(matches!(e, Error::Unsure { status: 500, .. }), "{e:?}");
        let text = e.to_string();
        assert!(text.contains("may have been applied") && !text.contains("try again"));
        assert_eq!(got.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_post_is_retried_on_429() {
        let (url, got) = serve(vec![
            reply(429, "{}"),
            reply(200, r#"{"seq":4,"results":[{"seq":4,"id":"f"}]}"#),
        ]);
        let ops = [Op::Delete { frame: "f".into() }];
        assert_eq!(client(&url).apply("c", &ops).unwrap().value.seq, 4);
        assert_eq!(got.lock().unwrap().len(), 2);
    }

    #[test]
    fn has_asset_asks_with_the_etag_and_reads_the_status() {
        let hash = "ab".repeat(32);
        let (url, got) = serve(vec![reply(304, ""), reply(404, "not found")]);
        let c = client(&url);
        assert_eq!(c.has_asset(&format!("/assets/{hash}.png")), Ok(true));
        assert_eq!(c.has_asset(&format!("/assets/{hash}")), Ok(false));
        let req = got.lock().unwrap()[0].to_ascii_lowercase();
        assert!(req.starts_with(&format!("get /assets/{hash} ")));
        assert!(req.contains(&format!("if-none-match: \"{hash}\"")));
        // not shaped like an asset the server could have: no request at all
        assert_eq!(c.has_asset("/assets/does-not-exist.jpg"), Ok(false));
        assert_eq!(got.lock().unwrap().len(), 2);
    }

    #[test]
    fn knows_an_asset_path() {
        let h = "0f".repeat(32);
        assert_eq!(asset_hash(&format!("/assets/{h}.webp")), Some(h.as_str()));
        assert_eq!(asset_hash(&format!("/assets/{h}")), Some(h.as_str()));
        assert_eq!(asset_hash("/assets/abc.png"), None);
        assert_eq!(asset_hash(&format!("/other/{h}.png")), None);
        assert_eq!(asset_hash(&format!("/assets/{}", h.to_uppercase())), None);
    }

    #[test]
    fn maps_401_to_sign_in() {
        let (url, _) = serve(vec![reply(
            401,
            r#"{"error":{"code":"unauthorized","message":"the session is not valid"}}"#,
        )]);
        let e = client(&url).canvases().err().unwrap();
        assert!(matches!(e, Error::Unauthorized(_)));
        let text = e.to_string();
        assert!(text.contains("sign in to Arakun"), "{text}");
        assert!(!text.contains("sekrit"));
    }

    #[test]
    fn maps_409_conflict_with_rev_and_hint() {
        let (url, _) = serve(vec![reply(
            409,
            r#"{"error":{"code":"conflict","message":"frame f1 changed since seq 3","frame":"f1","rev":7,"html":"<p>x</p>","index":0}}"#,
        )]);
        let ops = [json!({"op":"patch_html","frame":"f1","edits":[{"find":"a","replace":"b"}]})];
        let e = client(&url).submit("c", &ops, Some(3)).err().unwrap();
        assert_eq!(
            e,
            Error::Conflict {
                message: "frame f1 changed since seq 3".into(),
                frame: Some("f1".into()),
                rev: Some(7)
            }
        );
        let text = e.to_string();
        assert!(
            text.contains("rev 7")
                && text.contains("arakun canvas cat f1")
                && text.contains("re-run")
        );
    }

    #[test]
    fn maps_422_to_the_failing_op() {
        let (url, got) = serve(vec![reply(
            422,
            r#"{"error":{"code":"no_match","message":"edit 1: find text not found","index":1,"edit":1}}"#,
        )]);
        let ops = [
            Op::Move {
                frame: "f".into(),
                x: 1.,
                y: 2.,
            },
            Op::PatchHtml {
                frame: "f".into(),
                edits: vec![("a".into(), "b".into()), ("c".into(), "d".into())],
            },
        ];
        let e = client(&url).apply("c", &ops).err().unwrap();
        assert_eq!(
            e,
            Error::Op {
                index: Some(1),
                op: Some("patch_html".into()),
                code: "no_match".into(),
                message: "edit 1: find text not found".into(),
                edit: Some(1)
            }
        );
        assert_eq!(
            e.to_string(),
            "op 1 (patch_html) failed: no_match: edit 1: find text not found; nothing was applied"
        );
        let req = got.lock().unwrap()[0].clone();
        assert!(
            req.contains(r#""ops":[{"frame":"f","op":"move","x":1,"y":2}"#)
                || req.contains(r#""op":"move""#)
        );
    }

    #[test]
    fn maps_404_on_an_op_and_on_a_route() {
        let (url, _) = serve(vec![
            reply(
                404,
                r#"{"error":{"code":"not_found","message":"frame zz not found","index":0,"frame":"zz"}}"#,
            ),
            reply(
                404,
                r#"{"error":{"code":"not_found","message":"canvas q not found"}}"#,
            ),
        ]);
        let c = client(&url);
        let e = c
            .apply("c", &[Op::Delete { frame: "zz".into() }])
            .err()
            .unwrap();
        assert!(matches!(e, Error::Op { index: Some(0), .. }), "{e:?}");
        let e = c.canvas("q").err().unwrap();
        assert_eq!(e, Error::NotFound("canvas q not found".into()));
    }

    #[test]
    fn brief_tells_an_older_server_from_a_missing_canvas() {
        let (url, seen) = serve(vec![
            reply(
                200,
                r#"{"guidelines":[{"name":"brand","title":"Brand","summary":null,"body":"Amber.","updatedAt":1}],"decisions":[]}"#,
            ),
            reply(
                404,
                r#"{"error":{"code":"not_found","message":"no such route"}}"#,
            ),
            reply(
                404,
                r#"{"error":{"code":"not_found","message":"canvas q not found"}}"#,
            ),
        ]);
        let c = client(&url);
        let b = c.brief("cv").unwrap().unwrap().value;
        assert_eq!(b.guidelines[0].body.as_deref(), Some("Amber."));
        assert!(seen.lock().unwrap()[0].starts_with("GET /canvases/cv/brief "));
        assert!(c.brief("cv").unwrap().is_none());
        assert!(matches!(c.brief("q"), Err(Error::NotFound(_))));
    }

    #[test]
    fn a_dead_server_is_a_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let e = client(&url).canvases().err().unwrap();
        assert!(matches!(e, Error::Network(_)), "{e:?}");
    }

    #[test]
    fn ops_serialize_like_the_backend_expects() {
        let v = Op::CreateFrame {
            page: None,
            name: "Hero".into(),
            x: 0.,
            y: 120.5,
            w: 1440.,
            h: 900.,
            html: "<p>".into(),
        }
        .to_json();
        assert_eq!(
            v,
            json!({"op":"create_frame","name":"Hero","x":0,"y":120.5,"w":1440,"h":900,"html":"<p>"})
        );
        let v = Op::UpsertComponent {
            id: Some("c1".into()),
            name: "Card".into(),
            source: None,
            signature: Some("Card(title)".into()),
            description: None,
            usage: None,
            frame: None,
        }
        .to_json();
        assert_eq!(
            v,
            json!({"op":"upsert_component","id":"c1","name":"Card","signature":"Card(title)"})
        );
        let v = Op::CreateSceneFrame {
            page: Some("p1".into()),
            name: "Loop".into(),
            x: 10.,
            y: 0.,
            w: 800.,
            h: 600.,
            scene: "[]".into(),
        }
        .to_json();
        assert_eq!(
            v,
            json!({"op":"create_scene_frame","name":"Loop","x":10,"y":0,"w":800,"h":600,"scene":"[]","page":"p1"})
        );
        let v = Op::SetScene {
            frame: "f1".into(),
            scene: "[]".into(),
        }
        .to_json();
        assert_eq!(v, json!({"op":"set_scene","frame":"f1","scene":"[]"}));
    }

    #[test]
    fn escapes_ids_in_paths() {
        assert_eq!(
            frame_path("a b/c", Some("x&y"), true),
            "/frames/a%20b%2Fc?canvas=x%26y&raw=1"
        );
        assert_eq!(frame_path("f1", None, false), "/frames/f1");
    }

    #[test]
    fn the_default_server_is_canvas_arakun_ai() {
        assert_eq!(DEFAULT_URL, "https://canvas.arakun.ai");
    }

    #[test]
    fn finds_the_canvas_in_a_link_to_the_server() {
        let local = "http://127.0.0.1:8790";
        assert_eq!(
            canvas_in("https://canvas.arakun.ai/c1x9", DEFAULT_URL),
            Some("c1x9")
        );
        assert_eq!(
            canvas_in("https://canvas.arakun.ai/c1x9/", DEFAULT_URL),
            Some("c1x9")
        );
        assert_eq!(canvas_in("http://127.0.0.1:8790/c1x9", local), Some("c1x9"));
        for other in [
            "https://canvas.arakun.ai/",
            "https://canvas.arakun.ai/assets/ab.png",
            "https://doop.design/c1x9",
            "c1x9",
        ] {
            assert_eq!(canvas_in(other, DEFAULT_URL), None, "{other}");
        }
    }

    #[test]
    fn a_canvas_arakun_dev_link_still_opens_on_the_default_server() {
        let old = "https://canvas.arakun.dev/c1x9";
        assert_eq!(canvas_in(old, DEFAULT_URL), Some("c1x9"));
        // only the default server had that name
        assert_eq!(canvas_in(old, "http://127.0.0.1:8790"), None);
        // after a fallback the server goes by its former name, and new links still open
        let new = "https://canvas.arakun.ai/c1x9";
        assert_eq!(canvas_in(new, FORMER_DEFAULT_URL), Some("c1x9"));
    }

    /// A resolver that finds no host name, so the tests never touch the network. IP
    /// addresses still connect, so a fallback to a local server works.
    #[derive(Debug)]
    struct NoNames;

    impl ureq::unversioned::resolver::Resolver for NoNames {
        fn resolve(
            &self,
            uri: &ureq::http::Uri,
            config: &ureq::config::Config,
            timeout: ureq::unversioned::transport::NextTimeout,
        ) -> std::result::Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error>
        {
            let host = uri.host().unwrap_or_default();
            if host.parse::<std::net::IpAddr>().is_ok() {
                return ureq::unversioned::resolver::DefaultResolver::default()
                    .resolve(uri, config, timeout);
            }
            // What std says when getaddrinfo answers NXDOMAIN.
            Err(ureq::Error::Io(std::io::Error::other(
                "failed to lookup address information: Name or service not known",
            )))
        }
    }

    /// A client for `base` that cannot resolve names and falls back to `fallback`.
    fn unresolved_client(base: &str, fallback: Option<&str>) -> Client {
        let mut c = client(base);
        c.fallback = fallback.map(str::to_string);
        c.agent = ureq::Agent::with_parts(
            crate::http::builder().build(),
            ureq::unversioned::transport::DefaultConnector::default(),
            NoNames,
        );
        c
    }

    #[test]
    fn a_default_server_that_does_not_resolve_falls_back_once_and_stays_there() {
        let (url, got) = serve(vec![
            reply(200, r#"{"canvases":[]}"#),
            reply(201, r#"{"id":"cv","name":"Fallback","seq":1}"#),
        ]);
        // its own name, so no other test shares the process's memory of it
        let c = unresolved_client("https://moved.canvas.test", Some(&url));
        assert_eq!(c.base(), "https://moved.canvas.test");
        assert!(c.canvases().unwrap().value.is_empty());
        assert_eq!(c.base(), url);
        // a write, never retried on its own, goes to the fallback straight away
        c.create_canvas("Fallback", None).unwrap();
        // and a client made later in the process starts there
        let later = unresolved_client("https://moved.canvas.test", Some(&url));
        assert_eq!(later.base(), url);
        let reqs = got.lock().unwrap();
        assert!(reqs[0].starts_with("GET /canvases "));
        assert!(reqs[1].starts_with("POST /canvases "));
    }

    #[test]
    fn an_explicit_server_that_does_not_resolve_never_falls_back() {
        let mut c = unresolved_client("https://explicit.canvas.test", None);
        c.retries = 0;
        let e = c.canvases().err().unwrap();
        assert!(matches!(e, Error::Network(_)), "{e:?}");
        assert!(e.to_string().contains("failed to lookup address"), "{e}");
        assert_eq!(c.base(), "https://explicit.canvas.test");
    }

    #[test]
    fn when_the_fallback_fails_too_nothing_is_remembered() {
        // offline: the fallback does not resolve either; or it refuses the connection
        for (base, fallback) in [
            ("https://offline.canvas.test", "https://also.offline.test"),
            ("https://refused.canvas.test", "http://127.0.0.1:1"),
        ] {
            let mut c = unresolved_client(base, Some(fallback));
            c.retries = 0;
            let e = c.canvases().err().unwrap();
            // the default name's error, not the fallback's
            assert!(e.to_string().contains("failed to lookup address"), "{e}");
            assert_eq!(c.base(), base);
            assert!(!has_moved(base));
        }
    }

    #[test]
    fn tells_a_failed_lookup_from_other_network_errors() {
        assert!(unresolved(&ureq::Error::HostNotFound));
        assert!(unresolved(&ureq::Error::Io(std::io::Error::other(
            "failed to lookup address information: Name or service not known"
        ))));
        assert!(!unresolved(&ureq::Error::Io(std::io::Error::from(
            std::io::ErrorKind::ConnectionRefused
        ))));
        assert!(!unresolved(&ureq::Error::ConnectionFailed));
    }

    #[test]
    fn only_the_default_server_has_a_fallback() {
        assert_eq!(
            fallback_for(DEFAULT_URL, false),
            Some(FORMER_DEFAULT_URL.to_string())
        );
        // ARAKUN_CANVAS_URL set, even to the default server's own name
        assert_eq!(fallback_for(DEFAULT_URL, true), None);
        assert_eq!(fallback_for("http://127.0.0.1:8790", false), None);
    }
}
