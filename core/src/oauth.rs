//! Signing in to an MCP server in the browser: the OAuth flow the MCP
//! specification asks of every client (authorization code with PKCE, RFC 9728
//! and RFC 8414 discovery, RFC 7591 registration). Nothing here is tied to one
//! service: the endpoints come from the server's own metadata.
//!
//! The browser comes back to a listener on 127.0.0.1 that lives only for the
//! sign-in. The code it brings is useless without the verifier, which never
//! leaves this process.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::loopback::{self, Back, Loopback, same_id};
use crate::secret::Secret;

pub use crate::loopback::Pages;

/// How long the browser has to come back.
const WAIT: Duration = Duration::from_secs(5 * 60);
/// How long one request may take.
const REQUEST: Duration = Duration::from_secs(30);
/// How much of an answer is read.
const ANSWER_MAX: u64 = 1024 * 1024;
/// Asked for where it is offered, for a sign-in that can be renewed.
const OFFLINE: &str = "offline_access";

/// Why a sign-in ended without one. Each caller words them for its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server names no place to sign in.
    NoSignIn,
    /// It does not let an app register itself.
    NoRegister,
    /// It refused to register Arakun, and what it said.
    Register(String),
    Listen(String),
    Random(String),
    Canceled,
    TimedOut,
    /// The person or the service said no in the browser.
    Refused(String),
    /// The code was not taken for a token.
    Unfinished(String),
    /// The sign-in ran out: only a new one helps.
    Expired,
    /// It could not be renewed now, and may be later.
    Renew(String),
    /// The server could not be reached.
    Unreachable(String),
}

/// What a sign-in leaves behind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<Secret>,
    // Not a secret: the URL tokens are traded at.
    pub token_endpoint: String,
    /// Empty where a file keeps the rest: the keyring has it, with the
    /// refresh token and the client secret.
    #[serde(default, skip_serializing_if = "Secret::is_empty")]
    pub access: Secret,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<Secret>,
    /// Unix seconds; the token is traded for a new one a minute before.
    pub expires_at: u64,
}

impl Tokens {
    /// Without the tokens and the client secret, for a file.
    pub fn without_secrets(&self) -> Tokens {
        Tokens {
            access: Secret::default(),
            refresh: None,
            client_secret: None,
            ..self.clone()
        }
    }
}

/// Where a server wants its users to sign in.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    issuer: String,
    authorize: String,
    // Not a secret: the token endpoint's URL.
    token: String,
    register: Option<String>,
    pub userinfo: Option<String>,
    /// What the authorization server knows to give.
    scopes: Vec<String>,
    /// How a client proves itself at the token endpoint.
    proofs: Vec<String>,
    /// The server the tokens are for, as it names itself.
    resource: String,
    /// What the server itself asks for.
    asks: Vec<String>,
}

// ---- requests ----

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(crate::tls::config())
            .timeout_global(Some(REQUEST))
            .http_status_as_error(false)
            // A code or a token goes where the metadata says and no further.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(concat!("arakun/", env!("ARAKUN_VERSION")))
            .build()
            .into()
    })
}

fn send(
    request: ureq::http::request::Builder,
    body: Option<String>,
) -> Result<(u16, Value), Error> {
    let failed = |e: String| Error::Unreachable(e);
    let request = request.header("Accept", "application/json");
    let sent = match body {
        Some(b) => agent().run(request.body(b).map_err(|e| failed(e.to_string()))?),
        None => agent().run(request.body(()).map_err(|e| failed(e.to_string()))?),
    };
    let (parts, mut body) = sent.map_err(|e| failed(e.to_string()))?.into_parts();
    let bytes = body
        .with_config()
        .limit(ANSWER_MAX)
        .read_to_vec()
        .map_err(|e| failed(e.to_string()))?;
    let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((parts.status.as_u16(), v))
}

/// A JSON document, with a bearer `token` where it takes one.
pub fn get_json(url: &str, token: Option<&str>) -> Result<(u16, Value), Error> {
    let mut request = ureq::http::Request::builder().method("GET").uri(url);
    if let Some(t) = token {
        request = request.header("Authorization", format!("Bearer {t}"));
    }
    send(request, None)
}

fn post(url: &str, kind: &str, body: String) -> Result<(u16, Value), Error> {
    let request = ureq::http::Request::builder()
        .method("POST")
        .uri(url)
        .header("Content-Type", kind);
    send(request, Some(body))
}

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn form(fields: &[(&str, &str)]) -> String {
    let pairs = fields.iter().map(|(k, v)| format!("{k}={}", encode(v)));
    pairs.collect::<Vec<_>>().join("&")
}

fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<(u16, Value), Error> {
    post(url, "application/x-www-form-urlencoded", form(fields))
}

/// What the server said went wrong, in its own words when it gave any.
fn said(v: &Value, status: u16) -> String {
    v["error_description"]
        .as_str()
        .or(v["error"].as_str())
        .or(v["message"].as_str())
        .map_or_else(
            || crate::t!("doop-oauth-answered", status = status).to_string(),
            str::to_string,
        )
}

// ---- where to sign in ----

/// Whether `host` is this computer or one on a private network.
fn is_near(host: &url::Host<&str>) -> bool {
    match host {
        url::Host::Ipv4(ip) => ip.is_loopback() || ip.is_private(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
        url::Host::Domain(d) => {
            *d == "localhost"
                || [".localhost", ".local", ".lan", ".internal"]
                    .iter()
                    .any(|end| d.ends_with(end))
        }
    }
}

/// `s` as an address tokens may be sent to: https, or plain http on this
/// computer or a private network.
pub fn safe_address(s: &str) -> Option<Url> {
    let url = Url::parse(s.trim()).ok()?;
    let safe = match url.scheme() {
        "https" => true,
        "http" => is_near(&url.host()?),
        _ => false,
    };
    (safe && url.host().is_some() && url.username().is_empty() && url.password().is_none())
        .then_some(url)
}

/// An endpoint from the metadata of `server`, if tokens may go to it. A
/// server reached over https can't name a plain http one, whatever its host.
fn endpoint(server: &Url, v: &Value) -> Option<String> {
    let raw = v.as_str()?.trim();
    let url = safe_address(raw)?;
    (url.scheme() == "https" || server.scheme() == "http").then(|| raw.to_string())
}

fn words(v: &Value) -> Vec<String> {
    let all = v.as_array().into_iter().flatten();
    all.filter_map(|s| s.as_str().map(str::to_string)).collect()
}

/// Whether a protected-resource document about `resource` speaks for the
/// server at `server`: the server itself, or what it is a part of.
fn speaks_for(resource: &str, server: &Url) -> bool {
    let Ok(resource) = Url::parse(resource) else {
        return false;
    };
    let (whole, part) = (
        resource.path().trim_end_matches('/'),
        server.path().trim_end_matches('/'),
    );
    let inside = part
        .strip_prefix(whole)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    resource.origin() == server.origin() && inside && resource.query().is_none()
}

/// Where the document about `server` may be, in the order to ask (RFC 9728):
/// for its own path, then for the host as a whole.
fn resource_urls(server: &Url) -> Vec<String> {
    let origin = server.origin().ascii_serialization();
    let path = server.path().trim_end_matches('/');
    let root = format!("{origin}/.well-known/oauth-protected-resource");
    match path {
        "" => vec![root],
        path => vec![format!("{root}{path}"), root],
    }
}

/// Where an authorization server's metadata may be, in the order to ask.
/// RFC 8414 and OpenID Connect each put the well-known part before the
/// issuer's path; servers from before them put it after.
fn issuer_urls(issuer: &str) -> Vec<String> {
    let issuer = issuer.trim_end_matches('/');
    let start = issuer.find("://").map_or(0, |i| i + 3);
    let (origin, path) = match issuer[start..].find('/') {
        Some(i) => issuer.split_at(start + i),
        None => (issuer, ""),
    };
    let mut urls = vec![
        format!("{origin}/.well-known/oauth-authorization-server{path}"),
        format!("{origin}/.well-known/openid-configuration{path}"),
    ];
    if !path.is_empty() {
        urls.push(format!(
            "{origin}{path}/.well-known/oauth-authorization-server"
        ));
        urls.push(format!("{origin}{path}/.well-known/openid-configuration"));
    }
    urls
}

/// The metadata in `v`, if it is the metadata of `issuer` (RFC 8414 §3.3):
/// one issuer's document can't send a sign-in to another's endpoints.
fn issuer_meta(server: &Url, issuer: &str, v: &Value) -> Option<Meta> {
    if !same_id(v["issuer"].as_str()?, issuer) {
        return None;
    }
    Some(Meta {
        issuer: v["issuer"].as_str()?.to_string(),
        authorize: endpoint(server, &v["authorization_endpoint"])?,
        token: endpoint(server, &v["token_endpoint"])?,
        register: endpoint(server, &v["registration_endpoint"]),
        userinfo: endpoint(server, &v["userinfo_endpoint"]),
        scopes: words(&v["scopes_supported"]),
        proofs: words(&v["token_endpoint_auth_methods_supported"]),
        resource: server.to_string(),
        asks: Vec::new(),
    })
}

/// A value of a `WWW-Authenticate` header: `resource_metadata="https://…"`.
fn challenge_value(challenge: &str, name: &str) -> Option<String> {
    let at = challenge.find(&format!("{name}="))?;
    let rest = &challenge[at + name.len() + 1..];
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split([',', ' ']).next()?,
    };
    (!value.is_empty()).then(|| value.to_string())
}

/// Where the MCP server at `server` wants its users to sign in. `challenge` is
/// the `WWW-Authenticate` it refused a call with, if it did: it may name the
/// document to read and what to ask for.
pub fn discover(server: &Url, challenge: Option<&str>) -> Result<Meta, Error> {
    let hint = challenge
        .and_then(|c| challenge_value(c, "resource_metadata"))
        // Only the server's own host speaks for it.
        .filter(|h| Url::parse(h).is_ok_and(|h| h.origin() == server.origin()));
    let about = hint.into_iter().chain(resource_urls(server)).find_map(|u| {
        let (status, v) = get_json(&u, None).ok()?;
        let resource = v["resource"].as_str()?;
        ((200..300).contains(&status) && speaks_for(resource, server)).then_some(v)
    });
    let issuer = about
        .as_ref()
        .and_then(|v| endpoint(server, &v["authorization_servers"][0]))
        // One from before RFC 9728 signs its users in itself.
        .unwrap_or_else(|| server.origin().ascii_serialization());
    let mut reached = false;
    let mut last = None;
    for url in issuer_urls(&issuer) {
        match get_json(&url, None) {
            Ok((200..=299, v)) => {
                reached = true;
                if let Some(mut meta) = issuer_meta(server, &issuer, &v) {
                    if let Some(about) = &about {
                        meta.resource = about["resource"].as_str().unwrap_or_default().into();
                        meta.asks = words(&about["scopes_supported"]);
                    }
                    if let Some(asks) = challenge.and_then(|c| challenge_value(c, "scope")) {
                        meta.asks = asks.split_whitespace().map(str::to_string).collect();
                    }
                    return Ok(meta);
                }
            }
            Ok(_) => reached = true,
            Err(e) => last = Some(e),
        }
    }
    Err(last.filter(|_| !reached).unwrap_or(Error::NoSignIn))
}

impl Meta {
    /// Asks for `scopes` instead of what the server names, as far as the
    /// authorization server knows them.
    pub fn asking(mut self, scopes: &[&str]) -> Meta {
        let known = |s: &&&str| self.scopes.is_empty() || self.scopes.iter().any(|o| o == **s);
        self.asks = scopes.iter().filter(known).map(|s| s.to_string()).collect();
        self
    }

    fn scope(&self) -> String {
        let mut asks = self.asks.clone();
        // Only with others: alone it would ask for nothing else.
        if !asks.is_empty()
            && !asks.iter().any(|s| s == OFFLINE)
            && self.scopes.iter().any(|s| s == OFFLINE)
        {
            asks.push(OFFLINE.into());
        }
        asks.join(" ")
    }

    /// How Arakun proves itself at the token endpoint: as a public client,
    /// or with the secret it gets when that is all the server takes.
    fn proof(&self) -> &'static str {
        let takes = |p: &str| self.proofs.iter().any(|o| o == p);
        if takes("client_secret_post") && !takes("none") {
            "client_secret_post"
        } else {
            "none"
        }
    }

    /// The address the browser opens.
    fn authorize_url(&self, client: &str, redirect: &str, verifier: &str, state: &str) -> String {
        let challenge = loopback::challenge(verifier);
        let scope = self.scope();
        let mut fields = vec![
            ("response_type", "code"),
            ("client_id", client),
            ("redirect_uri", redirect),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", state),
        ];
        if !scope.is_empty() {
            fields.push(("scope", &scope));
        }
        fields.push(("resource", &self.resource));
        let sep = if self.authorize.contains('?') {
            '&'
        } else {
            '?'
        };
        format!("{}{sep}{}", self.authorize, form(&fields))
    }
}

fn random(bytes: usize) -> Result<String, Error> {
    loopback::random(bytes).map_err(Error::Random)
}

// ---- the browser coming back ----

/// Waits for the browser to come back with the code.
fn wait_for_code(listener: &Loopback, canceled: &dyn Fn() -> bool) -> Result<String, Error> {
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        if canceled() {
            return Err(Error::Canceled);
        }
        match listener.poll() {
            Some(Back::Code(code)) => return Ok(code),
            Some(Back::Refused { error, description }) => {
                return Err(Error::Refused(description.unwrap_or(error)));
            }
            None => std::thread::sleep(loopback::POLL),
        }
    }
    Err(Error::TimedOut)
}

// ---- tokens ----

fn tokens_from(
    v: &Value,
    client_id: &str,
    client_secret: Option<&str>,
    token_endpoint: &str,
    old_refresh: Option<&str>,
    now: u64,
) -> Option<Tokens> {
    Some(Tokens {
        client_id: client_id.to_string(),
        client_secret: client_secret.map(Secret::from),
        token_endpoint: token_endpoint.to_string(),
        access: v["access_token"].as_str().filter(|t| !t.is_empty())?.into(),
        // A server that doesn't rotate the refresh token leaves the old one valid.
        refresh: v["refresh_token"]
            .as_str()
            .or(old_refresh)
            .map(Secret::from),
        expires_at: now.saturating_add(v["expires_in"].as_u64().unwrap_or(3600)),
    })
}

/// Trades the refresh token for a new access token.
pub fn refresh(t: &Tokens) -> Result<Tokens, Error> {
    let refresh = t.refresh.as_ref().map(Secret::expose);
    let refresh = refresh.ok_or(Error::Expired)?;
    let mut fields = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", t.client_id.as_str()),
    ];
    let secret = t.client_secret.as_ref().map(Secret::expose);
    if let Some(secret) = secret {
        fields.push(("client_secret", secret));
    }
    let (status, v) = post_form(&t.token_endpoint, &fields)?;
    match status {
        200..=299 => tokens_from(
            &v,
            &t.client_id,
            secret,
            &t.token_endpoint,
            Some(refresh),
            crate::model::unix_now(),
        )
        .ok_or(Error::Expired),
        400 | 401 | 403 => Err(Error::Expired),
        _ => Err(Error::Renew(said(&v, status))),
    }
}

/// Signs in where `meta` says, in the browser: `open` gets the address to
/// show, and the call returns once the person approved or refused, or
/// `canceled` says so. Blocking, minutes.
pub fn sign_in(
    meta: &Meta,
    pages: Pages,
    canceled: &dyn Fn() -> bool,
    open: impl FnOnce(&str),
) -> Result<Tokens, Error> {
    let register = meta.register.as_deref().ok_or(Error::NoRegister)?;
    let state = random(16)?;
    let listener = Loopback::open(|_| state, pages)
        .map_err(|e| Error::Listen(e.to_string()))?
        .from_issuer(&meta.issuer);
    let redirect = format!("http://127.0.0.1:{}/callback", listener.port());
    let (status, client) = post(
        register,
        "application/json",
        json!({
            "client_name": "Arakun",
            "redirect_uris": [redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": meta.proof(),
        })
        .to_string(),
    )?;
    let client_id = client["client_id"]
        .as_str()
        .ok_or_else(|| Error::Register(said(&client, status)))?;
    let client_secret = client["client_secret"].as_str().filter(|s| !s.is_empty());
    // Registering doesn't stop for Cancel; a tab opened after it would lead nowhere.
    if canceled() {
        return Err(Error::Canceled);
    }
    let verifier = random(32)?;
    open(&meta.authorize_url(client_id, &redirect, &verifier, listener.state()));
    let code = wait_for_code(&listener, canceled)?;
    drop(listener);
    let mut fields = vec![
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("client_id", client_id),
        ("code_verifier", verifier.as_str()),
        ("resource", meta.resource.as_str()),
    ];
    if let Some(secret) = client_secret {
        fields.push(("client_secret", secret));
    }
    let (status, v) = post_form(&meta.token, &fields)?;
    let now = crate::model::unix_now();
    tokens_from(&v, client_id, client_secret, &meta.token, None, now)
        .ok_or_else(|| Error::Unfinished(said(&v, status)))
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};

    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn meta() -> Meta {
        let v = json!({
            "issuer": "https://login.acme.dev",
            "authorization_endpoint": "https://login.acme.dev/authorize",
            "token_endpoint": "https://login.acme.dev/token",
            "registration_endpoint": "https://login.acme.dev/register",
            "userinfo_endpoint": "https://login.acme.dev/userinfo",
            "scopes_supported": ["openid", "read", "offline_access"],
        });
        issuer_meta(
            &url("https://mcp.acme.dev/mcp"),
            "https://login.acme.dev",
            &v,
        )
        .unwrap()
    }

    #[test]
    fn tokens_go_to_https_or_near_by() {
        for ok in [
            "https://mcp.acme.dev/mcp",
            "http://localhost:3000/mcp",
            "http://127.0.0.1:9",
            "http://192.168.1.20/mcp",
            "http://doop.lan",
        ] {
            assert!(safe_address(ok).is_some(), "{ok}");
        }
        for bad in [
            "http://acme.dev/mcp",
            "http://8.8.8.8",
            "ftp://acme.dev",
            "https://user@acme.dev",
            "file:///etc/passwd",
            "acme.dev",
            "",
        ] {
            assert!(safe_address(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn metadata_keeps_only_endpoints_a_token_may_go_to() {
        let v = |authorize: &str, token: &str| {
            json!({
                "issuer": "https://a.dev",
                "authorization_endpoint": authorize,
                "token_endpoint": token,
            })
        };
        let far = url("https://a.dev/mcp");
        let read = |server: &Url, v: &Value| issuer_meta(server, "https://a.dev", v);
        assert!(read(&far, &v("https://a.dev/a", "https://a.dev/t")).is_some());
        assert_eq!(
            read(&far, &v("http://evil.example/a", "https://a.dev/t")),
            None
        );
        // A public server can't send a token to one on this computer.
        assert_eq!(
            read(&far, &v("https://a.dev/a", "http://localhost/t")),
            None
        );
        let near = url("http://localhost:3000/mcp");
        assert!(
            read(
                &near,
                &v("http://localhost:3000/a", "http://localhost:3000/t")
            )
            .is_some()
        );
        assert_eq!(
            read(
                &near,
                &v("http://localhost:3000/a", "http://tokens.example.com/t")
            ),
            None
        );
        assert_eq!(read(&far, &json!("<html>")), None);
    }

    #[test]
    fn metadata_is_asked_for_where_the_standards_put_it() {
        assert_eq!(
            resource_urls(&url("https://d.acme.dev/v2/mcp/")),
            [
                "https://d.acme.dev/.well-known/oauth-protected-resource/v2/mcp",
                "https://d.acme.dev/.well-known/oauth-protected-resource",
            ]
        );
        assert_eq!(
            resource_urls(&url("https://d.acme.dev")),
            ["https://d.acme.dev/.well-known/oauth-protected-resource"]
        );
        assert_eq!(
            issuer_urls("https://doop.design/"),
            [
                "https://doop.design/.well-known/oauth-authorization-server",
                "https://doop.design/.well-known/openid-configuration",
            ]
        );
        assert_eq!(
            issuer_urls("https://login.example/tenant"),
            [
                "https://login.example/.well-known/oauth-authorization-server/tenant",
                "https://login.example/.well-known/openid-configuration/tenant",
                "https://login.example/tenant/.well-known/oauth-authorization-server",
                "https://login.example/tenant/.well-known/openid-configuration",
            ]
        );
    }

    #[test]
    fn a_document_counts_only_when_it_is_about_the_server() {
        let server = url("https://d.acme.dev/v2/mcp");
        for ok in [
            "https://d.acme.dev/v2/mcp",
            "https://d.acme.dev/v2/mcp/",
            "https://d.acme.dev/v2",
            "https://d.acme.dev",
            "https://d.acme.dev/",
        ] {
            assert!(speaks_for(ok, &server), "{ok}");
        }
        for not in [
            "https://d.acme.dev/v2/mcp/other",
            "https://d.acme.dev/v2/m",
            "https://evil.dev/v2/mcp",
            "http://d.acme.dev/v2/mcp",
            "",
        ] {
            assert!(!speaks_for(not, &server), "{not}");
        }
        let v = json!({
            "issuer": "https://login.example/a",
            "authorization_endpoint": "https://login.example/a/authorize",
            "token_endpoint": "https://login.example/a/token",
        });
        assert!(issuer_meta(&server, "https://login.example/a/", &v).is_some());
        assert_eq!(issuer_meta(&server, "https://login.example/b", &v), None);
    }

    #[test]
    fn a_refusal_says_where_to_look_and_what_to_ask_for() {
        let c = r#"Bearer realm="OAuth", resource_metadata="https://a.dev/x", scope="read write""#;
        assert_eq!(
            challenge_value(c, "resource_metadata").as_deref(),
            Some("https://a.dev/x")
        );
        assert_eq!(challenge_value(c, "scope").as_deref(), Some("read write"));
        assert_eq!(
            challenge_value("Bearer scope=mcp, a=b", "scope").unwrap(),
            "mcp"
        );
        assert_eq!(challenge_value("Bearer", "scope"), None);
    }

    #[test]
    fn it_asks_for_what_the_server_names_and_a_way_to_renew() {
        let mut m = meta();
        // Nothing named: the service gives what it gives.
        assert_eq!(m.scope(), "");
        m.asks = vec!["read".into(), "write".into()];
        assert_eq!(m.scope(), "read write offline_access");
        m.scopes.clear();
        assert_eq!(m.scope(), "read write");
        let some = meta().asking(&["openid", "email", "offline_access"]);
        assert_eq!(some.scope(), "openid offline_access");
    }

    #[test]
    fn it_takes_a_secret_only_where_it_must() {
        let mut m = meta();
        assert_eq!(m.proof(), "none");
        m.proofs = vec!["client_secret_basic".into(), "client_secret_post".into()];
        assert_eq!(m.proof(), "client_secret_post");
        m.proofs.push("none".into());
        assert_eq!(m.proof(), "none");
    }

    #[test]
    fn the_browser_gets_a_pkce_request_for_this_server() {
        // The verifier and challenge of RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let mut m = meta().asking(&["openid", "offline_access"]);
        let url = m.authorize_url("abc", "http://127.0.0.1:4100/callback", verifier, "st4te");
        assert!(
            url.starts_with("https://login.acme.dev/authorize?response_type=code&client_id=abc&")
        );
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A4100%2Fcallback"));
        assert!(url.contains(
            "code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256"
        ));
        assert!(url.contains("state=st4te"));
        assert!(url.contains("scope=openid%20offline_access"));
        assert!(url.contains("resource=https%3A%2F%2Fmcp.acme.dev%2Fmcp"));
        assert!(!url.contains(verifier));
        m.authorize.push_str("?tenant=a");
        m.asks.clear();
        let url = m.authorize_url("abc", "r", verifier, "s");
        assert!(url.contains("?tenant=a&response_type=code") && !url.contains("scope="));
    }

    #[test]
    fn a_wait_ends_with_the_code_a_refusal_or_a_cancel() {
        let wait = |query: &'static str| {
            let pages = Pages {
                done: "Yes".into(),
                refused: "No".into(),
            };
            let listener = Loopback::open(|_| "s1".into(), pages).unwrap();
            let port = listener.port();
            let browser = std::thread::spawn(move || {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET /callback?state=s1&{query} HTTP/1.1\r\n\r\n").unwrap();
                let mut page = String::new();
                let _ = s.read_to_string(&mut page);
                page
            });
            let back = wait_for_code(&listener, &|| false);
            (back, browser.join().unwrap())
        };
        let (code, page) = wait("code=c0de");
        assert_eq!(code, Ok("c0de".into()));
        assert!(page.contains("Yes"));
        let (refused, page) = wait("error=access_denied&error_description=No+thanks");
        assert_eq!(refused, Err(Error::Refused("No thanks".into())));
        assert!(page.contains("No"));
        let (refused, _) = wait("error=access_denied");
        assert_eq!(refused, Err(Error::Refused("access_denied".into())));

        let pages = Pages {
            done: "".into(),
            refused: "".into(),
        };
        let idle = Loopback::open(|_| "s1".into(), pages).unwrap();
        assert_eq!(wait_for_code(&idle, &|| true), Err(Error::Canceled));
    }

    #[test]
    fn tokens_keep_the_old_refresh_token_when_none_comes_back() {
        let read =
            |v: Value, secret| tokens_from(&v, "abc", secret, "https://d/t", Some("r1"), 1000);
        let t = read(json!({"access_token": "a2", "expires_in": 600}), None).unwrap();
        let refresh = |t: &Tokens| t.refresh.as_ref().map(|s| s.expose().to_string());
        assert_eq!((t.access.expose(), t.expires_at), ("a2", 1600));
        assert_eq!(refresh(&t).as_deref(), Some("r1"));
        let v = json!({"access_token": "a3", "refresh_token": "r2"});
        let t = read(v, Some("s3cret")).unwrap();
        assert_eq!((refresh(&t).as_deref(), t.expires_at), (Some("r2"), 4600));
        assert_eq!(read(json!({"error": "invalid_grant"}), None), None);
        let shown = format!("{t:?}");
        assert!(!shown.contains("a3") && !shown.contains("r2"), "{shown}");
        let file = serde_json::to_string(&t.without_secrets()).unwrap();
        assert!(
            !["a3", "r2", "s3cret"].iter().any(|s| file.contains(s)),
            "{file}"
        );
    }
}
