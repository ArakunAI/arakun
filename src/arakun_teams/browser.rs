//! Signing in with GitHub in the browser: GitHub's web flow with PKCE. GitHub
//! sends the browser back to the server, which knows the OAuth App's secret,
//! and the server's page sends it on to a listener here with the code. The
//! code is traded at the server together with the verifier, which never
//! leaves this process until then.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, AsyncApp};

use super::Ended;
use crate::cloud::{self, BrowserSignIn, GitHubProof};
use crate::loopback::{self, Back, Loopback, Pages};
use crate::secret::Secret;
use crate::t;

/// How long the person has to sign in to GitHub and approve.
const WAIT: Duration = Duration::from_secs(15 * 60);

/// A sign-in the browser can be sent to.
pub(super) struct Attempt {
    pub url: String,
    loopback: Arc<Loopback>,
    verifier: Secret,
}

impl Attempt {
    /// Asks the server at `base` how to sign in there, and listens for the
    /// browser. `None` when the server or this computer can't do it: the
    /// device flow is the way then. Blocks.
    pub fn new(base: &str) -> Result<Option<Self>, cloud::Error> {
        let Some(app) = cloud::browser_sign_in(base)? else {
            return Ok(None);
        };
        let (Ok(verifier), Ok(nonce)) = (loopback::random(32), loopback::random(32)) else {
            return Ok(None);
        };
        let pages = Pages {
            done: t!("teams-browser-page-done"),
            refused: t!("teams-browser-page-refused"),
        };
        // The server reads the port out of the state.
        let state = |port| format!("app.{port}.{nonce}");
        let Ok(loopback) = Loopback::open(state, pages) else {
            return Ok(None);
        };
        Ok(Some(Self {
            url: authorize_url(&app, loopback.state(), &verifier),
            loopback: Arc::new(loopback),
            verifier: verifier.into(),
        }))
    }

    /// Waits for the browser to come back. Dropping the wait stops listening.
    pub async fn wait(self, cx: &AsyncApp) -> Result<GitHubProof, Ended> {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            let loopback = self.loopback.clone();
            match cx.background_spawn(async move { loopback.poll() }).await {
                Some(back) => return proof(back, self.verifier),
                None => cx.background_executor().timer(loopback::POLL).await,
            }
        }
        Err(Ended::Unanswered)
    }
}

fn proof(back: Back, verifier: Secret) -> Result<GitHubProof, Ended> {
    match back {
        Back::Code(code) => Ok(GitHubProof::Code {
            code: code.into(),
            verifier,
        }),
        Back::Refused { error, .. } if error == "access_denied" => Err(Ended::Denied),
        Back::Refused { error, .. } => Err(Ended::Failed(
            t!("cloud-github-answered", code = error).to_string(),
        )),
    }
}

/// GitHub's page for this sign-in.
fn authorize_url(app: &BrowserSignIn, state: &str, verifier: &str) -> String {
    let query = [
        ("client_id", app.client_id.as_str()),
        ("redirect_uri", &app.callback),
        ("scope", cloud::SCOPE),
        ("state", state),
        ("code_challenge", &loopback::challenge(verifier)),
        ("code_challenge_method", "S256"),
    ]
    .map(|(k, v)| format!("{k}={}", crate::doop::encode(v)))
    .join("&");
    format!("https://github.com/login/oauth/authorize?{query}")
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};

    use super::*;

    #[test]
    fn github_is_asked_with_a_challenge_and_never_the_verifier() {
        let app = BrowserSignIn {
            client_id: "Ov23".into(),
            callback: "https://app.arakun.ai/auth/github/callback".into(),
        };
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let url = authorize_url(&app, "app.49152.n", verifier);
        assert_eq!(
            url,
            "https://github.com/login/oauth/authorize?client_id=Ov23\
             &redirect_uri=https%3A%2F%2Fapp.arakun.ai%2Fauth%2Fgithub%2Fcallback\
             &scope=user%3Aemail&state=app.49152.n\
             &code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM\
             &code_challenge_method=S256"
        );
    }

    /// A server that answers one request with `body`.
    fn serve(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let _ = s.read(&mut [0u8; 4096]);
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        base
    }

    #[test]
    fn the_browser_brings_back_a_code_that_goes_with_the_challenge() {
        let base = serve(
            r#"{"github_client_id": "Ov23", "github_callback": "https://a.example/auth/github/callback"}"#,
        );
        let attempt = Attempt::new(&base).unwrap().unwrap();
        let asked = |name: &str| {
            let (_, query) = attempt.url.split_once('?').unwrap();
            query
                .split('&')
                .filter_map(|p| p.split_once('='))
                .find(|(k, _)| *k == name)
                .unwrap()
                .1
                .to_string()
        };
        let state = asked("state");
        // What the server's callback reads (`APP_STATE` in cloud/src/web_auth.ts).
        let parts: Vec<&str> = state.split('.').collect();
        let ["app", port, nonce] = parts[..] else {
            panic!("{state}");
        };
        assert_eq!(nonce.len(), 43);
        let mut page = TcpStream::connect(("127.0.0.1", port.parse().unwrap())).unwrap();
        write!(
            page,
            "GET /callback?code=c0de&state={state} HTTP/1.1\r\n\r\n"
        )
        .unwrap();
        let back = loop {
            match attempt.loopback.poll() {
                Some(back) => break back,
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let challenge = asked("code_challenge");
        let Ok(GitHubProof::Code { code, verifier }) = proof(back, attempt.verifier) else {
            panic!("no code");
        };
        assert_eq!(code.expose(), "c0de");
        assert_eq!(loopback::challenge(verifier.expose()), challenge);
    }

    #[test]
    fn a_server_that_cannot_do_it_leaves_the_device_flow() {
        let older = serve(r#"{"github_client_id": "Ov23"}"#);
        assert!(Attempt::new(&older).unwrap().is_none());
    }

    #[test]
    fn a_refusal_on_github_is_told_from_a_failure() {
        let refused = |error: &str| {
            proof(
                Back::Refused {
                    error: error.into(),
                    description: None,
                },
                "v".into(),
            )
        };
        assert!(matches!(refused("access_denied"), Err(Ended::Denied)));
        assert!(matches!(refused("failed"), Err(Ended::Failed(e)) if e.contains("failed")));
        assert_eq!(
            proof(Back::Code("c".into()), "v".into()).ok(),
            Some(GitHubProof::Code {
                code: "c".into(),
                verifier: "v".into()
            })
        );
    }
}
