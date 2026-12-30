//! The account client: GitHub's sign-in in the browser or its device flow,
//! then the Arakun service (`cloud/`) that turns what GitHub gave into a
//! session. The app and
//! `arakun-server` both sign in through it. Every call blocks, so callers run
//! them off any UI thread.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::secret::Secret;

pub const DEFAULT_URL: &str = "https://app.arakun.ai";
/// Arakun's OAuth App, which [`DEFAULT_URL`] checks tokens against. Public:
/// the device flow has no client secret, and the server checks with GitHub
/// that this app issued the token.
pub const CLIENT_ID: &str = "Ov23lipgmMeATCa5aTr3";
/// Overrides [`DEFAULT_URL`], for a server run with `wrangler dev` or a staging
/// one. Named for Teams because people already have it set.
pub const URL_ENV: &str = "ARAKUN_TEAMS_URL";

const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// The service keeps the account's primary address, so it can reach people
/// about their account.
pub const SCOPE: &str = "user:email";

/// The server to talk to: [`URL_ENV`] when set, else [`DEFAULT_URL`].
pub fn base_url() -> Result<String, String> {
    base_url_from(std::env::var(URL_ENV).ok())
}

/// The session goes in a header on every call, so a plain `http://` server is
/// only accepted on this machine.
fn base_url_from(var: Option<String>) -> Result<String, String> {
    let Some(url) = var
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
    else {
        return Ok(DEFAULT_URL.into());
    };
    if url.starts_with("https://") || local_http(&url) {
        Ok(url)
    } else {
        Err(crate::t!("cloud-url-env-not-https", name = URL_ENV).to_string())
    }
}

/// Plain `http://` only to this machine: tokens must never cross a network
/// unencrypted.
pub fn local_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = match authority.find(']') {
        Some(end) if authority.starts_with('[') => {
            let port = &authority[end + 1..];
            if !port.is_empty() && !port.starts_with(':') {
                return false;
            }
            &authority[..=end]
        }
        _ => authority.split(':').next().unwrap_or_default(),
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]"
    )
}

/// A URL's origin as scheme, host and port, lower case, with the default port
/// filled in: `None` for one that is not `http` or `https`.
pub fn origin(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let authority = authority.to_ascii_lowercase();
    let (host, port) = match authority.rfind(':') {
        Some(i) if !authority[i + 1..].contains(']') => {
            (&authority[..i], authority[i + 1..].parse::<u16>().ok()?)
        }
        _ => (authority.as_str(), default),
    };
    if host.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{host}:{port}"))
}

/// Whether two addresses are the same server. A session goes only to the
/// server that issued it, so this is asked before one is sent.
pub fn same_origin(a: &str, b: &str) -> bool {
    let (a, b) = (canonical_origin(a), canonical_origin(b));
    matches!((origin(&a), origin(&b)), (Some(x), Some(y)) if x == y)
}

/// The `arakun.dev` hosts that are the same servers as their `arakun.ai`
/// names (ADR 0008). Old relay hosts, `<label>.arakun.dev`, are not.
const ALIASED: [&str; 7] = [
    "arakun.dev",
    "www.arakun.dev",
    "app.arakun.dev",
    "artifacts.arakun.dev",
    "canvas.arakun.dev",
    "teams.arakun.dev",
    "doop.arakun.dev",
];

/// An address as it is compared, stored and looked up: lower-case scheme and
/// host, no default port or trailing slash, and an Arakun host by its
/// `arakun.ai` name, so a stored `arakun.dev` address still matches.
pub fn canonical_origin(url: &str) -> String {
    with_host(url, |host| {
        ALIASED
            .contains(&host)
            .then(|| format!("{}.ai", host.trim_end_matches(".dev")))
    })
}

/// The `arakun.dev` name of an aliased Arakun address, as [`canonical_origin`]
/// writes it otherwise: what an older build stored it under.
pub fn former_origin(url: &str) -> Option<String> {
    let canonical = canonical_origin(url);
    let former = with_host(&canonical, |host| {
        let dev = format!("{}.dev", host.strip_suffix(".ai")?);
        ALIASED.contains(&dev.as_str()).then_some(dev)
    });
    (former != canonical).then_some(former)
}

/// `url` trimmed, its scheme and host lower case and the default port gone,
/// with the host `rename` gives. An address with a user part is left as it
/// is: it is never a server a session goes to.
fn with_host(url: &str, rename: impl Fn(&str) -> Option<String>) -> String {
    let url = url.trim().trim_end_matches('/');
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
        None => (None, url),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    if authority.contains('@') {
        return url.to_string();
    }
    let authority = authority.to_ascii_lowercase();
    let port = if scheme.as_deref() == Some("http") {
        ":80"
    } else {
        ":443"
    };
    let host = authority.strip_suffix(port).unwrap_or(&authority);
    let host = rename(host).unwrap_or_else(|| host.to_string());
    match scheme {
        Some(scheme) => format!("{scheme}://{host}{path}"),
        None => format!("{host}{path}"),
    }
}

/// GitHub's answer to the first step of the device flow. The device code is
/// a secret: with it, a poll gets the token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_uri: String,
    pub device_code: Secret,
    /// How long to wait between polls.
    pub interval: Duration,
    pub expires_in: Duration,
}

/// What GitHub gave a sign-in, which the service checks and trades for a
/// session, or links to an account. Good once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitHubProof {
    /// The device flow's token.
    Token(Secret),
    /// The code a sign-in in the browser came back with, and the verifier of
    /// the PKCE challenge it was asked for with.
    Code { code: Secret, verifier: Secret },
}

impl GitHubProof {
    fn body(&self) -> serde_json::Value {
        match self {
            Self::Token(token) => serde_json::json!({ "access_token": token }),
            Self::Code { code, verifier } => {
                serde_json::json!({ "code": code, "code_verifier": verifier })
            }
        }
    }
}

/// What a sign-in in the browser asks GitHub with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserSignIn {
    pub client_id: String,
    /// The address GitHub sends the browser back to, on the server.
    pub callback: String,
}

/// What `POST /auth/github` answers. Its `expires_at` is left out: the server
/// extends a session that is used, and a 401 says when one has ended.
/// The session opens the account, so it is a [`Secret`].
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SignedIn {
    pub session: Secret,
    pub session_id: String,
    pub github_id: u64,
    pub login: String,
    #[serde(default)]
    pub flags: Vec<String>,
    #[serde(default)]
    pub plan: String,
}

/// Who is signed in, as `GET /me` answers.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Me {
    pub github_id: u64,
    pub login: String,
    #[serde(default)]
    pub flags: Vec<String>,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub notices: Vec<Notice>,
}

/// A message from the operator to this account, until it is read.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Notice {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// A computer of the account on the relay, as `GET /machines` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Machine {
    pub label: String,
    /// Its public key, `pub` on the wire.
    #[serde(rename = "pub")]
    pub public: String,
    pub name: String,
    pub kind: String,
    pub online: bool,
    pub last_seen_at: u64,
}

/// One way the account signs in, as `GET /me/sign-in` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SignInMethod {
    /// "github" or "email"; a later server may add more.
    pub provider: String,
    /// The GitHub login, or the address.
    pub name: String,
    pub linked_at: u64,
}

#[derive(Deserialize)]
struct SignInMethods {
    methods: Vec<SignInMethod>,
}

/// A signed-in device of the account, as `GET /sessions` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SessionRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub created_at: u64,
    pub last_used_at: u64,
    /// The session that asked.
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// 401: the session is not valid (any more).
    SignedOut,
    /// The operator blocked the account, with the reason they gave.
    Blocked(String),
    /// The request got no answer.
    Unreachable(String),
    /// Any other answer than the one expected, with what the server said.
    Refused(String),
    /// An answer with a status the caller may act on, with what the server
    /// said. Only the Linear calls use it; their 404, 409, 400 and 429 mean
    /// different things.
    Status { status: u16, message: String },
    /// 403: the call needs a GitHub account linked to the Arakun account, as
    /// asking for cloud access, starting a cloud environment and Linear
    /// delegation do. Settings › Account links one.
    NeedsGitHub,
}

/// The `error` of the service's 403 for an account without a linked GitHub
/// account.
const GITHUB_REQUIRED: &str = "github required"; // l10n: the service's word.

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::SignedOut => f.write_str(&crate::t!("cloud-signed-out")),
            Error::Blocked(reason) if reason.is_empty() => f.write_str(&crate::t!("cloud-blocked")),
            Error::Blocked(reason) => f.write_str(&crate::t!("cloud-blocked-why", reason = reason)),
            Error::Unreachable(e) => f.write_str(&crate::t!("cloud-unreachable", error = e)),
            Error::Refused(m) if m.is_empty() => f.write_str(&crate::t!("cloud-refused")),
            Error::Refused(m) => f.write_str(&crate::t!(
                "cloud-answered",
                answer = m.trim_end_matches('.')
            )),
            Error::Status { message, .. } if message.is_empty() => {
                f.write_str(&crate::t!("cloud-refused"))
            }
            Error::Status { message, .. } => f.write_str(&crate::t!(
                "cloud-answered",
                answer = message.trim_end_matches('.')
            )),
            Error::NeedsGitHub => f.write_str(&crate::t!("cloud-needs-github")),
        }
    }
}

impl std::error::Error for Error {}

/// What `GET /auth/config` answers.
#[derive(Deserialize)]
struct Config {
    github_client_id: Option<String>,
    /// Missing from a server older than the sign-in in the browser.
    #[serde(default)]
    github_callback: Option<String>,
}

fn config(base: &str) -> Result<Config, Error> {
    let (status, body) = send(base, "GET", "/auth/config", None, None, SMALL_LIMIT)?;
    json(status, &body)
}

/// How to sign in at the server in the browser; `None` when it can't, and the
/// device flow is the way.
pub fn browser_sign_in(base: &str) -> Result<Option<BrowserSignIn>, Error> {
    let config = config(base)?;
    let given = |v: Option<String>| v.filter(|v| !v.is_empty());
    Ok(given(config.github_client_id)
        .zip(given(config.github_callback))
        .map(|(client_id, callback)| BrowserSignIn {
            client_id,
            callback,
        }))
}

/// The OAuth App the server checks tokens against, for the device flow to ask
/// GitHub with.
pub fn client_id(base: &str) -> Result<String, Error> {
    config(base)?
        .github_client_id
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Error::Refused(crate::t!("cloud-sign-in-not-set-up").to_string()))
}

/// The OAuth App to run the device flow with for the server at `base`:
/// Arakun's own for the default server, without asking it; a server of one's
/// own names its own app.
pub fn github_client_id(base: &str) -> Result<String, Error> {
    if same_origin(base, DEFAULT_URL) {
        Ok(CLIENT_ID.into())
    } else {
        client_id(base)
    }
}

/// Asks GitHub for a code the user enters at `verification_uri`.
pub fn start_device_flow(client_id: &str) -> Result<DeviceCode, Error> {
    #[derive(Deserialize)]
    struct Wire {
        device_code: String,
        user_code: String,
        verification_uri: String,
        expires_in: u64,
        #[serde(default = "default_interval")]
        interval: u64,
    }
    fn default_interval() -> u64 {
        5
    }
    let sent = http()
        .post(DEVICE_CODE_URL)
        .header("Accept", "application/json")
        .send_form([("client_id", client_id), ("scope", SCOPE)]);
    let (status, body) = read(sent, SMALL_LIMIT)?;
    if status != 200 {
        return Err(Error::Refused(github_error(status, &body)));
    }
    let wire: Wire = serde_json::from_str(&body).map_err(|_| unreadable())?;
    Ok(DeviceCode {
        user_code: wire.user_code,
        verification_uri: wire.verification_uri,
        device_code: wire.device_code.into(),
        // A zero interval would poll as fast as the caller can.
        interval: Duration::from_secs(wire.interval.max(1)),
        expires_in: Duration::from_secs(wire.expires_in),
    })
}

/// One poll of GitHub's token endpoint. `None`: ask again after
/// `code.interval`. When GitHub asks to slow down, the extra time is
/// remembered and waited here before each later poll, so a caller that keeps
/// to `code.interval` keeps GitHub's pace.
pub fn poll_device_flow(client_id: &str, code: &DeviceCode) -> Result<Option<Secret>, Error> {
    // The extra wait of each flow, and when its code has run out for sure.
    static EXTRA: OnceLock<Mutex<HashMap<String, (Duration, Instant)>>> = OnceLock::new();
    let extra = EXTRA.get_or_init(Default::default);
    let lock = || extra.lock().unwrap_or_else(|e| e.into_inner());
    // A flow given up while GitHub said to slow down never gets a last
    // answer: its entry goes once its code is dead.
    forget_expired(&mut lock(), Instant::now());
    let wait = lock()
        .get(code.device_code.expose())
        .map(|(wait, _)| *wait)
        .unwrap_or_default();
    if !wait.is_zero() {
        std::thread::sleep(wait);
    }
    let polled = poll_once(client_id, code.device_code.expose(), code.interval + wait);
    if !matches!(polled, Ok(Poll::Wait(_)) | Err(Error::Unreachable(_))) {
        lock().remove(code.device_code.expose());
    }
    match polled? {
        Poll::Wait(pace) => {
            if let Some(more) = pace.checked_sub(code.interval).filter(|d| *d > wait) {
                let dead = Instant::now() + code.expires_in;
                lock().insert(code.device_code.expose().to_string(), (more, dead));
            }
            Ok(None)
        }
        Poll::Token(token) => Ok(Some(token)),
        Poll::Expired => Err(Error::Refused(
            crate::t!("cloud-github-code-expired").to_string(),
        )),
        Poll::Denied => Err(Error::Refused(crate::t!("cloud-github-denied").to_string())),
        Poll::Failed(e) => Err(Error::Refused(e)),
    }
}

/// Drops the extra waits of the device flows whose code has run out by `now`.
fn forget_expired(extra: &mut HashMap<String, (Duration, Instant)>, now: Instant) {
    extra.retain(|_, (_, dead)| *dead > now);
}

/// Trades what GitHub gave for a session. The server asks GitHub who it
/// belongs to and does not keep it. `name` and `kind` say what the session is
/// on, for the list of signed-in devices.
pub fn sign_in(base: &str, proof: &GitHubProof, name: &str, kind: &str) -> Result<SignedIn, Error> {
    let mut body = proof.body();
    body["name"] = name.into();
    body["kind"] = kind.into();
    let (status, body) = send(base, "POST", "/auth/github", None, Some(body), SMALL_LIMIT)?;
    match json(status, &body) {
        // No session yet, so a 401 is about the proof, not a stale sign-in.
        Err(Error::SignedOut) => Err(Error::Refused(
            crate::t!("cloud-github-not-accepted").to_string(),
        )),
        answer => answer,
    }
}

/// Asks the server to mail a six-digit sign-in code to `email`. The server
/// answers the same whether the address has an account or not.
pub fn send_email_code(base: &str, email: &str) -> Result<(), Error> {
    let body = serde_json::json!({ "email": email.trim() });
    let (status, body) = send(base, "POST", "/auth/email", None, Some(body), SMALL_LIMIT)?;
    match status {
        200..=299 => Ok(()),
        _ => Err(email_refusal(status, &body)),
    }
}

/// Trades the code mailed to `email` for a session, as [`sign_in`] does a
/// GitHub token. The account is the address's, or a new one.
pub fn sign_in_with_code(
    base: &str,
    email: &str,
    code: &str,
    name: &str,
    kind: &str,
) -> Result<SignedIn, Error> {
    let body = serde_json::json!({ "email": email.trim(), "code": code.trim(), "name": name, "kind": kind });
    let (status, body) = send(
        base,
        "POST",
        "/auth/email/verify",
        None,
        Some(body),
        SMALL_LIMIT,
    )?;
    match status {
        200..=299 => serde_json::from_str(&body).map_err(|_| unreadable()),
        _ => Err(email_refusal(status, &body)),
    }
}

/// What the server said about an email sign-in, in its own words: its 401 is
/// a wrong code, not a stale session, and its 429 says which limit was hit.
fn email_refusal(status: u16, body: &str) -> Error {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    match v["error"].as_str() {
        Some(said) if !said.is_empty() && matches!(status, 400 | 401 | 429 | 502 | 503) => {
            Error::Refused(said.to_string())
        }
        _ => refusal(status, body),
    }
}

pub fn me(base: &str, session: &str) -> Result<Me, Error> {
    get(base, session, "/me", SMALL_LIMIT)
}

pub fn machines(base: &str, session: &str) -> Result<Vec<Machine>, Error> {
    get(base, session, "/machines", LIST_LIMIT)
}

/// Removes one of the account's machines. One the account does not list
/// (removed already, or never connected) is removed all the same.
pub fn forget_machine(base: &str, session: &str, label: &str) -> Result<(), Error> {
    remove_machine(base, session, label).map(|_| ())
}

/// `forget_machine`, saying whether the account listed the machine: false
/// for one it did not have.
pub fn remove_machine(base: &str, session: &str, label: &str) -> Result<bool, Error> {
    let path = format!("/machines/{}", path_part(label)?);
    let (status, body) = send(base, "DELETE", &path, Some(session), None, SMALL_LIMIT)?;
    match status {
        200..=299 => Ok(true),
        404 => Ok(false),
        _ => Err(refusal(status, &body)),
    }
}

pub fn sessions(base: &str, session: &str) -> Result<Vec<SessionRow>, Error> {
    get(base, session, "/sessions", LIST_LIMIT)
}

/// Ends one of the account's sessions, this one or another.
pub fn sign_out_session(base: &str, session: &str, id: &str) -> Result<(), Error> {
    act(
        base,
        session,
        "DELETE",
        &format!("/sessions/{}", path_part(id)?),
    )
}

/// The ways the account signs in.
pub fn sign_in_methods(base: &str, session: &str) -> Result<Vec<SignInMethod>, Error> {
    get::<SignInMethods>(base, session, "/me/sign-in", SMALL_LIMIT).map(|m| m.methods)
}

/// Adds the GitHub user of a device-flow token to the account. The server
/// checks and revokes the token as [`sign_in`] does. A GitHub account that
/// signs in to another Arakun account is refused: accounts are never joined.
pub fn link_github(
    base: &str,
    session: &str,
    proof: &GitHubProof,
) -> Result<Vec<SignInMethod>, Error> {
    methods_answer(send(
        base,
        "POST",
        "/me/sign-in/github",
        Some(session),
        Some(proof.body()),
        SMALL_LIMIT,
    )?)
}

/// Mails `email` a code that adds it to the account, and only that.
pub fn send_link_code(base: &str, session: &str, email: &str) -> Result<(), Error> {
    let body = serde_json::json!({ "email": email.trim() });
    let (status, body) = send(
        base,
        "POST",
        "/me/sign-in/email",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?;
    match status {
        200..=299 => Ok(()),
        _ => Err(link_refusal(status, &body)),
    }
}

/// Adds `email` to the account with the code [`send_link_code`] mailed.
pub fn link_email(
    base: &str,
    session: &str,
    email: &str,
    code: &str,
) -> Result<Vec<SignInMethod>, Error> {
    let body = serde_json::json!({ "email": email.trim(), "code": code.trim() });
    methods_answer(send(
        base,
        "POST",
        "/me/sign-in/email/verify",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?)
}

/// Removes the account's sign-in method of this provider. The server keeps
/// the last one.
pub fn unlink(base: &str, session: &str, provider: &str) -> Result<Vec<SignInMethod>, Error> {
    let path = format!("/me/sign-in/{}", path_part(provider)?);
    methods_answer(send(
        base,
        "DELETE",
        &path,
        Some(session),
        None,
        SMALL_LIMIT,
    )?)
}

fn methods_answer((status, body): (u16, String)) -> Result<Vec<SignInMethod>, Error> {
    match status {
        200..=299 => serde_json::from_str::<SignInMethods>(&body)
            .map(|m| m.methods)
            .map_err(|_| unreadable()),
        _ => Err(link_refusal(status, &body)),
    }
}

/// What the server said about a change of sign-in methods. Its 401 after a
/// code or a GitHub token is about them, not the session, when it says so:
/// a session that ended says "not signed in".
fn link_refusal(status: u16, body: &str) -> Error {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    match v["error"].as_str() {
        // l10n: the service's words.
        Some(said) if status == 401 && said != "not signed in" && !said.is_empty() => {
            Error::Refused(said.to_string())
        }
        _ if status == 401 => Error::SignedOut,
        _ => email_refusal(status, body),
    }
}

/// Marks a notice read, so `/me` stops listing it.
pub fn read_notice(base: &str, session: &str, id: &str) -> Result<(), Error> {
    act(
        base,
        session,
        "POST",
        &format!("/notices/{}/read", path_part(id)?),
    )
}

/// Ends the session on the server.
pub fn logout(base: &str, session: &str) -> Result<(), Error> {
    act(base, session, "POST", "/auth/logout")
}

/// A phone app with a beta that testers are admitted to by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BetaPlatform {
    Ios,
    Android,
}

impl BetaPlatform {
    /// Its name in the service's paths.
    pub fn key(self) -> &'static str {
        match self {
            BetaPlatform::Ios => "ios",
            BetaPlatform::Android => "android",
        }
    }
}

/// Where the account stands with one beta, as `GET /beta` answers. `status`
/// is "none", "pending", "admitted" or "declined".
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct BetaSignup {
    pub status: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub retry_at: Option<u64>,
}

/// The account's sign-ups for the phone app betas, and the verified email
/// GitHub gave, which a sign-up uses when it names none.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct BetaSignups {
    #[serde(default)]
    pub email: Option<String>,
    pub ios: BetaSignup,
    pub android: BetaSignup,
}

pub fn beta(base: &str, session: &str) -> Result<BetaSignups, Error> {
    get(base, session, "/beta", SMALL_LIMIT)
}

/// Signs the account up for one beta, to be invited at `email` (the
/// account's GitHub email when empty). Sent again while pending, it changes
/// the email. The operator admits by hand.
pub fn join_beta(
    base: &str,
    session: &str,
    platform: BetaPlatform,
    email: &str,
) -> Result<BetaSignup, Error> {
    let email = email.trim();
    let body = (!email.is_empty()).then(|| serde_json::json!({ "email": email }));
    let path = format!("/beta/{}", platform.key());
    let (status, answer) = send(base, "POST", &path, Some(session), body, SMALL_LIMIT)?;
    json(status, &answer)
}

/// Where the account stands with access to cloud environments, as
/// `GET /cloud/access` answers. `status` is "none", "pending", "granted" or
/// "declined"; a declined account may ask again from `retry_at`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct CloudAccess {
    pub status: String,
    #[serde(default)]
    pub requested_at: Option<u64>,
    #[serde(default)]
    pub decided_at: Option<u64>,
    #[serde(default)]
    pub retry_at: Option<u64>,
    /// A GitHub account is linked, which asking and starting need. A service
    /// from before the rule leaves it out: it asks for nothing.
    #[serde(default = "linked")]
    pub github: bool,
    /// The version of the terms for cloud environments that asking agrees
    /// to, sent back with the request. `None` from a service without terms,
    /// and for Teams and artifact sharing.
    #[serde(default)]
    pub terms: Option<String>,
}

/// The terms for cloud environments, and what the cloud keeps for one. The
/// request for access links to both; the service keeps the version agreed to.
pub const CLOUD_TERMS_URL: &str =
    "https://github.com/ArakunAI/arakun/blob/main/docs/cloud-terms.md";
pub const CLOUD_PRIVACY_URL: &str =
    "https://github.com/ArakunAI/arakun/blob/main/docs/privacy.md#cloud-environments";

fn linked() -> bool {
    true
}

/// One of the account's cloud environments, as `GET /cloud/machines` lists
/// it. `stopped` is why it sleeps and does not wake by itself:
/// "stopped_all", "held", "allowance_used" or "task_cap".
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CloudMachine {
    pub label: String,
    pub name: String,
    pub running: bool,
    /// A snapshot to wake from.
    #[serde(default)]
    pub snapshot: bool,
    /// It slept past the 30 days its disk is kept, so its next start is
    /// clean. False from a service that does not say.
    #[serde(default)]
    pub disk_gone: bool,
    #[serde(default)]
    pub stopped: Option<String>,
    /// How long one task may run before it sleeps, in minutes: `Some(None)`
    /// for no limit, when only the month's hours stop it. `None` from a
    /// service that does not say, which has no choice to offer.
    #[serde(default, deserialize_with = "present")]
    pub run_limit_minutes: Option<Option<u32>>,
    /// The run limit is the plan's, because the owner has not chosen one.
    #[serde(default)]
    pub run_limit_default: bool,
    /// The size its next start uses. `None` from a service without sizes,
    /// which has no choice to offer.
    #[serde(default)]
    pub size: Option<CloudSize>,
    /// The size it runs at. `None` while it sleeps, or from a service that
    /// does not say.
    #[serde(default)]
    pub running_size: Option<CloudSize>,
    /// Why the update at its last start failed, in the service's words.
    /// Read once its server answers, so on a first start it is the
    /// install's result. `None` when it did not, or from a service that
    /// does not say.
    #[serde(default)]
    pub update_error: Option<String>,
    /// Where the last start its owner asked for failed, until the next
    /// start. `None` when it did not, or from a service that does not say.
    #[serde(default)]
    pub start_failed: Option<StartFailed>,
    /// A start from the image whose install result the service has not
    /// read yet, so `update_error` does not say yet whether it failed.
    /// False from a service that does not say.
    #[serde(default)]
    pub installing: bool,
    /// Whether it has its secrets of the account's keychain. `None` from a
    /// service without keychains.
    #[serde(default)]
    pub keychain: Option<Lock>,
}

/// Whether a cloud environment has its secrets of the account's keychain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lock {
    Locked,
    Unlocked,
    /// Its server is too old to keep a secret from an agent. The next start
    /// updates it.
    #[serde(other)]
    Update,
}

/// The secrets a cloud environment has, without their values.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CloudKeychain {
    pub state: Lock,
    pub secrets: Vec<CloudSecret>,
    /// Unix seconds of the last change, by the service's clock.
    pub at: Option<u64>,
    /// By variable, what an agent has in place of each secret. Only in the
    /// answer to giving them ([`give_cloud_keychain`]).
    #[serde(skip)]
    pub placeholders: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub struct CloudSecret {
    pub name: String,
    pub variable: String,
    pub hosts: Vec<String>,
}

/// Where a cloud environment's start failed: `step` is "start", before the
/// container came up, or "install", after. `reason` is a short code:
/// "not_up", "exited", "error", or why the start was refused, such as
/// "allowance_used".
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct StartFailed {
    pub step: String,
    pub reason: String,
}

/// The run limits an owner may choose for a cloud environment, in minutes,
/// `None` being no limit. The service refuses any other.
pub const RUN_LIMITS: [Option<u32>; 5] = [Some(60), Some(120), Some(240), Some(480), None];

/// How much a cloud environment has to run on. It counts from its next start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudSize {
    Standard,
    Large,
    Xlarge,
    /// One that a newer service has.
    #[serde(other)]
    Other,
}

impl CloudSize {
    /// The sizes an owner may choose.
    pub const ALL: [CloudSize; 3] = [CloudSize::Standard, CloudSize::Large, CloudSize::Xlarge];

    /// Its vCPUs, its memory in GiB, and how many of the month's hours an
    /// hour awake uses.
    pub fn has(self) -> Option<(u32, u32, u32)> {
        match self {
            CloudSize::Standard => Some((1, 6, 1)),
            CloudSize::Large => Some((2, 12, 2)),
            CloudSize::Xlarge => Some((4, 24, 4)),
            CloudSize::Other => None,
        }
    }
}

/// A field that may be null, told apart from one left out.
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// This UTC month's awake time of the account's cloud environments, as
/// `GET /cloud/usage` answers, in milliseconds. They share it. `message` says
/// why they are stopped when an account-wide limit stops them.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CloudUsage {
    pub allowance_ms: u64,
    pub left_ms: u64,
    pub task_cap_ms: u64,
    /// How many cloud environments the plan gives. `None` from a service from
    /// before the count, which allowed one.
    #[serde(default)]
    pub max_machines: Option<u32>,
    #[serde(default)]
    pub stopped: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

/// What can be done to a cloud environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudAct {
    Wake,
    Sleep,
    Remove,
}

pub fn cloud_access(base: &str, session: &str) -> Result<CloudAccess, Error> {
    get(base, session, "/cloud/access", SMALL_LIMIT)
}

/// Asks the operator for access, with what the account would use it for
/// (left out when empty), agreeing to the version of the terms that
/// `GET /cloud/access` named. The operator grants the `cloud` flag by hand.
pub fn ask_cloud_access(
    base: &str,
    session: &str,
    reason: &str,
    terms: Option<&str>,
) -> Result<CloudAccess, Error> {
    ask_access(base, session, "/cloud/access", reason, terms)
}

/// Where the account stands with Teams, as `GET /teams/access` answers, in
/// the shape of cloud access. "granted" also for an account a team took in.
pub fn teams_access(base: &str, session: &str) -> Result<CloudAccess, Error> {
    get(base, session, "/teams/access", SMALL_LIMIT)
}

/// Asks the operator for Teams, as `ask_cloud_access` asks for cloud
/// environments. The operator grants the `teams` flag by hand.
pub fn ask_teams_access(base: &str, session: &str, reason: &str) -> Result<CloudAccess, Error> {
    ask_access(base, session, "/teams/access", reason, None)
}

fn ask_access(
    base: &str,
    session: &str,
    path: &str,
    reason: &str,
    terms: Option<&str>,
) -> Result<CloudAccess, Error> {
    let reason = reason.trim();
    let mut body = serde_json::Map::new();
    if !reason.is_empty() {
        body.insert("reason".into(), reason.into());
    }
    if let Some(terms) = terms {
        body.insert("terms".into(), terms.into());
    }
    let body = (!body.is_empty()).then_some(serde_json::Value::Object(body));
    let (status, answer) = send(base, "POST", path, Some(session), body, SMALL_LIMIT)?;
    json(status, &answer)
}

/// Where the account stands with sharing artifacts by link, as
/// `GET /artifacts/access` answers, in the shape of cloud access.
pub fn artifacts_access(base: &str, session: &str) -> Result<CloudAccess, Error> {
    get(base, session, "/artifacts/access", SMALL_LIMIT)
}

/// Asks the operator for sharing artifacts, as `ask_cloud_access` asks for
/// cloud environments. The operator grants the `artifacts` flag by hand.
pub fn ask_artifacts_access(base: &str, session: &str, reason: &str) -> Result<CloudAccess, Error> {
    ask_access(base, session, "/artifacts/access", reason, None)
}

/// An artifact shared by link, as `POST /artifacts/shares` answers. Anyone
/// with `url` can open it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ArtifactShare {
    pub id: String,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub created_at: u64,
}

/// The largest page the service takes.
pub const ARTIFACT_SHARE_MAX: usize = 10 * 1024 * 1024;

/// The `error` of the service's 403 for an account that may not share
/// artifacts yet.
pub const ARTIFACTS_ACCESS_REQUIRED: &str = "access required"; // l10n: the service's word.

/// Whether sharing was refused because the account has not been given it,
/// so the caller can offer to ask.
pub fn needs_artifacts_access(e: &Error) -> bool {
    matches!(e, Error::Refused(said) if said == ARTIFACTS_ACCESS_REQUIRED)
}

/// Shares `page`, an artifact exported as one file, under `title`. The
/// answer has the link.
pub fn share_artifact(
    base: &str,
    session: &str,
    title: &str,
    page: Vec<u8>,
) -> Result<ArtifactShare, Error> {
    if page.len() > ARTIFACT_SHARE_MAX {
        return Err(Error::Refused(
            crate::t!(
                "cloud-artifact-too-large",
                megabytes = ARTIFACT_SHARE_MAX / (1024 * 1024)
            )
            .to_string(),
        ));
    }
    let path = format!("/artifacts/shares?title={}", query_value(title));
    let req = request(base, "POST", &path, Some(session))?
        .header("Content-Type", "text/html; charset=utf-8") // l10n: HTTP.
        .body(page)
        .map_err(|e| Error::Unreachable(e.to_string()))?;
    let (status, body) = read(http_for(base).run(req), SMALL_LIMIT)?;
    json(status, &body)
}

/// The artifacts the account shared by link, newest first.
pub fn artifact_shares(base: &str, session: &str) -> Result<Vec<ArtifactShare>, Error> {
    #[derive(Deserialize)]
    struct Shares {
        shares: Vec<ArtifactShare>,
    }
    let list: Shares = get(base, session, "/artifacts/shares", LIST_LIMIT)?;
    Ok(list.shares)
}

/// Whether an upload failed in a way that leaves it unknown if the service
/// took the page: no answer came, or one that could not be read. The page
/// may be up, open to anyone with a link nobody here has.
pub fn share_answer_lost(e: &Error) -> bool {
    matches!(e, Error::Unreachable(_)) || *e == unreadable()
}

/// How far the service's clock may differ from this computer's and an upload
/// still be found by its time.
const SHARE_CLOCK_SLACK: u64 = 300;

/// The share an upload of `size` bytes started at `since` made, when its
/// answer was lost: the newest one of that size made since then.
pub fn find_share(shares: &[ArtifactShare], size: u64, since: u64) -> Option<&ArtifactShare> {
    shares
        .iter()
        .filter(|s| s.size == size && s.created_at + SHARE_CLOCK_SLACK >= since)
        .max_by_key(|s| s.created_at)
}

/// Removes a shared artifact: its link stops working.
pub fn unshare_artifact(base: &str, session: &str, id: &str) -> Result<(), Error> {
    // The ID goes into the path: only the service's own shape may.
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Err(Error::Refused(
            crate::t!("cloud-not-a-shared-artifact").to_string(),
        ));
    }
    act(base, session, "DELETE", &format!("/artifacts/shares/{id}"))
}

/// `text` as the value of a query parameter.
fn query_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The account's cloud environments, or `None` where the service has none
/// set up (503) or the account has no access (403 other than a block).
pub fn cloud_machines(base: &str, session: &str) -> Result<Option<Vec<CloudMachine>>, Error> {
    let (status, body) = send(
        base,
        "GET",
        "/cloud/machines",
        Some(session),
        None,
        LIST_LIMIT,
    )?;
    match status {
        503 => Ok(None),
        403 if !matches!(refusal(status, &body), Error::Blocked(_)) => Ok(None),
        _ => json(status, &body).map(Some),
    }
}

pub fn cloud_usage(base: &str, session: &str) -> Result<CloudUsage, Error> {
    get(base, session, "/cloud/usage", SMALL_LIMIT)
}

/// Whether the Arakun Cloud GitHub App is installed for the account: git and
/// `gh` in a cloud environment reach GitHub through it. `None` from a service
/// without the app, or from before the question.
pub fn cloud_github(base: &str, session: &str) -> Result<Option<bool>, Error> {
    #[derive(Deserialize)]
    struct Wire {
        connected: bool,
    }
    let path = "/cloud/github";
    let (status, body) = send(base, "GET", path, Some(session), None, SMALL_LIMIT)?;
    if matches!(status, 404 | 503) {
        return Ok(None);
    }
    json(status, &body).map(|w: Wire| Some(w.connected))
}

/// The page on GitHub that installs the app for this account, good for an
/// hour.
pub fn cloud_github_link(base: &str, session: &str) -> Result<String, Error> {
    #[derive(Deserialize)]
    struct Wire {
        url: String,
    }
    let path = "/cloud/github/connect";
    let (status, body) = send(base, "POST", path, Some(session), None, SMALL_LIMIT)?;
    let wire: Wire = json(status, &body)?;
    // It is handed to a browser: nothing but a page of GitHub may come of it.
    if wire.url.starts_with("https://github.com/") {
        Ok(wire.url)
    } else {
        Err(unreadable())
    }
}

/// Makes another cloud environment, which starts in the background: the
/// first start takes a few minutes. The service names it, and refuses one
/// past the plan's count with the sentence to show.
pub fn make_cloud_machine(base: &str, session: &str) -> Result<CloudMachine, Error> {
    let (status, body) = send(
        base,
        "POST",
        "/cloud/machines",
        Some(session),
        None,
        SMALL_LIMIT,
    )?;
    json(status, &body)
}

/// Wakes, stops or removes one cloud environment. A wake past a limit is
/// refused with the sentence to show.
pub fn cloud_machine_act(
    base: &str,
    session: &str,
    label: &str,
    act_on: CloudAct,
) -> Result<(), Error> {
    let path = format!("/cloud/machines/{}", path_part(label)?);
    let (method, path) = match act_on {
        CloudAct::Wake => ("POST", format!("{path}/wake")),
        CloudAct::Sleep => ("POST", format!("{path}/sleep")),
        CloudAct::Remove => ("DELETE", path),
    };
    let (status, body) = send_within(
        base,
        method,
        &path,
        Some(session),
        None,
        SMALL_LIMIT,
        act_wait(act_on),
    )?;
    match status {
        200..=299 => Ok(()),
        _ => Err(refusal(status, &body)),
    }
}

/// How long a wake or a sleep may take to answer. The service answers a
/// wake once the container is up (a snapshot restored, then an update of up
/// to two minutes) and a sleep once the disk is saved, so the usual 20 s
/// gives up on one that works. A removal answers at once.
pub const CLOUD_ACT_WAIT: Duration = Duration::from_secs(5 * 60);

fn act_wait(act_on: CloudAct) -> Option<Duration> {
    match act_on {
        CloudAct::Wake | CloudAct::Sleep => Some(CLOUD_ACT_WAIT),
        CloudAct::Remove => None,
    }
}

/// Chooses how long one task may run on a cloud environment, in minutes or
/// `None` for no limit, and answers its state with the new limit.
pub fn set_cloud_run_limit(
    base: &str,
    session: &str,
    label: &str,
    minutes: Option<u32>,
) -> Result<CloudMachine, Error> {
    let path = format!("/cloud/machines/{}/run-limit", path_part(label)?);
    let body = serde_json::json!({ "minutes": minutes });
    let (status, answer) = send(base, "PUT", &path, Some(session), Some(body), SMALL_LIMIT)?;
    json(status, &answer)
}

/// Chooses the size a cloud environment has from its next start, and answers
/// its state with it.
pub fn set_cloud_size(
    base: &str,
    session: &str,
    label: &str,
    size: CloudSize,
) -> Result<CloudMachine, Error> {
    let path = format!("/cloud/machines/{}/size", path_part(label)?);
    let body = serde_json::json!({ "size": size });
    let (status, answer) = send(base, "PUT", &path, Some(session), Some(body), SMALL_LIMIT)?;
    json(status, &answer)
}

/// A checkpoint: the files of a cloud environment as they were at one time,
/// kept to go back to or to make another environment from.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CloudCheckpoint {
    pub id: String,
    /// `None` for the files from before the last restore. There is one at
    /// most, and the next restore replaces it.
    pub name: Option<String>,
    /// Unix milliseconds of the files.
    pub at: u64,
    /// Bytes stored.
    pub size: u64,
}

/// A cloud environment's checkpoints, and how many with a name its plan
/// allows.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CloudCheckpoints {
    pub checkpoints: Vec<CloudCheckpoint>,
    pub max: u32,
}

/// The hosts a cloud environment may reach: only `hosts` and the ones that
/// always work, or any with `None`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CloudHosts {
    pub hosts: Option<Vec<String>>,
}

/// The account's keychain, still sealed ([`crate::keychain`]).
pub fn keychain(base: &str, session: &str) -> Result<crate::keychain::Answer, Error> {
    get(base, session, "/keychain", LIST_LIMIT)
}

/// False when it was not made on the newest keychain, or names a device that
/// no longer asks to join.
pub fn save_keychain(
    base: &str,
    session: &str,
    save: &crate::keychain::Save,
) -> Result<bool, Error> {
    let body = serde_json::to_value(save).map_err(|_| unreadable())?;
    let (status, answer) = send(
        base,
        "PUT",
        "/keychain",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?;
    match status {
        200..=299 => Ok(true),
        409 => Ok(false),
        _ => Err(refusal(status, &answer)),
    }
}

pub fn delete_keychain(base: &str, session: &str) -> Result<(), Error> {
    let (status, body) = send(
        base,
        "DELETE",
        "/keychain",
        Some(session),
        None,
        SMALL_LIMIT,
    )?;
    match status {
        200..=299 => Ok(()),
        _ => Err(refusal(status, &body)),
    }
}

pub fn join_keychain(
    base: &str,
    session: &str,
    sig_pub: &str,
    enc_pub: &str,
    name: &str,
) -> Result<(), Error> {
    let body = serde_json::json!({ "sig_pub": sig_pub, "enc_pub": enc_pub, "name": name });
    let (status, answer) = send(
        base,
        "POST",
        "/keychain/devices",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?;
    match status {
        200..=299 => Ok(()),
        _ => Err(refusal(status, &answer)),
    }
}

/// Takes back a request to join. One that is gone already is fine.
pub fn withdraw_keychain_device(base: &str, session: &str, id: &str) -> Result<(), Error> {
    let path = format!("/keychain/devices/{}", path_part(id)?);
    let (status, body) = send(base, "DELETE", &path, Some(session), None, SMALL_LIMIT)?;
    match status {
        200..=299 | 404 => Ok(()),
        _ => Err(refusal(status, &body)),
    }
}

fn machine_path(label: &str, rest: &str) -> Result<String, Error> {
    Ok(format!("/cloud/machines/{}/{rest}", path_part(label)?))
}

/// Something of one cloud environment, or `None` from a service that does
/// not have it (404) or has it not set up (503).
fn get_if_there<T: serde::de::DeserializeOwned>(
    base: &str,
    session: &str,
    path: &str,
) -> Result<Option<T>, Error> {
    let (status, body) = send(base, "GET", path, Some(session), None, LIST_LIMIT)?;
    match status {
        404 | 503 => Ok(None),
        _ => json(status, &body).map(Some),
    }
}

pub fn cloud_checkpoints(
    base: &str,
    session: &str,
    label: &str,
) -> Result<Option<CloudCheckpoints>, Error> {
    get_if_there(base, session, &machine_path(label, "checkpoints")?)
}

/// Keeps the files of a cloud environment as they are now, under `name`.
/// One that is awake copies them first, which can take minutes.
pub fn save_cloud_checkpoint(
    base: &str,
    session: &str,
    label: &str,
    name: &str,
) -> Result<(), Error> {
    let path = machine_path(label, "checkpoints")?;
    let body = serde_json::json!({ "name": name });
    long_post(base, session, &path, Some(body))
}

pub fn remove_cloud_checkpoint(
    base: &str,
    session: &str,
    label: &str,
    id: &str,
) -> Result<(), Error> {
    let path = machine_path(label, &format!("checkpoints/{}", path_part(id)?))?;
    act(base, session, "DELETE", &path)
}

/// Gives a cloud environment the files of one of its checkpoints. It sleeps
/// afterwards, until it is woken.
pub fn restore_cloud_checkpoint(
    base: &str,
    session: &str,
    label: &str,
    id: &str,
) -> Result<(), Error> {
    let path = machine_path(label, &format!("checkpoints/{}/restore", path_part(id)?))?;
    long_post(base, session, &path, None)
}

/// A POST that copies files before it answers.
fn long_post(
    base: &str,
    session: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<(), Error> {
    let wait = Some(CLOUD_ACT_WAIT);
    let (status, body) = send_within(base, "POST", path, Some(session), body, SMALL_LIMIT, wait)?;
    match status {
        200..=299 => Ok(()),
        _ => Err(refusal(status, &body)),
    }
}

/// Makes a cloud environment that starts with the files of a checkpoint of
/// the one with `label`, as [`make_cloud_machine`] makes an empty one.
pub fn fork_cloud_machine(
    base: &str,
    session: &str,
    label: &str,
    checkpoint: &str,
) -> Result<CloudMachine, Error> {
    let body = serde_json::json!({ "from": { "label": label, "checkpoint": checkpoint } });
    let (status, body) = send(
        base,
        "POST",
        "/cloud/machines",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?;
    json(status, &body)
}

pub fn cloud_hosts(base: &str, session: &str, label: &str) -> Result<Option<CloudHosts>, Error> {
    get_if_there(base, session, &machine_path(label, "allowed-hosts")?)
}

/// Limits a cloud environment to `hosts` and the ones that always work, or
/// lets it reach any with `None`.
pub fn set_cloud_hosts(
    base: &str,
    session: &str,
    label: &str,
    hosts: Option<&[String]>,
) -> Result<CloudHosts, Error> {
    let path = machine_path(label, "allowed-hosts")?;
    let body = serde_json::json!({ "hosts": hosts });
    let (status, answer) = send(base, "PUT", &path, Some(session), Some(body), LIST_LIMIT)?;
    json(status, &answer)
}

pub fn cloud_keychain(
    base: &str,
    session: &str,
    label: &str,
) -> Result<Option<CloudKeychain>, Error> {
    get_if_there(base, session, &machine_path(label, "keychain")?)
}

/// Gives a cloud environment these secrets, in place of those it had. The
/// first ones need it awake.
pub fn give_cloud_keychain(
    base: &str,
    session: &str,
    label: &str,
    secrets: &[&crate::keychain::Entry],
) -> Result<CloudKeychain, Error> {
    #[derive(Deserialize)]
    struct Wire {
        keychain: CloudKeychain,
        #[serde(default)]
        placeholders: std::collections::BTreeMap<String, String>,
    }
    let path = machine_path(label, "keychain")?;
    let secrets: Vec<_> = secrets
        .iter()
        .map(|s| {
            serde_json::json!({
                "name": s.name,
                "variable": s.variable,
                "hosts": s.hosts,
                "value": s.value.expose(),
            })
        })
        .collect();
    let body = serde_json::json!({ "secrets": secrets });
    let (status, answer) = send(base, "PUT", &path, Some(session), Some(body), LIST_LIMIT)?;
    json::<Wire>(status, &answer).map(|w| CloudKeychain {
        placeholders: w.placeholders,
        ..w.keychain
    })
}

/// Takes every secret back from a cloud environment, also from the sessions
/// that run there.
pub fn lock_cloud_keychain(base: &str, session: &str, label: &str) -> Result<CloudKeychain, Error> {
    let path = machine_path(label, "keychain")?;
    let (status, answer) = send(base, "DELETE", &path, Some(session), None, LIST_LIMIT)?;
    json(status, &answer)
}

/// A link to the web server on `port` of a cloud environment. It opens once,
/// within a minute, and only then for whoever opened it.
pub fn cloud_preview(base: &str, session: &str, label: &str, port: u16) -> Result<String, Error> {
    #[derive(Deserialize)]
    struct Wire {
        url: String,
    }
    let path = machine_path(label, "preview")?;
    let body = serde_json::json!({ "port": port });
    let (status, answer) = send(base, "POST", &path, Some(session), Some(body), SMALL_LIMIT)?;
    let wire: Wire = json(status, &answer)?;
    // It is handed to a browser: nothing but a web page may come of it.
    if wire.url.starts_with("https://") || local_http(&wire.url) {
        Ok(wire.url)
    } else {
        Err(unreadable())
    }
}

/// A Linear account linked to this Arakun account, as `/linear/link` answers.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LinearLink {
    pub organization_id: String,
    pub linear_user_id: String,
    /// Whether the organization has installed Arakun's Linear app.
    pub installed: bool,
}

/// The Linear accounts linked to this account. An answer without the list is
/// an error, not an empty one.
pub fn linear_links(base: &str, session: &str) -> Result<Vec<LinearLink>, Error> {
    #[derive(Deserialize)]
    struct Wire {
        links: Vec<LinearLink>,
    }
    let (status, body) = send(
        base,
        "GET",
        "/linear/link",
        Some(session),
        None,
        SMALL_LIMIT,
    )?;
    linear_json::<Wire>(status, &body).map(|w| w.links)
}

/// Links the person's Linear account by their Linear token or API key. The
/// key is a secret: it goes in the body only, and never in an error.
pub fn linear_link(base: &str, session: &str, linear_token: &str) -> Result<LinearLink, Error> {
    let body = serde_json::json!({ "token": linear_token });
    let (status, answer) = send(
        base,
        "POST",
        "/linear/link",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?;
    linear_json(status, &answer)
}

/// Sets which Linear teams and projects reach one computer of the account,
/// and the GitHub repositories it offers when none does.
pub fn linear_put_routes(
    base: &str,
    session: &str,
    label: &str,
    organization_id: &str,
    routes: &crate::linear::delegation::Routes,
) -> Result<(), Error> {
    let body = serde_json::json!({
        "label": label,
        "organization_id": organization_id,
        "teams": routes.teams,
        "projects": routes.projects,
        "repositories": routes.repositories,
    });
    let (status, answer) = send(
        base,
        "PUT",
        "/linear/routes",
        Some(session),
        Some(body),
        SMALL_LIMIT,
    )?;
    match status {
        200..=299 => Ok(()),
        _ => Err(linear_refusal(status, &answer)),
    }
}

/// Tells the server this computer took a delivery, so it stops offering it
/// elsewhere. Accepting twice is fine.
pub fn linear_accept(base: &str, session: &str, delivery_id: &str) -> Result<(), Error> {
    let path = format!("/linear/deliveries/{}/accept", path_id(delivery_id)?);
    let (status, answer) = send(base, "POST", &path, Some(session), None, SMALL_LIMIT)?;
    linear_done(status, &answer)
}

/// What a session's activity is, as the server's `type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinearActivity {
    Thought,
    Elicitation,
    Response,
    Error,
    /// The thought that says the session started. With it the server moves
    /// an issue not begun to its team's first started state, and makes Arakun
    /// its delegate when it has none.
    Started,
}

impl LinearActivity {
    fn wire(self) -> &'static str {
        match self {
            Self::Thought | Self::Started => "thought",
            Self::Elicitation => "elicitation",
            Self::Response => "response",
            Self::Error => "error",
        }
    }
}

/// A link shown with an activity in Linear.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LinearLinkOut {
    pub label: String,
    pub url: String,
}

/// Reports one step of a delegated session to Linear. The body is text from
/// the session, so it goes in the request body only. The caller keeps it
/// within the server's length limit.
pub fn linear_activity(
    base: &str,
    session: &str,
    agent_session: &str,
    kind: LinearActivity,
    body: &str,
    links: &[LinearLinkOut],
) -> Result<(), Error> {
    linear_activity_with(base, session, agent_session, kind, body, links, &[])
}

/// [`linear_activity`] for a question with `options`: its choices, which
/// Linear shows to pick from. The server takes them for an elicitation only.
pub fn linear_activity_with(
    base: &str,
    session: &str,
    agent_session: &str,
    kind: LinearActivity,
    body: &str,
    links: &[LinearLinkOut],
    options: &[String],
) -> Result<(), Error> {
    let path = format!("/linear/sessions/{}/activity", path_id(agent_session)?);
    let mut payload = serde_json::json!({ "type": kind.wire(), "body": body });
    if kind == LinearActivity::Started {
        payload["started"] = serde_json::json!(true);
    }
    if !links.is_empty() {
        payload["links"] = serde_json::json!(links);
    }
    if kind == LinearActivity::Elicitation && !options.is_empty() {
        payload["options"] = serde_json::json!(options);
    }
    let (status, answer) = send(
        base,
        "POST",
        &path,
        Some(session),
        Some(payload),
        SMALL_LIMIT,
    )?;
    linear_done(status, &answer)
}

/// Reports the step a delegated session is on, which Linear shows as a tool
/// call: `action` is what it does (`Editing`), `parameter` on what
/// (`src/main.rs`). It is ephemeral: Linear replaces it with the next
/// activity, so the steps do not pile up on the issue.
pub fn linear_step(
    base: &str,
    session: &str,
    agent_session: &str,
    action: &str,
    parameter: &str,
) -> Result<(), Error> {
    let path = format!("/linear/sessions/{}/activity", path_id(agent_session)?);
    let payload = serde_json::json!({
        "type": "action", "action": action, "parameter": parameter, "ephemeral": true,
    });
    let (status, answer) = send(
        base,
        "POST",
        &path,
        Some(session),
        Some(payload),
        SMALL_LIMIT,
    )?;
    linear_done(status, &answer)
}

/// Adds links to a delegated session in Linear without a new activity: its
/// pull request can turn up at any time, also after the last reply.
pub fn linear_session_links(
    base: &str,
    session: &str,
    agent_session: &str,
    links: &[LinearLinkOut],
) -> Result<(), Error> {
    let path = format!("/linear/sessions/{}/links", path_id(agent_session)?);
    let payload = serde_json::json!({ "links": links });
    let (status, answer) = send(
        base,
        "POST",
        &path,
        Some(session),
        Some(payload),
        SMALL_LIMIT,
    )?;
    linear_done(status, &answer)
}

/// Sets the plan of a delegated session in Linear, its checklist at the top.
/// Linear replaces the whole plan each time, so `plan` is all of it. Its items
/// are text from the session: the caller scrubs and cuts them.
pub fn linear_session_plan(
    base: &str,
    session: &str,
    agent_session: &str,
    plan: &[crate::linear::runs::PlanItem],
) -> Result<(), Error> {
    let path = format!("/linear/sessions/{}/plan", path_id(agent_session)?);
    let payload = serde_json::json!({ "plan": plan });
    let (status, answer) = send(
        base,
        "PUT",
        &path,
        Some(session),
        Some(payload),
        SMALL_LIMIT,
    )?;
    linear_done(status, &answer)
}

/// An id that goes into a path. Anything that could change the path is
/// refused before a request is made.
fn path_id(id: &str) -> Result<&str, Error> {
    let ok =
        (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok {
        Ok(id)
    } else {
        Err(Error::Refused(crate::t!("cloud-bad-id").to_string()))
    }
}

fn linear_done(status: u16, body: &str) -> Result<(), Error> {
    match status {
        200..=299 => Ok(()),
        _ => Err(linear_refusal(status, body)),
    }
}

fn linear_json<T: serde::de::DeserializeOwned>(status: u16, body: &str) -> Result<T, Error> {
    match status {
        200..=299 => serde_json::from_str(body).map_err(|_| unreadable()),
        _ => Err(linear_refusal(status, body)),
    }
}

/// [`refusal`], except that the answers a caller acts on (404, 409, 400, a
/// 403 for a missing flag, the rate limit) keep their status. The sign-in and
/// a block stay what the rest of the module says.
fn linear_refusal(status: u16, body: &str) -> Error {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let said = v["error"].as_str().unwrap_or_default();
    match status {
        401 => refusal(status, body),
        403 if said == "blocked" || said == GITHUB_REQUIRED => refusal(status, body),
        // The app tells a limit apart from a failure, so it keeps its status.
        429 => Error::Status {
            status,
            message: crate::t!("cloud-too-many-requests").to_string(),
        },
        _ => Error::Status {
            status,
            message: if said.is_empty() {
                format!("HTTP {status}")
            } else {
                said.to_string()
            },
        },
    }
}

/// One answer to a poll of the token endpoint: a token or an error code.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TokenAnswer {
    pub access_token: Option<Secret>,
    pub error: Option<String>,
    pub error_description: Option<String>,
    /// With `slow_down`, the interval GitHub wants from now on, in seconds.
    pub interval: Option<u64>,
}

/// What to do after a poll.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    /// Ask again after this long, and keep that pace.
    Wait(Duration),
    Token(Secret),
    /// The code ran out before the user entered it.
    Expired,
    /// The user turned the request down on GitHub.
    Denied,
    Failed(String),
}

/// One poll of GitHub's token endpoint, polling every `interval` so far.
/// For callers that tell expiry and denial apart; others use
/// [`poll_device_flow`].
pub fn poll_once(client_id: &str, device_code: &str, interval: Duration) -> Result<Poll, Error> {
    let sent = http()
        .post(TOKEN_URL)
        .header("Accept", "application/json")
        .send_form([
            ("client_id", client_id),
            ("device_code", device_code),
            ("grant_type", DEVICE_GRANT),
        ]);
    let (status, body) = read(sent, SMALL_LIMIT)?;
    poll_answer(status, &body, interval)
}

/// Decides the next step of the device flow from GitHub's answer, polling every
/// `interval` so far. Kept apart from the network so it can be tested.
pub fn next_poll(answer: &TokenAnswer, interval: Duration) -> Poll {
    if let Some(token) = answer.access_token.as_ref().filter(|t| !t.is_empty()) {
        return Poll::Token(token.clone());
    }
    match answer.error.as_deref() {
        Some("authorization_pending") => Poll::Wait(interval),
        // GitHub adds 5 s on each slow_down, and says the new total; take
        // whichever is longer so we never poll faster than it asks.
        Some("slow_down") => Poll::Wait(
            (interval + Duration::from_secs(5))
                .max(Duration::from_secs(answer.interval.unwrap_or(0))),
        ),
        Some("expired_token") => Poll::Expired,
        Some("access_denied") => Poll::Denied,
        Some(code) => Poll::Failed(
            answer
                .error_description
                .clone()
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| crate::t!("cloud-github-answered", code = code).to_string()),
        ),
        None => Poll::Failed(crate::t!("cloud-github-no-answer").to_string()),
    }
}

/// Pending and the other device-flow errors come back with an `error`, for
/// [`next_poll`] to read.
fn poll_answer(status: u16, body: &str, interval: Duration) -> Result<Poll, Error> {
    // GitHub's own trouble leaves the code valid: ask again at the same pace
    // until it runs out.
    if status >= 500 {
        return Ok(Poll::Wait(interval));
    }
    match serde_json::from_str::<TokenAnswer>(body) {
        Ok(a) if status == 200 || a.error.is_some() => Ok(next_poll(&a, interval)),
        // A 200 that is not JSON (a proxy's page, say) is not an answer.
        Err(_) if status == 200 => Err(unreadable()),
        _ => Err(Error::Refused(github_error(status, body))),
    }
}

/// A label or id to put in a path. These can come from another machine, so
/// anything that could reach another route (`/`, `..`, `%`) is refused.
fn path_part(part: &str) -> Result<&str, Error> {
    let ok = (1..=128).contains(&part.len())
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(part)
    } else {
        Err(Error::Refused(
            crate::t!("cloud-bad-name", name = format!("{part:?}")).to_string(),
        ))
    }
}

const SMALL_LIMIT: u64 = 64 * 1024;
/// A list of machines or signed-in devices is a few hundred bytes a row.
const LIST_LIMIT: u64 = 1024 * 1024;

fn get<T: serde::de::DeserializeOwned>(
    base: &str,
    session: &str,
    path: &str,
    limit: u64,
) -> Result<T, Error> {
    let (status, body) = send(base, "GET", path, Some(session), None, limit)?;
    json(status, &body)
}

/// A call that answers nothing but its status.
fn act(base: &str, session: &str, method: &str, path: &str) -> Result<(), Error> {
    let (status, body) = send(base, method, path, Some(session), None, SMALL_LIMIT)?;
    match status {
        200..=299 => Ok(()),
        _ => Err(refusal(status, &body)),
    }
}

/// A request to the server, with the session. Sessions and GitHub tokens go
/// in it, so plain `http://` is refused unless the server is on this machine.
fn request(
    base: &str,
    method: &str,
    path: &str,
    session: Option<&str>,
) -> Result<ureq::http::request::Builder, Error> {
    if !(base.starts_with("https://") || local_http(base)) {
        return Err(Error::Refused(
            crate::t!("cloud-url-not-https", url = base).to_string(),
        ));
    }
    let mut req = ureq::http::Request::builder()
        .method(method)
        .uri(format!("{base}{path}"));
    if let Some(session) = session {
        req = req.header("Authorization", format!("Bearer {session}"));
    }
    Ok(req)
}

/// Sends one request to the server, with a JSON body or none.
fn send(
    base: &str,
    method: &str,
    path: &str,
    session: Option<&str>,
    body: Option<serde_json::Value>,
    limit: u64,
) -> Result<(u16, String), Error> {
    send_within(base, method, path, session, body, limit, None)
}

/// [`send`], giving up after `wait` instead of the agent's 20 s.
fn send_within(
    base: &str,
    method: &str,
    path: &str,
    session: Option<&str>,
    body: Option<serde_json::Value>,
    limit: u64,
    wait: Option<Duration>,
) -> Result<(u16, String), Error> {
    let req = request(base, method, path, session)?;
    let built = |e: ureq::http::Error| Error::Unreachable(e.to_string());
    let agent = http_for(base);
    let sent = match body {
        Some(body) => run_within(
            agent,
            req.header("Content-Type", "application/json")
                .body(body.to_string())
                .map_err(built)?,
            wait,
        ),
        // ureq sends `()` on a POST as a chunked body, and a server that answers before
        // reading its end marker resets the connection. An empty slice sends
        // `Content-Length: 0` instead; GET and DELETE carry no length at all.
        None if matches!(method, "POST" | "PUT" | "PATCH") => {
            run_within(agent, req.body(&[][..]).map_err(built)?, wait)
        }
        None => run_within(agent, req.body(()).map_err(built)?, wait),
    };
    read(sent, limit)
}

fn run_within(
    agent: &ureq::Agent,
    req: ureq::http::Request<impl ureq::AsSendBody>,
    wait: Option<Duration>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    match wait {
        Some(wait) => agent.run(
            agent
                .configure_request(req)
                .timeout_global(Some(wait))
                .build(),
        ),
        None => agent.run(req),
    }
}

fn read(
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    limit: u64,
) -> Result<(u16, String), Error> {
    let mut res = sent.map_err(|e| Error::Unreachable(e.to_string()))?;
    let status = res.status().as_u16();
    let body = res
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .unwrap_or_default();
    Ok((status, body))
}

fn json<T: serde::de::DeserializeOwned>(status: u16, body: &str) -> Result<T, Error> {
    match status {
        200..=299 => serde_json::from_str(body).map_err(|_| unreadable()),
        _ => Err(refusal(status, body)),
    }
}

fn unreadable() -> Error {
    Error::Refused(crate::t!("cloud-unreadable").to_string())
}

/// The server's errors are `{"error": "..."}`; a blocked account's also
/// carries the operator's `reason`.
fn refusal(status: u16, body: &str) -> Error {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let said = v["error"].as_str().unwrap_or_default();
    match status {
        401 => Error::SignedOut,
        403 if said == "blocked" => {
            Error::Blocked(v["reason"].as_str().unwrap_or_default().to_string())
        }
        403 if said == GITHUB_REQUIRED => Error::NeedsGitHub,
        429 => Error::Refused(crate::t!("cloud-too-many-requests").to_string()),
        _ if said.is_empty() => Error::Refused(format!("HTTP {status}")),
        _ => Error::Refused(said.to_string()),
    }
}

/// GitHub's errors are `{"error": "...", "error_description": "..."}`.
fn github_error(status: u16, body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    v["error_description"]
        .as_str()
        .or(v["error"].as_str())
        .map_or_else(|| format!("HTTP {status}"), str::to_string)
}

/// The agent for GitHub and other hosts: the proxy from the environment, IPv4
/// first.
pub fn http() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| build(false))
}

/// The agent for the server at `base`. Plain `http://` to this machine skips
/// the proxy from the environment (`HTTP_PROXY`, `ALL_PROXY`): it would carry
/// the session off the machine unencrypted. `https://` keeps it.
pub fn http_for(base: &str) -> &'static ureq::Agent {
    static DIRECT: OnceLock<ureq::Agent> = OnceLock::new();
    if local_http(base) {
        DIRECT.get_or_init(|| build(true))
    } else {
        http()
    }
}

fn build(direct: bool) -> ureq::Agent {
    let mut config = ureq::Agent::config_builder();
    if direct {
        config = config.proxy(None);
    }
    let config = config
        .tls_config(crate::tls::config())
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .user_agent(concat!("arakun/", env!("ARAKUN_VERSION")))
        .build();
    ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::new(),
        Ipv4First::default(),
    )
}

/// The system resolver, with IPv4 addresses tried first. ureq dials one address
/// after another; Cloudflare lists IPv6 first, and on a network whose IPv6 is
/// broken each IPv6 attempt hangs until the request's time is gone.
#[derive(Debug, Default)]
struct Ipv4First(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for Ipv4First {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut addrs = self.0.resolve(uri, config, timeout)?;
        ipv4_first(&mut addrs);
        Ok(addrs)
    }
}

/// IPv4 before IPv6, each family in the order the resolver gave.
pub fn ipv4_first(addrs: &mut [std::net::SocketAddr]) {
    addrs.sort_by_key(std::net::SocketAddr::is_ipv6);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_written_another_way_is_the_same_server() {
        assert!(same_origin(
            "https://app.arakun.dev",
            "HTTPS://App.Arakun.dev/"
        ));
        assert!(same_origin(
            "https://app.arakun.dev:443/",
            " https://app.arakun.dev"
        ));
        assert!(same_origin(
            "http://localhost:8787",
            "http://LOCALHOST:8787/x"
        ));
        assert!(same_origin("http://[::1]:8787", "http://[::1]:8787/"));
        assert!(!same_origin(
            "https://app.arakun.dev",
            "http://app.arakun.dev"
        ));
        assert!(!same_origin(
            "https://app.arakun.dev",
            "https://relay.example"
        ));
        assert!(!same_origin(
            "http://localhost:8787",
            "http://localhost:8788"
        ));
        assert!(!same_origin(
            "https://evil@app.arakun.dev",
            "https://app.arakun.dev"
        ));
        assert!(!same_origin("app.arakun.dev", "app.arakun.dev"));
    }

    #[test]
    fn an_arakun_dev_host_is_its_arakun_ai_host() {
        assert_eq!(
            canonical_origin(" HTTPS://App.Arakun.dev:443/ "),
            "https://app.arakun.ai"
        );
        for host in [
            "",
            "www.",
            "app.",
            "artifacts.",
            "canvas.",
            "teams.",
            "doop.",
        ] {
            assert_eq!(
                canonical_origin(&format!("https://{host}arakun.dev")),
                format!("https://{host}arakun.ai")
            );
        }
        assert_eq!(
            canonical_origin("https://artifacts.arakun.dev/abc"),
            "https://artifacts.arakun.ai/abc"
        );
        assert_eq!(canonical_origin("app.arakun.dev/"), "app.arakun.ai");
        assert_eq!(
            canonical_origin("http://app.arakun.dev"),
            "http://app.arakun.ai"
        );
        // Old relay hosts and anything else stay as they are.
        for kept in [
            "https://abcdefghij234567.arakun.dev",
            "https://app.arakun.dev:8443",
            "https://app.arakun.dev.evil.com",
            "https://evil@app.arakun.dev",
            "https://relay.example",
        ] {
            assert_eq!(canonical_origin(kept), kept);
        }
    }

    #[test]
    fn the_former_name_of_an_arakun_ai_host_is_its_arakun_dev_one() {
        assert_eq!(
            former_origin("https://app.arakun.ai/").as_deref(),
            Some("https://app.arakun.dev")
        );
        assert_eq!(
            former_origin("https://app.arakun.dev").as_deref(),
            Some("https://app.arakun.dev")
        );
        assert_eq!(former_origin("https://workspace.arakun.ai"), None);
        assert_eq!(former_origin("https://relay.example"), None);
    }

    #[test]
    fn arakun_dev_and_arakun_ai_are_one_server() {
        assert!(same_origin(
            "https://app.arakun.dev",
            "https://app.arakun.ai/"
        ));
        assert!(same_origin(
            "https://app.arakun.ai",
            "https://APP.arakun.dev"
        ));
        assert!(!same_origin(
            "https://abcdefghij234567.arakun.dev",
            "https://abcdefghij234567.arakun.ai"
        ));
        assert!(!same_origin(
            "https://app.arakun.dev.evil.com",
            "https://app.arakun.ai"
        ));
        assert!(!same_origin(
            "https://evil@app.arakun.dev",
            "https://app.arakun.ai"
        ));
        assert!(!same_origin(
            "http://app.arakun.dev",
            "https://app.arakun.ai"
        ));
        assert_eq!(
            github_client_id("https://app.arakun.ai"),
            Ok(CLIENT_ID.into())
        );
    }
    use std::io::{Read as _, Write as _};
    use std::sync::mpsc::Receiver;

    /// A server of our own for one request: answers `status` with `body`, and
    /// hands back the request it got, head and body.
    fn serve(status: u16, body: &'static str) -> (String, Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            let head_end = loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
            };
            let head = String::from_utf8_lossy(&got[..head_end]).to_string();
            let want: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            while got.len() < head_end + want {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            tx.send(String::from_utf8_lossy(&got).to_string()).unwrap();
            write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        (base, rx)
    }

    #[test]
    fn the_default_server_signs_in_with_arakuns_own_app() {
        // No request: nothing listens at the default address in a test.
        assert_eq!(DEFAULT_URL, "https://app.arakun.ai");
        assert_eq!(github_client_id(DEFAULT_URL), Ok(CLIENT_ID.to_string()));
        // An account stored under the default's former name too.
        assert_eq!(
            github_client_id("https://app.arakun.dev"),
            Ok(CLIENT_ID.to_string())
        );
        let (base, _rx) = serve(200, r#"{"github_client_id": "Iv1.own"}"#);
        assert_eq!(github_client_id(&base), Ok("Iv1.own".to_string()));
    }

    #[test]
    fn sign_in_methods_are_listed_with_the_session() {
        let (base, rx) = serve(
            200,
            r#"{"methods": [{"provider": "github", "name": "rik", "linked_at": 5},
                            {"provider": "email", "name": "rik@example.com", "linked_at": 9}]}"#,
        );
        let list = sign_in_methods(&base, "s3ss10n").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].provider, "email");
        assert_eq!(list[1].name, "rik@example.com");
        let req = rx.recv().unwrap();
        assert!(req.starts_with("GET /me/sign-in HTTP/1.1\r\n"), "{req}");
    }

    #[test]
    fn linking_an_address_sends_the_address_and_the_code() {
        let (base, rx) = serve(200, r#"{"methods": []}"#);
        link_email(&base, "s3ss10n", " ada@example.com ", "123 456").unwrap();
        let req = rx.recv().unwrap();
        assert!(
            req.starts_with("POST /me/sign-in/email/verify HTTP/1.1\r\n"),
            "{req}"
        );
        assert!(req.contains(r#""email":"ada@example.com""#), "{req}");
    }

    #[test]
    fn a_refused_link_says_why_and_a_wrong_code_is_not_a_sign_out() {
        let (base, _rx) = serve(
            409,
            r#"{"error": "that address signs in to another Arakun account; accounts are never joined, so remove it there first"}"#,
        );
        assert!(matches!(
            link_email(&base, "s", "a@b.co", "123456"),
            Err(Error::Refused(said)) if said.contains("never joined")
        ));
        let (base, _rx) = serve(
            401,
            r#"{"error": "the code is wrong or has run out; ask for a new one"}"#,
        );
        assert!(matches!(
            link_email(&base, "s", "a@b.co", "123456"),
            Err(Error::Refused(said)) if said.starts_with("the code is wrong")
        ));
        let (base, _rx) = serve(401, r#"{"error": "not signed in"}"#);
        assert_eq!(
            link_email(&base, "s", "a@b.co", "123456"),
            Err(Error::SignedOut)
        );
    }

    #[test]
    fn unlinking_names_the_provider_in_the_path() {
        let (base, rx) = serve(
            200,
            r#"{"methods": [{"provider": "email", "name": "a@b.co", "linked_at": 1}]}"#,
        );
        assert_eq!(unlink(&base, "s", "github").unwrap().len(), 1);
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("DELETE /me/sign-in/github HTTP/1.1\r\n")
        );
        assert!(unlink(&base, "s", "../me").is_err());
    }

    #[test]
    fn me_reads_the_plan_and_notices() {
        let (base, rx) = serve(
            200,
            r#"{"github_id": 7, "login": "rik", "flags": ["teams"], "plan": "free",
                "notices": [{"id": "n1", "text": "Maintenance tonight", "url": "https://arakun.dev/status"},
                            {"id": "n2", "text": "Welcome", "url": null}]}"#,
        );
        let me = me(&base, "s3ss10n").unwrap();
        assert_eq!(me.github_id, 7);
        assert_eq!(me.login, "rik");
        assert_eq!(me.flags, ["teams"]);
        assert_eq!(me.plan, "free");
        assert_eq!(
            me.notices,
            [
                Notice {
                    id: "n1".into(),
                    text: "Maintenance tonight".into(),
                    url: Some("https://arakun.dev/status".into()),
                },
                Notice {
                    id: "n2".into(),
                    text: "Welcome".into(),
                    url: None,
                },
            ]
        );
        let req = rx.recv().unwrap();
        assert!(req.starts_with("GET /me HTTP/1.1\r\n"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s3ss10n\r\n"),
            "{req}"
        );
    }

    #[test]
    fn a_401_is_signed_out() {
        let (base, _rx) = serve(401, r#"{"error": "not signed in"}"#);
        assert_eq!(me(&base, "old"), Err(Error::SignedOut));
        let (base, _rx) = serve(401, "");
        assert_eq!(machines(&base, "old"), Err(Error::SignedOut));
    }

    #[test]
    fn a_blocked_account_says_why() {
        let (base, _rx) = serve(403, r#"{"error": "blocked", "reason": "abuse"}"#);
        assert_eq!(machines(&base, "s"), Err(Error::Blocked("abuse".into())));
        let (base, _rx) = serve(403, r#"{"error": "forbidden"}"#);
        assert_eq!(
            machines(&base, "s"),
            Err(Error::Refused("forbidden".into()))
        );
    }

    #[test]
    fn other_answers_are_refused_with_the_servers_words() {
        let (base, _rx) = serve(404, r#"{"error": "not found"}"#);
        assert_eq!(
            sign_out_session(&base, "s", "abc"),
            Err(Error::Refused("not found".into()))
        );
        let (base, _rx) = serve(200, "<html>");
        assert!(matches!(me(&base, "s"), Err(Error::Refused(_))));
    }

    #[test]
    fn a_server_that_does_not_answer_is_unreachable() {
        // Bound, then closed: nothing listens there.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let base = format!("http://127.0.0.1:{port}");
        assert!(matches!(me(&base, "s"), Err(Error::Unreachable(_))));
    }

    #[test]
    fn machines_reads_a_row() {
        let (base, rx) = serve(
            200,
            r#"[{"label": "k3x9", "pub": "AAAA", "name": "studio", "kind": "server",
                 "online": true, "last_seen_at": 1800000000}]"#,
        );
        assert_eq!(
            machines(&base, "s").unwrap(),
            [Machine {
                label: "k3x9".into(),
                public: "AAAA".into(),
                name: "studio".into(),
                kind: "server".into(),
                online: true,
                last_seen_at: 1_800_000_000,
            }]
        );
        assert!(rx.recv().unwrap().starts_with("GET /machines HTTP/1.1\r\n"));
    }

    #[test]
    fn sessions_reads_a_row() {
        let (base, _rx) = serve(
            200,
            r#"[{"id": "0123", "name": "Pixel", "kind": "android", "created_at": 1,
                 "last_used_at": 2, "current": false}]"#,
        );
        assert_eq!(
            sessions(&base, "s").unwrap(),
            [SessionRow {
                id: "0123".into(),
                name: "Pixel".into(),
                kind: "android".into(),
                created_at: 1,
                last_used_at: 2,
                current: false,
            }]
        );
    }

    #[test]
    fn the_no_content_calls_use_their_routes() {
        let (base, rx) = serve(204, "");
        forget_machine(&base, "s", "k3x9").unwrap();
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("DELETE /machines/k3x9 HTTP/1.1\r\n")
        );
        let (base, rx) = serve(204, "");
        sign_out_session(&base, "s", "0123").unwrap();
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("DELETE /sessions/0123 HTTP/1.1\r\n")
        );
        let (base, rx) = serve(204, "");
        read_notice(&base, "s", "n1").unwrap();
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("POST /notices/n1/read HTTP/1.1\r\n")
        );
        let (base, rx) = serve(204, "");
        logout(&base, "s").unwrap();
        let got = rx.recv().unwrap();
        assert!(got.starts_with("POST /auth/logout HTTP/1.1\r\n"));
        // A chunked empty body leaves its end marker unread by a server that answers
        // at once, and closing on it resets the connection.
        assert!(got.contains("content-length: 0\r\n"), "{got}");
        assert!(!got.contains("transfer-encoding"), "{got}");
    }

    #[test]
    fn a_machine_the_account_does_not_list_is_removed_all_the_same() {
        let (base, _rx) = serve(404, r#"{"error": "no such machine"}"#);
        assert_eq!(forget_machine(&base, "s", "k3x9"), Ok(()));
        let (base, _rx) = serve(404, r#"{"error": "no such machine"}"#);
        assert_eq!(remove_machine(&base, "s", "k3x9"), Ok(false));
        let (base, _rx) = serve(204, "");
        assert_eq!(remove_machine(&base, "s", "k3x9"), Ok(true));
        let (base, _rx) = serve(401, r#"{"error": "not signed in"}"#);
        assert_eq!(forget_machine(&base, "s", "k3x9"), Err(Error::SignedOut));
    }

    #[test]
    fn sign_in_sends_the_name_and_kind() {
        let (base, rx) = serve(
            200,
            r#"{"session": "tok", "session_id": "0123", "expires_at": 1800000000,
                "github_id": 2, "login": "b", "flags": ["teams"], "plan": "free"}"#,
        );
        let signed = sign_in(&base, &token(), "studio", "app").unwrap();
        assert_eq!(
            signed,
            SignedIn {
                session: "tok".into(),
                session_id: "0123".into(),
                github_id: 2,
                login: "b".into(),
                flags: vec!["teams".into()],
                plan: "free".into(),
            }
        );
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /auth/github HTTP/1.1\r\n"), "{req}");
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({ "access_token": "gho_x", "name": "studio", "kind": "app" })
        );
    }

    #[test]
    fn asks_for_an_email_code_with_the_address_trimmed() {
        let (base, rx) = serve(200, r#"{"sent": true, "expires_in": 600}"#);
        assert_eq!(send_email_code(&base, " ada@example.com "), Ok(()));
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /auth/email HTTP/1.1\r\n"), "{req}");
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({ "email": "ada@example.com" }));

        let (base, _rx) = serve(
            429,
            r#"{"error": "too many codes for this address, try again in an hour"}"#,
        );
        assert_eq!(
            send_email_code(&base, "ada@example.com"),
            Err(Error::Refused(
                "too many codes for this address, try again in an hour".into()
            ))
        );
    }

    #[test]
    fn signs_in_with_an_email_code_and_says_when_it_is_wrong() {
        let (base, rx) = serve(
            200,
            r#"{"session": "tok", "session_id": "0123", "expires_at": 1800000000, "account_id": 5000000000,
                "github_id": 5000000000, "login": "ada@example.com", "flags": [], "plan": "free"}"#,
        );
        let signed =
            sign_in_with_code(&base, "ada@example.com", " 123456 ", "studio", "app").unwrap();
        assert_eq!(signed.login, "ada@example.com");
        assert_eq!(signed.github_id, 5_000_000_000);
        let req = rx.recv().unwrap();
        assert!(
            req.starts_with("POST /auth/email/verify HTTP/1.1\r\n"),
            "{req}"
        );
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({ "email": "ada@example.com", "code": "123456", "name": "studio", "kind": "app" })
        );

        let (base, _rx) = serve(
            401,
            r#"{"error": "the code is wrong or has run out; ask for a new one"}"#,
        );
        assert_eq!(
            sign_in_with_code(&base, "ada@example.com", "000000", "studio", "app"),
            Err(Error::Refused(
                "the code is wrong or has run out; ask for a new one".into()
            ))
        );
    }

    #[test]
    fn asking_for_cloud_access_sends_the_reason_only_when_given() {
        let answer =
            r#"{"status": "pending", "requested_at": 5, "decided_at": null, "retry_at": null}"#;
        let (base, rx) = serve(201, answer);
        let access = ask_cloud_access(&base, "s", " long refactors ", None).unwrap();
        assert_eq!(access.status, "pending");
        assert_eq!(access.requested_at, Some(5));
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /cloud/access HTTP/1.1\r\n"), "{req}");
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({ "reason": "long refactors" }));

        let (base, rx) = serve(201, answer);
        ask_cloud_access(&base, "s", "", None).unwrap();
        assert!(rx.recv().unwrap().contains("content-length: 0\r\n"));
    }

    #[test]
    fn asking_for_cloud_access_agrees_to_the_terms_the_service_named() {
        let access: CloudAccess = serde_json::from_str(
            r#"{"status": "none", "requested_at": null, "decided_at": null, "retry_at": null, "github": true, "terms": "2026-12-03"}"#,
        )
        .unwrap();
        assert_eq!(access.terms.as_deref(), Some("2026-12-03"));
        let answer = r#"{"status": "pending", "requested_at": 5, "terms": "2026-12-03"}"#;
        let (base, rx) = serve(201, answer);
        ask_cloud_access(&base, "s", "", access.terms.as_deref()).unwrap();
        let req = rx.recv().unwrap();
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({ "terms": "2026-12-03" }));
    }

    #[test]
    fn teams_access_is_asked_on_its_own_path() {
        let answer = r#"{"status": "pending", "requested_at": 5, "decided_at": null, "retry_at": null, "github": true}"#;
        let (base, rx) = serve(201, answer);
        assert_eq!(ask_teams_access(&base, "s", "").unwrap().status, "pending");
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("POST /teams/access HTTP/1.1\r\n")
        );
        let (base, rx) = serve(200, answer);
        assert_eq!(teams_access(&base, "s").unwrap().requested_at, Some(5));
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("GET /teams/access HTTP/1.1\r\n")
        );
    }

    #[test]
    fn sharing_an_artifact_sends_the_page_and_its_title() {
        let answer = r#"{"id": "abcdefghijklmnopqrstuvwx", "url": "https://artifacts.arakun.dev/abcdefghijklmnopqrstuvwx", "title": "Café plan", "size": 9, "created_at": 5}"#;
        let (base, rx) = serve(201, answer);
        let share = share_artifact(&base, "s", "Café plan", b"<h1>x</h1>".to_vec()).unwrap();
        assert_eq!(
            share.url,
            "https://artifacts.arakun.dev/abcdefghijklmnopqrstuvwx"
        );
        let req = rx.recv().unwrap();
        assert!(
            req.starts_with("POST /artifacts/shares?title=Caf%C3%A9%20plan HTTP/1.1\r\n"),
            "{req}"
        );
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s\r\n")
        );
        assert!(req.ends_with("\r\n\r\n<h1>x</h1>"), "{req}");
    }

    #[test]
    fn sharing_without_access_says_so_and_a_large_page_is_not_sent() {
        let (base, _rx) = serve(403, r#"{"error": "access required"}"#);
        let refused = share_artifact(&base, "s", "x", b"x".to_vec()).unwrap_err();
        assert!(needs_artifacts_access(&refused));
        assert!(!needs_artifacts_access(&Error::Refused("other".into())));

        // No server at this address: a call would be Unreachable.
        let big = vec![b'x'; ARTIFACT_SHARE_MAX + 1];
        let e = share_artifact("http://127.0.0.1:9", "s", "x", big).unwrap_err();
        assert!(matches!(e, Error::Refused(m) if m.contains("10 MB")));
    }

    #[test]
    fn a_lost_answer_is_told_from_a_refusal_and_its_share_is_found() {
        assert!(share_answer_lost(&Error::Unreachable("timed out".into())));
        assert!(share_answer_lost(&unreadable()));
        assert!(!share_answer_lost(&Error::Refused("internal error".into())));
        assert!(!share_answer_lost(&Error::SignedOut));

        let answer = r#"{"shares": [
            {"id": "old", "url": "https://a/old", "title": "x", "size": 10, "created_at": 100},
            {"id": "new", "url": "https://a/new", "title": "x", "size": 10, "created_at": 5000},
            {"id": "big", "url": "https://a/big", "title": "x", "size": 99, "created_at": 5001}
        ], "limit": 100}"#;
        let (base, rx) = serve(200, answer);
        let shares = artifact_shares(&base, "s").unwrap();
        assert!(rx.recv().unwrap().starts_with("GET /artifacts/shares "));
        assert_eq!(shares.len(), 3);
        // The one of this size made since the upload began, clocks apart or not.
        assert_eq!(
            find_share(&shares, 10, 5100).map(|s| s.id.as_str()),
            Some("new")
        );
        assert_eq!(
            find_share(&shares, 10, 400).map(|s| s.id.as_str()),
            Some("new")
        );
        // An older share of the same size is not this upload.
        assert!(find_share(&shares, 10, 6000).is_none());
        assert!(find_share(&shares, 11, 5000).is_none());
    }

    #[test]
    fn unsharing_names_the_share_in_the_path() {
        let (base, rx) = serve(204, "");
        unshare_artifact(&base, "s", "abcdefghijklmnopqrstuvwx").unwrap();
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("DELETE /artifacts/shares/abcdefghijklmnopqrstuvwx HTTP/1.1\r\n")
        );
        assert!(unshare_artifact("http://127.0.0.1:9", "s", "../me").is_err());
        let (base, rx) = serve(200, r#"{"status": "none"}"#);
        assert_eq!(artifacts_access(&base, "s").unwrap().status, "none");
        assert!(rx.recv().unwrap().starts_with("GET /artifacts/access "));
    }

    #[test]
    fn a_missing_github_account_is_its_own_error() {
        let (base, _rx) = serve(
            200,
            r#"{"status": "none", "requested_at": null, "decided_at": null, "retry_at": null, "github": false}"#,
        );
        assert!(!cloud_access(&base, "s").unwrap().github);
        // A service from before the rule says nothing: nothing is missing.
        let (base, _rx) = serve(200, r#"{"status": "none"}"#);
        assert!(cloud_access(&base, "s").unwrap().github);

        let refused = r#"{"error": "github required"}"#;
        let (base, _rx) = serve(403, refused);
        assert_eq!(
            ask_cloud_access(&base, "s", "", None),
            Err(Error::NeedsGitHub)
        );
        let (base, _rx) = serve(403, refused);
        assert_eq!(make_cloud_machine(&base, "s"), Err(Error::NeedsGitHub));
        let (base, _rx) = serve(403, refused);
        assert_eq!(
            linear_link(&base, "s", "lin_api_x"),
            Err(Error::NeedsGitHub)
        );
    }

    #[test]
    fn github_is_connected_or_not_or_unknown_to_the_service() {
        let (base, rx) = serve(200, r#"{"connected": true}"#);
        assert_eq!(cloud_github(&base, "s"), Ok(Some(true)));
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("GET /cloud/github HTTP/1.1\r\n")
        );
        let (base, _rx) = serve(200, r#"{"connected": false}"#);
        assert_eq!(cloud_github(&base, "s"), Ok(Some(false)));
        for status in [404, 503] {
            let (base, _rx) = serve(status, r#"{"error": "not found"}"#);
            assert_eq!(cloud_github(&base, "s"), Ok(None));
        }
        // GitHub did not answer the service: that is not "not connected".
        let (base, _rx) = serve(502, r#"{"error": "could not reach GitHub"}"#);
        assert!(cloud_github(&base, "s").is_err());
    }

    #[test]
    fn the_link_that_connects_github_leads_to_github_only() {
        let (base, rx) = serve(
            200,
            r#"{"url": "https://github.com/apps/arakun-cloud/installations/new?state=x"}"#,
        );
        assert_eq!(
            cloud_github_link(&base, "s").as_deref(),
            Ok("https://github.com/apps/arakun-cloud/installations/new?state=x")
        );
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("POST /cloud/github/connect HTTP/1.1\r\n")
        );
        for body in [
            r#"{"url": "file:///etc/passwd"}"#,
            r#"{"url": "https://github.com.example.com/"}"#,
        ] {
            let (base, _rx) = serve(200, body);
            assert!(cloud_github_link(&base, "s").is_err());
        }
    }

    #[test]
    fn cloud_machines_are_none_where_not_set_up_or_not_allowed() {
        let (base, rx) = serve(
            200,
            r#"[{"label": "abcdefghijklmnop", "name": "Cloud", "running": false, "snapshot": true,
                 "last_active": null, "task_ms": 7200000, "stopped": "task_cap"}]"#,
        );
        let list = cloud_machines(&base, "s").unwrap().unwrap();
        assert_eq!(list[0].stopped.as_deref(), Some("task_cap"));
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("GET /cloud/machines HTTP/1.1\r\n")
        );

        let (base, _rx) = serve(503, r#"{"error": "cloud machines are not set up here"}"#);
        assert_eq!(cloud_machines(&base, "s"), Ok(None));
        let (base, _rx) = serve(403, r#"{"error": "this account has no access"}"#);
        assert_eq!(cloud_machines(&base, "s"), Ok(None));
        let (base, _rx) = serve(403, r#"{"error": "blocked", "reason": "spam"}"#);
        assert_eq!(
            cloud_machines(&base, "s"),
            Err(Error::Blocked("spam".into()))
        );
    }

    #[test]
    fn a_cloud_machine_is_woken_stopped_and_removed_at_its_own_path() {
        for (act_on, line) in [
            (
                CloudAct::Wake,
                "POST /cloud/machines/abcdefghijklmnop/wake ",
            ),
            (
                CloudAct::Sleep,
                "POST /cloud/machines/abcdefghijklmnop/sleep ",
            ),
            (CloudAct::Remove, "DELETE /cloud/machines/abcdefghijklmnop "),
        ] {
            let (base, rx) = serve(204, "");
            cloud_machine_act(&base, "s", "abcdefghijklmnop", act_on).unwrap();
            assert!(rx.recv().unwrap().starts_with(line));
        }
        let (base, _rx) = serve(
            403,
            r#"{"error": "This account used its 20 hours of cloud time for this month.", "limit": "allowance_used"}"#,
        );
        assert_eq!(
            cloud_machine_act(&base, "s", "abcdefghijklmnop", CloudAct::Wake),
            Err(Error::Refused(
                "This account used its 20 hours of cloud time for this month.".into()
            ))
        );
        assert!(cloud_machine_act(&base, "s", "../admin", CloudAct::Remove).is_err());
    }

    #[test]
    fn a_wake_or_a_sleep_waits_for_the_service_longer_than_other_calls() {
        // The service answers a wake once the container is up, which takes
        // minutes: the agent's 20 s gave up on a wake that worked.
        assert_eq!(act_wait(CloudAct::Wake), Some(CLOUD_ACT_WAIT));
        assert_eq!(act_wait(CloudAct::Sleep), Some(CLOUD_ACT_WAIT));
        assert!(CLOUD_ACT_WAIT >= Duration::from_secs(120));
        assert_eq!(act_wait(CloudAct::Remove), None);

        // The longer wait is the request's own: an answer still comes back.
        let (base, rx) = serve(204, "");
        let sent = send_within(
            &base,
            "POST",
            "/x",
            Some("s"),
            None,
            SMALL_LIMIT,
            Some(Duration::from_secs(1)),
        );
        assert_eq!(sent, Ok((204, String::new())));
        assert!(rx.recv().unwrap().starts_with("POST /x "));
        // A wait shorter than the answer gives up.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let silent = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_secs(2));
            drop(s);
        });
        let started = Instant::now();
        let sent = send_within(
            &base,
            "POST",
            "/x",
            Some("s"),
            None,
            SMALL_LIMIT,
            Some(Duration::from_millis(300)),
        );
        assert!(matches!(sent, Err(Error::Unreachable(_))), "{sent:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
        silent.join().unwrap();
    }

    #[test]
    fn the_cloud_usage_says_how_many_environments_the_plan_gives() {
        let usage = |extra: &str| -> CloudUsage {
            serde_json::from_str(&format!(
                r#"{{"allowance_ms": 72000000, "left_ms": 0, "task_cap_ms": 7200000{extra}}}"#
            ))
            .unwrap()
        };
        assert_eq!(usage("").max_machines, None);
        assert_eq!(usage(r#", "max_machines": 3"#).max_machines, Some(3));
    }

    #[test]
    fn a_cloud_environment_is_given_its_secrets_with_their_values() {
        let answer = r#"{"keychain": {"state": "unlocked", "secrets": [{"name": "Key a", "variable": "STRIPE_API_KEY", "hosts": ["api.example.com"]}], "at": 7}, "applied": true}"#;
        let (base, rx) = serve(200, answer);
        let mut c = crate::keychain::Contents::default();
        let draft = crate::keychain::Draft {
            id: "a".into(),
            name: "Key a".into(),
            variable: "STRIPE_API_KEY".into(),
            hosts: vec!["api.example.com".into()],
            value: Some("value-a".into()),
            cloud: crate::keychain::Cloud::Every,
            computers: true,
            was: None,
        };
        c.apply(&crate::keychain::Change::Save(draft), 1).unwrap();
        let label = "abcdefghijklmnop";
        let got = give_cloud_keychain(&base, "s", label, &c.for_cloud(label)).unwrap();
        assert_eq!(got.state, Lock::Unlocked);
        assert_eq!(got.at, Some(7));
        let sent = rx.recv().unwrap();
        assert!(sent.starts_with("PUT /cloud/machines/abcdefghijklmnop/keychain "));
        let body: serde_json::Value =
            serde_json::from_str(sent.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"secrets": [{
                "name": "Key a",
                "variable": "STRIPE_API_KEY",
                "hosts": ["api.example.com"],
                "value": "value-a",
            }]})
        );
        // Asleep and never unlocked: the service says what to do.
        let (base, _rx) = serve(
            409,
            r#"{"error": "wake the cloud environment first", "reason": "asleep"}"#,
        );
        assert_eq!(
            give_cloud_keychain(&base, "s", label, &[]),
            Err(Error::Refused("wake the cloud environment first".into()))
        );
    }

    #[test]
    fn making_a_cloud_machine_past_the_plans_count_says_why() {
        let said = "This account has 3 cloud environments, the most it may have. Remove one to make another.";
        let (base, _rx) = serve(
            403,
            format!(r#"{{"error": "{said}", "max_machines": 3}}"#).leak(),
        );
        assert_eq!(
            make_cloud_machine(&base, "s"),
            Err(Error::Refused(said.into()))
        );
    }

    #[test]
    fn a_cloud_machine_tells_no_run_limit_from_one_not_said() {
        let machine = |extra: &str| -> CloudMachine {
            serde_json::from_str(&format!(
                r#"{{"label": "abcdefghijklmnop", "name": "Cloud", "running": true{extra}}}"#
            ))
            .unwrap()
        };
        let old = machine("");
        assert_eq!(old.run_limit_minutes, None);
        assert!(!old.run_limit_default);
        let none = machine(r#", "run_limit_minutes": null, "run_limit_default": false"#);
        assert_eq!(none.run_limit_minutes, Some(None));
        let plan = machine(r#", "run_limit_minutes": 120, "run_limit_default": true"#);
        assert_eq!(plan.run_limit_minutes, Some(Some(120)));
        assert!(plan.run_limit_default);
        // A service from before the 30 days were told has lost no disk.
        assert!(!old.disk_gone);
        assert!(machine(r#", "snapshot": false, "disk_gone": true"#).disk_gone);
    }

    #[test]
    fn a_cloud_machine_says_where_its_start_failed_and_why_its_install_did() {
        let machine = |extra: &str| -> CloudMachine {
            serde_json::from_str(&format!(
                r#"{{"label": "abcdefghijklmnop", "name": "Cloud", "running": false{extra}}}"#
            ))
            .unwrap()
        };
        // A service from before says neither.
        let old = machine("");
        assert_eq!(old.start_failed, None);
        assert_eq!(old.update_error, None);
        assert!(!old.installing);
        assert!(machine(r#", "installing": true"#).installing);
        assert_eq!(old.keychain, None);
        let lock = |word: &str| machine(&format!(r#", "keychain": "{word}""#)).keychain;
        assert_eq!(lock("locked"), Some(Lock::Locked));
        assert_eq!(lock("unlocked"), Some(Lock::Unlocked));
        assert_eq!(lock("update"), Some(Lock::Update));
        let none = machine(r#", "start_failed": null, "update_error": null"#);
        assert_eq!(none.start_failed, None);
        let failed = machine(
            r#", "start_failed": {"step": "install", "reason": "exited", "at": 1800000000000}, "update_error": "could not download arakun-server v1.2.3""#,
        );
        assert_eq!(
            failed.start_failed,
            Some(StartFailed {
                step: "install".into(),
                reason: "exited".into(),
            })
        );
        assert_eq!(
            failed.update_error.as_deref(),
            Some("could not download arakun-server v1.2.3")
        );
    }

    #[test]
    fn checkpoints_are_read_and_a_service_without_them_has_none() {
        let label = "abcdefghijklmnop";
        let (base, rx) = serve(
            200,
            r#"{"checkpoints": [{"id": "a-1", "name": "Login works", "at": 5000, "size": 73},
                {"id": "b-2", "name": null, "at": 6000, "size": 71}], "max": 5}"#,
        );
        let list = cloud_checkpoints(&base, "s", label).unwrap().unwrap();
        assert_eq!(list.max, 5);
        assert_eq!(list.checkpoints[0].name.as_deref(), Some("Login works"));
        assert_eq!(list.checkpoints[1].name, None);
        let req = rx.recv().unwrap();
        assert!(req.starts_with("GET /cloud/machines/abcdefghijklmnop/checkpoints HTTP/1.1\r\n"));
        for status in [404, 503] {
            let (base, _rx) = serve(status, r#"{"error": "not found"}"#);
            assert_eq!(cloud_checkpoints(&base, "s", label), Ok(None));
            let (base, _rx) = serve(status, r#"{"error": "not found"}"#);
            assert_eq!(cloud_hosts(&base, "s", label), Ok(None));
        }
        // Any other failure does not say that there are none.
        let (base, _rx) = serve(500, "");
        assert!(cloud_checkpoints(&base, "s", label).is_err());
    }

    #[test]
    fn checkpoint_calls_go_to_their_environment_and_say_why_not() {
        let label = "abcdefghijklmnop";
        let head = |rx: Receiver<String>| {
            let req = rx.recv().unwrap();
            let line = req.lines().next().unwrap().to_string();
            (line, req.split("\r\n\r\n").nth(1).unwrap().to_string())
        };
        let (base, rx) = serve(201, "{}");
        save_cloud_checkpoint(&base, "s", label, "Login works").unwrap();
        let (line, body) = head(rx);
        assert_eq!(
            line,
            "POST /cloud/machines/abcdefghijklmnop/checkpoints HTTP/1.1"
        );
        assert_eq!(body, r#"{"name":"Login works"}"#);
        let (base, rx) = serve(200, "{}");
        restore_cloud_checkpoint(&base, "s", label, "a-1").unwrap();
        assert_eq!(
            head(rx).0,
            "POST /cloud/machines/abcdefghijklmnop/checkpoints/a-1/restore HTTP/1.1"
        );
        let (base, rx) = serve(200, "{}");
        remove_cloud_checkpoint(&base, "s", label, "a-1").unwrap();
        assert_eq!(
            head(rx).0,
            "DELETE /cloud/machines/abcdefghijklmnop/checkpoints/a-1 HTTP/1.1"
        );
        let (base, rx) = serve(
            201,
            r#"{"label": "ponmlkjihgfedcba", "name": "Cloud 2", "running": false}"#,
        );
        let made = fork_cloud_machine(&base, "s", label, "a-1").unwrap();
        assert_eq!(made.label, "ponmlkjihgfedcba");
        let (line, body) = head(rx);
        assert_eq!(line, "POST /cloud/machines HTTP/1.1");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["from"]["label"], label);
        assert_eq!(body["from"]["checkpoint"], "a-1");
        let (base, _rx) = serve(409, r#"{"error": "An agent is working."}"#);
        assert_eq!(
            save_cloud_checkpoint(&base, "s", label, "x"),
            Err(Error::Refused("An agent is working.".into()))
        );
    }

    #[test]
    fn hosts_are_set_and_a_preview_link_is_only_a_web_page() {
        let label = "abcdefghijklmnop";
        let (base, rx) = serve(
            200,
            r#"{"hosts": ["api.stripe.com"], "always": ["github.com"]}"#,
        );
        let set = set_cloud_hosts(&base, "s", label, Some(&["api.stripe.com".into()])).unwrap();
        assert_eq!(set.hosts, Some(vec!["api.stripe.com".into()]));
        assert!(
            rx.recv()
                .unwrap()
                .ends_with(r#"{"hosts":["api.stripe.com"]}"#)
        );
        let (base, rx) = serve(200, r#"{"hosts": null, "always": []}"#);
        assert_eq!(
            set_cloud_hosts(&base, "s", label, None).unwrap().hosts,
            None
        );
        assert!(rx.recv().unwrap().ends_with(r#"{"hosts":null}"#));

        let (base, rx) = serve(200, r#"{"url": "https://5173-abc.preview.example/?t=1"}"#);
        assert_eq!(
            cloud_preview(&base, "s", label, 5173).unwrap(),
            "https://5173-abc.preview.example/?t=1"
        );
        assert!(rx.recv().unwrap().ends_with(r#"{"port":5173}"#));
        let (base, _rx) = serve(200, r#"{"url": "file:///etc/passwd"}"#);
        assert!(cloud_preview(&base, "s", label, 5173).is_err());
    }

    #[test]
    fn a_size_is_put_at_its_machine_and_one_not_known_still_reads() {
        let (base, rx) = serve(
            200,
            r#"{"label": "abcdefghijklmnop", "name": "Cloud", "running": true, "size": "xlarge", "running_size": "standard"}"#,
        );
        let m = set_cloud_size(&base, "s", "abcdefghijklmnop", CloudSize::Xlarge).unwrap();
        assert_eq!(m.size, Some(CloudSize::Xlarge));
        assert_eq!(m.running_size, Some(CloudSize::Standard));
        let req = rx.recv().unwrap();
        assert!(
            req.starts_with("PUT /cloud/machines/abcdefghijklmnop/size HTTP/1.1\r\n"),
            "{req}"
        );
        assert!(req.ends_with(r#"{"size":"xlarge"}"#), "{req}");
        assert!(set_cloud_size(&base, "s", "../admin", CloudSize::Large).is_err());

        let read = |rest: &str| -> CloudMachine {
            let text = format!(r#"{{"label": "a", "name": "Cloud", "running": false{rest}}}"#);
            serde_json::from_str(&text).unwrap()
        };
        assert_eq!(read("").size, None);
        let newer = read(r#", "size": "huge", "running_size": null"#);
        assert_eq!(newer.size, Some(CloudSize::Other));
        assert_eq!(newer.running_size, None);
    }

    #[test]
    fn a_run_limit_is_put_at_its_machine_and_answers_its_state() {
        for (minutes, sent) in [
            (Some(240), serde_json::json!({ "minutes": 240 })),
            (None, serde_json::json!({ "minutes": null })),
        ] {
            let answer = serde_json::json!({
                "label": "abcdefghijklmnop", "name": "Cloud", "running": false,
                "run_limit_minutes": minutes, "run_limit_default": false,
            });
            let (base, rx) = serve(200, answer.to_string().leak());
            let m = set_cloud_run_limit(&base, "s", "abcdefghijklmnop", minutes).unwrap();
            assert_eq!(m.run_limit_minutes, Some(minutes));
            let req = rx.recv().unwrap();
            assert!(
                req.starts_with("PUT /cloud/machines/abcdefghijklmnop/run-limit HTTP/1.1\r\n"),
                "{req}"
            );
            let body: serde_json::Value =
                serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body, sent);
        }
        let (base, _rx) = serve(400, r#"{"error": "expected a run limit"}"#);
        assert!(set_cloud_run_limit(&base, "s", "abcdefghijklmnop", Some(30)).is_err());
        assert!(set_cloud_run_limit(&base, "s", "../admin", None).is_err());
    }

    #[test]
    fn joining_a_beta_sends_the_email_only_when_given() {
        let answer = r#"{"status": "pending", "email": "me@icloud.com", "requested_at": 1, "decided_at": null, "retry_at": null}"#;
        let (base, rx) = serve(201, answer);
        let signup = join_beta(&base, "s", BetaPlatform::Ios, " me@icloud.com ").unwrap();
        assert_eq!(signup.status, "pending");
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /beta/ios HTTP/1.1\r\n"), "{req}");
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({ "email": "me@icloud.com" }));

        let (base, rx) = serve(201, answer);
        join_beta(&base, "s", BetaPlatform::Android, "  ").unwrap();
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /beta/android HTTP/1.1\r\n"), "{req}");
        // No email, no body: an empty POST goes out with a zero length.
        assert!(req.contains("content-length: 0\r\n"), "{req}");

        let (base, _rx) = serve(
            409,
            r#"{"error": "declined recently", "status": "declined"}"#,
        );
        assert_eq!(
            join_beta(&base, "s", BetaPlatform::Ios, ""),
            Err(Error::Refused("declined recently".into()))
        );
    }

    #[test]
    fn the_beta_sign_ups_are_read() {
        let body = r#"{"email": null,
            "ios": {"status": "none", "email": null, "requested_at": null, "decided_at": null, "retry_at": null},
            "android": {"status": "declined", "email": "a@b.co", "requested_at": 1, "decided_at": 2, "retry_at": 3}}"#;
        let (base, _rx) = serve(200, body);
        let all = beta(&base, "s").unwrap();
        assert_eq!(all.email, None);
        assert_eq!(all.ios.status, "none");
        assert_eq!(all.android.retry_at, Some(3));
    }

    #[test]
    fn a_label_or_id_that_could_leave_its_path_is_refused_unsent() {
        let (base, rx) = serve(204, "");
        for bad in [
            "../sessions/x",
            "",
            "a/b",
            "a b",
            "%2e%2e",
            &"a".repeat(129),
        ] {
            for call in [
                forget_machine(&base, "s", bad),
                sign_out_session(&base, "s", bad),
                read_notice(&base, "s", bad),
            ] {
                assert!(matches!(call, Err(Error::Refused(_))), "{bad}: {call:?}");
            }
        }
        // Nothing reached the server; the next request is the first it sees.
        forget_machine(&base, "s", &format!("A-z_0{}", "9".repeat(123))).unwrap();
        assert!(rx.recv().unwrap().starts_with("DELETE /machines/A-z_09"));
    }

    #[test]
    fn a_token_github_did_not_accept_is_not_a_stale_session() {
        let (base, _rx) = serve(401, r#"{"error": "invalid token"}"#);
        let refused = sign_in(&base, &token(), "studio", "app");
        assert_eq!(
            refused,
            Err(Error::Refused(
                "GitHub did not accept the sign-in. Try again.".into()
            ))
        );
    }

    #[test]
    fn the_client_id_comes_from_the_server() {
        let (base, rx) = serve(200, r#"{"github_client_id": "Ov23abc"}"#);
        assert_eq!(client_id(&base).unwrap(), "Ov23abc");
        assert!(
            rx.recv()
                .unwrap()
                .starts_with("GET /auth/config HTTP/1.1\r\n")
        );
        let (base, _rx) = serve(200, r#"{"github_client_id": null}"#);
        assert!(matches!(client_id(&base), Err(Error::Refused(_))));
    }

    fn token() -> GitHubProof {
        GitHubProof::Token("gho_x".into())
    }

    #[test]
    fn a_server_says_whether_it_can_sign_in_in_the_browser() {
        let (base, _rx) = serve(
            200,
            r#"{"github_client_id": "Ov23abc", "github_callback": "https://a.example/auth/github/callback"}"#,
        );
        assert_eq!(
            browser_sign_in(&base),
            Ok(Some(BrowserSignIn {
                client_id: "Ov23abc".into(),
                callback: "https://a.example/auth/github/callback".into(),
            }))
        );
        // An older server, and one without the client secret.
        for body in [
            r#"{"github_client_id": "Ov23abc"}"#,
            r#"{"github_client_id": "Ov23abc", "github_callback": null}"#,
        ] {
            let (base, _rx) = serve(200, body);
            assert_eq!(browser_sign_in(&base), Ok(None), "{body}");
        }
    }

    #[test]
    fn a_code_from_the_browser_goes_with_its_verifier() {
        let proof = GitHubProof::Code {
            code: "c0de".into(),
            verifier: "ver1fier".into(),
        };
        let sent = |rx: Receiver<String>| -> serde_json::Value {
            let request = rx.recv().unwrap();
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
        };
        let (base, rx) = serve(
            200,
            r#"{"session": "s", "session_id": "i", "github_id": 1, "login": "octocat"}"#,
        );
        assert_eq!(
            sign_in(&base, &proof, "studio", "app").unwrap().login,
            "octocat"
        );
        assert_eq!(
            sent(rx),
            serde_json::json!({"code": "c0de", "code_verifier": "ver1fier", "name": "studio", "kind": "app"})
        );
        let (base, rx) = serve(200, r#"{"methods": []}"#);
        assert_eq!(link_github(&base, "s", &proof), Ok(vec![]));
        assert_eq!(
            sent(rx),
            serde_json::json!({"code": "c0de", "code_verifier": "ver1fier"})
        );
        assert!(!format!("{proof:?}").contains("c0de"));
    }

    #[test]
    fn a_session_never_goes_over_plain_http_to_another_host() {
        // Refused before any request: nothing listens there.
        for call in [
            me("http://arakun.example", "s").map(|_| ()),
            logout("http://arakun.example", "s"),
            sign_in("http://arakun.example", &token(), "n", "app").map(|_| ()),
        ] {
            assert!(matches!(call, Err(Error::Refused(_))), "{call:?}");
        }
    }

    #[test]
    fn url_defaults_and_overrides() {
        assert_eq!(base_url_from(None).unwrap(), DEFAULT_URL);
        assert_eq!(base_url_from(Some("  ".into())).unwrap(), DEFAULT_URL);
        assert_eq!(
            base_url_from(Some("https://teams.example.dev/".into())).unwrap(),
            "https://teams.example.dev"
        );
        assert_eq!(
            base_url_from(Some("http://localhost:8787".into())).unwrap(),
            "http://localhost:8787"
        );
        assert!(base_url_from(Some("http://teams.example.dev".into())).is_err());
        assert!(base_url_from(Some("teams.example.dev".into())).is_err());
    }

    #[test]
    fn only_this_machine_is_local_http() {
        assert!(local_http("http://localhost:8787"));
        assert!(local_http("http://127.0.0.1"));
        assert!(local_http("http://[::1]:8787/x"));
        assert!(!local_http("https://localhost"));
        assert!(!local_http("http://localhost.example.com"));
        assert!(!local_http("http://user@localhost"));
        assert!(!local_http("http://[::1]x"));
    }

    #[test]
    fn only_a_local_http_server_skips_the_proxy() {
        let direct = http_for("http://localhost:8787");
        assert!(std::ptr::eq(direct, http_for("http://127.0.0.1:8787")));
        assert!(!std::ptr::eq(direct, http()));
        assert!(std::ptr::eq(http_for(DEFAULT_URL), http()));
    }

    #[test]
    fn tries_ipv4_before_ipv6_keeping_each_order() {
        let mut addrs: Vec<std::net::SocketAddr> = [
            "[2606:4700::1]:443",
            "104.18.22.18:443",
            "[2606:4700::2]:443",
            "104.18.23.18:443",
        ]
        .iter()
        .map(|a| a.parse().unwrap())
        .collect();
        ipv4_first(&mut addrs);
        let got: Vec<String> = addrs.iter().map(ToString::to_string).collect();
        assert_eq!(
            got,
            [
                "104.18.22.18:443",
                "104.18.23.18:443",
                "[2606:4700::1]:443",
                "[2606:4700::2]:443"
            ]
        );
    }

    fn answer(json: &str) -> TokenAnswer {
        serde_json::from_str(json).unwrap()
    }

    const FIVE: Duration = Duration::from_secs(5);

    #[test]
    fn a_debug_print_never_shows_a_secret() {
        let signed: SignedIn = serde_json::from_str(
            r#"{"session":"sess_secret","session_id":"sid","github_id":7,"login":"ann"}"#,
        )
        .unwrap();
        let code = DeviceCode {
            user_code: "ABCD-1234".into(),
            verification_uri: "https://github.com/login/device".into(),
            device_code: "dev_secret".into(),
            interval: FIVE,
            expires_in: Duration::from_secs(900),
        };
        let token = answer(r#"{"access_token": "gho_secret"}"#);
        let printed = format!(
            "{signed:?} {code:?} {token:?} {:?} {:?}",
            Poll::Token("gho_secret".into()),
            Ok::<_, Error>(signed.clone()),
        );
        assert!(!printed.contains("secret"), "{printed}");
        // What is not secret still shows, so a failed assertion says something.
        assert!(printed.contains("ann") && printed.contains("ABCD-1234"));
        assert_eq!(format!("{:?}", Poll::Wait(FIVE)), "Wait(5s)");
    }

    #[test]
    fn a_device_flow_given_up_is_forgotten_once_its_code_ran_out() {
        let now = Instant::now();
        let mut extra = HashMap::new();
        extra.insert("gone".to_string(), (FIVE, now));
        extra.insert("live".to_string(), (FIVE, now + FIVE));
        forget_expired(&mut extra, now);
        assert_eq!(extra.keys().collect::<Vec<_>>(), ["live"]);
    }

    #[test]
    fn pending_waits_at_the_same_pace() {
        let a = answer(r#"{"error": "authorization_pending"}"#);
        assert_eq!(next_poll(&a, FIVE), Poll::Wait(FIVE));
    }

    #[test]
    fn slow_down_adds_five_seconds() {
        let secs = Duration::from_secs;
        let a = answer(r#"{"error": "slow_down"}"#);
        assert_eq!(next_poll(&a, FIVE), Poll::Wait(secs(10)));
        // GitHub's own interval wins when it asks for more.
        let a = answer(r#"{"error": "slow_down", "interval": 15}"#);
        assert_eq!(next_poll(&a, FIVE), Poll::Wait(secs(15)));
        let a = answer(r#"{"error": "slow_down", "interval": 3}"#);
        assert_eq!(next_poll(&a, secs(10)), Poll::Wait(secs(15)));
    }

    #[test]
    fn a_token_ends_the_flow() {
        let a = answer(r#"{"access_token": "gho_x", "token_type": "bearer", "scope": ""}"#);
        assert_eq!(next_poll(&a, FIVE), Poll::Token("gho_x".into()));
    }

    #[test]
    fn expired_and_denied_stop() {
        assert_eq!(
            next_poll(&answer(r#"{"error": "expired_token"}"#), FIVE),
            Poll::Expired
        );
        assert_eq!(
            next_poll(&answer(r#"{"error": "access_denied"}"#), FIVE),
            Poll::Denied
        );
    }

    #[test]
    fn other_errors_fail_with_githubs_words() {
        let a = answer(
            r#"{"error": "incorrect_device_code", "error_description": "The device_code provided is not valid."}"#,
        );
        assert_eq!(
            next_poll(&a, FIVE),
            Poll::Failed("The device_code provided is not valid.".into())
        );
        let a = answer(r#"{"error": "unsupported_grant_type"}"#);
        assert_eq!(
            next_poll(&a, FIVE),
            Poll::Failed("GitHub answered unsupported_grant_type.".into())
        );
        assert!(matches!(next_poll(&answer("{}"), FIVE), Poll::Failed(_)));
        // An empty token is no token.
        assert!(matches!(
            next_poll(&answer(r#"{"access_token": ""}"#), FIVE),
            Poll::Failed(_)
        ));
    }

    #[test]
    fn a_poll_github_answered_with_a_5xx_waits_at_the_same_pace() {
        // GitHub's own trouble leaves the code valid.
        assert_eq!(poll_answer(502, "<html>", FIVE), Ok(Poll::Wait(FIVE)));
        assert_eq!(poll_answer(503, "", FIVE), Ok(Poll::Wait(FIVE)));
    }

    #[test]
    fn a_token_poll_that_is_not_json_is_refused() {
        assert!(matches!(
            poll_answer(200, "<html>", FIVE),
            Err(Error::Refused(_))
        ));
        assert!(matches!(
            poll_answer(400, "<html>", FIVE),
            Err(Error::Refused(_))
        ));
        assert_eq!(
            poll_answer(200, r#"{"error": "authorization_pending"}"#, FIVE),
            Ok(Poll::Wait(FIVE))
        );
        // GitHub answers device-flow errors with a 400 too.
        assert_eq!(
            poll_answer(400, r#"{"error": "expired_token"}"#, FIVE),
            Ok(Poll::Expired)
        );
    }

    fn body_of(req: &str) -> serde_json::Value {
        serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap()
    }

    #[test]
    fn linear_links_are_listed() {
        let (base, rx) = serve(
            200,
            r#"{"links": [
                {"organization_id": "o1", "linear_user_id": "u1", "installed": true},
                {"organization_id": "o2", "linear_user_id": "u2", "installed": false}]}"#,
        );
        assert_eq!(
            linear_links(&base, "s3ss10n").unwrap(),
            [
                LinearLink {
                    organization_id: "o1".into(),
                    linear_user_id: "u1".into(),
                    installed: true,
                },
                LinearLink {
                    organization_id: "o2".into(),
                    linear_user_id: "u2".into(),
                    installed: false,
                },
            ]
        );
        let req = rx.recv().unwrap();
        assert!(req.starts_with("GET /linear/link HTTP/1.1\r\n"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s3ss10n\r\n"),
            "{req}"
        );
        // An answer without the list is not "no links".
        let (base, _rx) = serve(200, "{}");
        assert!(matches!(linear_links(&base, "s"), Err(Error::Refused(_))));
    }

    #[test]
    fn linking_linear_sends_the_token_in_the_body_only() {
        let (base, rx) = serve(
            200,
            r#"{"organization_id": "o1", "linear_user_id": "u1", "installed": false}"#,
        );
        let link = linear_link(&base, "s3ss10n", "lin_api_x").unwrap();
        assert_eq!(link.organization_id, "o1");
        assert!(!link.installed);
        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /linear/link HTTP/1.1\r\n"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s3ss10n\r\n"),
            "{req}"
        );
        assert_eq!(body_of(&req), serde_json::json!({ "token": "lin_api_x" }));
        assert!(!req.split("\r\n\r\n").next().unwrap().contains("lin_api_x"));

        let (base, _rx) = serve(400, r#"{"error": "linear refused that token"}"#);
        let refused = linear_link(&base, "s", "lin_api_bad").unwrap_err();
        assert_eq!(
            refused,
            Error::Status {
                status: 400,
                message: "linear refused that token".into()
            }
        );
        assert!(!format!("{refused} {refused:?}").contains("lin_api_bad"));
    }

    #[test]
    fn routes_are_put_with_the_label_and_ids() {
        let (base, rx) = serve(204, "");
        linear_put_routes(
            &base,
            "s3ss10n",
            "k3x9",
            "o1",
            &crate::linear::delegation::Routes {
                teams: vec!["t1".to_string()],
                projects: vec!["p1".to_string(), "p2".to_string()],
                repositories: vec!["acme/web".to_string()],
            },
        )
        .unwrap();
        let req = rx.recv().unwrap();
        assert!(req.starts_with("PUT /linear/routes HTTP/1.1\r\n"), "{req}");
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s3ss10n\r\n"),
            "{req}"
        );
        assert_eq!(
            body_of(&req),
            serde_json::json!({
                "label": "k3x9", "organization_id": "o1",
                "teams": ["t1"], "projects": ["p1", "p2"], "repositories": ["acme/web"]
            })
        );
    }

    #[test]
    fn the_linear_refusals_can_be_told_apart() {
        let (base, _rx) = serve(401, r#"{"error": "not signed in"}"#);
        assert_eq!(linear_links(&base, "old"), Err(Error::SignedOut));
        let (base, _rx) = serve(409, r#"{"error": "link linear first"}"#);
        assert_eq!(
            linear_put_routes(&base, "s", "k", "o", &Default::default()),
            Err(Error::Status {
                status: 409,
                message: "link linear first".into()
            })
        );
        let (base, _rx) = serve(404, r#"{"error": "no such computer"}"#);
        assert_eq!(
            linear_put_routes(&base, "s", "k", "o", &Default::default()),
            Err(Error::Status {
                status: 404,
                message: "no such computer".into()
            })
        );
        let (base, _rx) = serve(429, r#"{"error": "too many requests"}"#);
        assert_eq!(
            linear_link(&base, "s", "lin_api_x"),
            Err(Error::Status {
                status: 429,
                message: "too many requests; try again in a minute".into()
            })
        );
        let (base, _rx) = serve(403, r#"{"error": "blocked", "reason": "abuse"}"#);
        assert_eq!(
            linear_links(&base, "s"),
            Err(Error::Blocked("abuse".into()))
        );
    }

    #[test]
    fn the_linear_calls_refuse_plain_http_to_another_host_unsent() {
        let base = "http://arakun.example";
        assert!(matches!(linear_links(base, "s"), Err(Error::Refused(_))));
        assert!(matches!(
            linear_link(base, "s", "lin_api_x"),
            Err(Error::Refused(_))
        ));
        assert!(matches!(
            linear_put_routes(base, "s", "k", "o", &Default::default()),
            Err(Error::Refused(_))
        ));
    }

    #[test]
    fn a_delivery_is_accepted_with_an_empty_post() {
        let (base, rx) = serve(204, "");
        let id = "0123456789abcdef0123456789abcdef";
        linear_accept(&base, "s3ss10n", id).unwrap();
        let req = rx.recv().unwrap();
        assert!(
            req.starts_with(&format!("POST /linear/deliveries/{id}/accept HTTP/1.1\r\n")),
            "{req}"
        );
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s3ss10n\r\n"),
            "{req}"
        );
    }

    #[test]
    fn accepting_an_unknown_delivery_keeps_the_404() {
        let (base, _rx) = serve(404, r#"{"error": "no such delivery"}"#);
        assert_eq!(
            linear_accept(&base, "s", "abc"),
            Err(Error::Status {
                status: 404,
                message: "no such delivery".into()
            })
        );
        let (base, _rx) = serve(401, r#"{"error": "not signed in"}"#);
        assert_eq!(linear_accept(&base, "s", "abc"), Err(Error::SignedOut));
    }

    #[test]
    fn an_activity_is_posted_with_its_kind_body_and_links() {
        let (base, rx) = serve(204, "");
        let links = [LinearLinkOut {
            label: "PR".into(),
            url: "https://github.com/a/b/pull/1".into(),
        }];
        linear_activity(
            &base,
            "s3ss10n",
            "as-1",
            LinearActivity::Response,
            "done \"quoted\" text",
            &links,
        )
        .unwrap();
        let req = rx.recv().unwrap();
        assert!(
            req.starts_with("POST /linear/sessions/as-1/activity HTTP/1.1\r\n"),
            "{req}"
        );
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer s3ss10n\r\n"),
            "{req}"
        );
        assert_eq!(
            body_of(&req),
            serde_json::json!({
                "type": "response", "body": "done \"quoted\" text",
                "links": [{"label": "PR", "url": "https://github.com/a/b/pull/1"}]
            })
        );
    }

    #[test]
    fn an_activity_without_links_leaves_them_out_and_names_each_kind() {
        for (kind, word) in [
            (LinearActivity::Thought, "thought"),
            (LinearActivity::Elicitation, "elicitation"),
            (LinearActivity::Response, "response"),
            (LinearActivity::Error, "error"),
        ] {
            let (base, rx) = serve(204, "");
            linear_activity(&base, "s", "as-1", kind, "hi", &[]).unwrap();
            assert_eq!(
                body_of(&rx.recv().unwrap()),
                serde_json::json!({ "type": word, "body": "hi" })
            );
        }
    }

    #[test]
    fn only_a_question_carries_choices() {
        let (base, rx) = serve(204, "");
        let options = ["Postgres".to_string(), "SQLite".to_string()];
        let ask = LinearActivity::Elicitation;
        linear_activity_with(&base, "s", "as-1", ask, "Which?", &[], &options).unwrap();
        assert_eq!(
            body_of(&rx.recv().unwrap()),
            serde_json::json!({ "type": "elicitation", "body": "Which?", "options": ["Postgres", "SQLite"] })
        );
        let (base, rx) = serve(204, "");
        let thought = LinearActivity::Thought;
        linear_activity_with(&base, "s", "as-1", thought, "hi", &[], &options).unwrap();
        assert_eq!(
            body_of(&rx.recv().unwrap()),
            serde_json::json!({ "type": "thought", "body": "hi" })
        );
    }

    #[test]
    fn started_is_a_thought_that_says_so() {
        let (base, rx) = serve(204, "");
        linear_activity(&base, "s", "as-1", LinearActivity::Started, "hi", &[]).unwrap();
        assert_eq!(
            body_of(&rx.recv().unwrap()),
            serde_json::json!({ "type": "thought", "body": "hi", "started": true })
        );
    }

    #[test]
    fn a_step_is_an_ephemeral_action() {
        let (base, rx) = serve(204, "");
        linear_step(&base, "s", "as-1", "Editing", "src/main.rs").unwrap();
        let got = rx.recv().unwrap();
        assert!(
            got.starts_with("POST /linear/sessions/as-1/activity "),
            "{got}"
        );
        assert_eq!(
            body_of(&got),
            serde_json::json!({
                "type": "action", "action": "Editing", "parameter": "src/main.rs", "ephemeral": true,
            })
        );
    }

    #[test]
    fn the_activity_refusals_can_be_told_apart() {
        let call = |status, body| {
            let (base, _rx) = serve(status, body);
            linear_activity(
                &base,
                "s",
                "as-1",
                LinearActivity::Thought,
                "secret text",
                &[],
            )
        };
        assert_eq!(
            call(404, r#"{"error": "no such session"}"#),
            Err(Error::Status {
                status: 404,
                message: "no such session".into()
            })
        );
        assert_eq!(
            call(400, r#"{"error": "bad activity"}"#),
            Err(Error::Status {
                status: 400,
                message: "bad activity".into()
            })
        );
        assert_eq!(
            call(429, r#"{"error": "too many requests"}"#),
            Err(Error::Status {
                status: 429,
                message: "too many requests; try again in a minute".into()
            })
        );
        assert_eq!(
            call(502, r#"{"error": "linear refused"}"#),
            Err(Error::Status {
                status: 502,
                message: "linear refused".into()
            })
        );
        assert_eq!(call(401, "{}"), Err(Error::SignedOut));
    }

    #[test]
    fn a_path_value_cannot_change_the_path_and_nothing_is_sent() {
        let base = "http://127.0.0.1:1";
        for bad in ["", "a/b", "a?x", "a#x", "../x", "a b", &"a".repeat(65)] {
            assert!(matches!(
                linear_accept(base, "s", bad),
                Err(Error::Refused(_))
            ));
            assert!(matches!(
                linear_activity(base, "s", bad, LinearActivity::Thought, "x", &[]),
                Err(Error::Refused(_))
            ));
        }
    }

    #[test]
    fn the_new_linear_calls_refuse_plain_http_to_another_host_unsent() {
        let base = "http://arakun.example";
        assert!(matches!(
            linear_accept(base, "s", "abc"),
            Err(Error::Refused(_))
        ));
        assert!(matches!(
            linear_activity(base, "s", "as-1", LinearActivity::Thought, "x", &[]),
            Err(Error::Refused(_))
        ));
    }
}
