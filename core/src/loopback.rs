//! Where a sign-in in the browser comes back to: a listener on 127.0.0.1 that
//! lives only for the sign-in, and the PKCE pair that makes the code it brings
//! useless to anyone else.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use gpui::SharedString;
use sha2::Digest as _;

use crate::t;

/// How long to wait between two calls of [`Loopback::poll`].
pub const POLL: Duration = Duration::from_millis(150);
/// A browser may open a connection ahead of time and send nothing on it. The
/// request waits behind it, so it does not get long.
const READ_WAIT: Duration = Duration::from_secs(1);

/// `bytes` random bytes in base64url. 32 of them make a PKCE verifier.
pub fn random(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(B64.encode(buf))
}

/// The S256 challenge of a PKCE verifier.
pub fn challenge(verifier: &str) -> String {
    B64.encode(sha2::Sha256::digest(verifier.as_bytes()))
}

/// What the browser shows once it is back.
pub struct Pages {
    pub done: SharedString,
    pub refused: SharedString,
}

/// How the browser came back.
#[derive(Debug, PartialEq)]
pub enum Back {
    Code(String),
    /// The server or the user said no: OAuth's error code, and its words when
    /// it gave any.
    Refused {
        error: String,
        description: Option<String>,
    },
}

pub struct Loopback {
    listener: TcpListener,
    port: u16,
    state: String,
    issuer: Option<String>,
    pages: Pages,
}

impl Loopback {
    /// Listens on a free port. `state` makes the sign-in's `state`, given the
    /// port.
    pub fn open(state: impl FnOnce(u16) -> String, pages: Pages) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            port,
            state: state(port),
            issuer: None,
            pages,
        })
    }

    /// Passes over a callback that says it is from another server than
    /// `issuer` (RFC 9207).
    pub fn from_issuer(mut self, issuer: &str) -> Self {
        self.issuer = Some(issuer.to_string());
        self
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn state(&self) -> &str {
        &self.state
    }

    /// Answers the connections that came in, and says how the browser came
    /// back once one of them was it. Returns at once when there are none.
    pub fn poll(&self) -> Option<Back> {
        while let Ok((stream, _)) = self.listener.accept() {
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(READ_WAIT));
            let mut line = String::new();
            // The first line holds everything; a longer one is not the callback.
            let _ = BufReader::new(&stream).take(16 * 1024).read_line(&mut line);
            let back = callback(&line, &self.state, self.issuer.as_deref());
            match &back {
                Some(Back::Code(_)) => respond(&stream, "200 OK", &self.pages.done),
                Some(Back::Refused { .. }) => respond(&stream, "200 OK", &self.pages.refused),
                // l10n: an HTTP status
                None => respond(&stream, "404 Not Found", &t!("doop-oauth-page-nothing")),
            }
            if back.is_some() {
                return back;
            }
        }
        None
    }
}

/// Reads `GET /callback?code=…&state=… HTTP/1.1`. `None` for a request that is
/// not the callback (a favicon), or has another state: it did not come from
/// the page this sign-in opened. One from another issuer did not come from
/// where the browser was sent.
fn callback(request_line: &str, state: &str, issuer: Option<&str>) -> Option<Back> {
    let mut parts = request_line.split_whitespace();
    let (Some("GET"), Some(target)) = (parts.next(), parts.next()) else {
        return None;
    };
    let query = target.strip_prefix("/callback?")?;
    let value = |name: &str| {
        query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| decode(v))
    };
    let elsewhere = |iss: String| issuer.is_some_and(|issuer| !same_id(&iss, issuer));
    if value("state").as_deref() != Some(state) || value("iss").is_some_and(elsewhere) {
        return None;
    }
    match (value("code"), value("error")) {
        (Some(code), _) if !code.is_empty() => Some(Back::Code(code)),
        (_, Some(error)) => Some(Back::Refused {
            error,
            description: value("error_description"),
        }),
        _ => None,
    }
}

/// The same identifier, give or take a trailing slash.
pub fn same_id(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// `%41` → `A`, `+` → a space: a query value as the browser sent it.
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(mut stream: &TcpStream, status: &str, line: &str) {
    // A translation is text, not markup.
    let line = line
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let page = format!(
        // l10n: the page's markup; its words are `line`
        "<!doctype html><meta charset=\"utf-8\"><title>Arakun</title>\
         <body style=\"font:16px system-ui;background:#0b0b0b;color:#fff;display:grid;place-items:center;height:100vh;margin:0\">\
         <p>{line}</p></body>"
    );
    let _ = write!(
        stream,
        // l10n: an HTTP response
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_the_one_of_rfc_7636() {
        // Appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(random(32).unwrap().len(), 43);
    }

    #[test]
    fn only_this_sign_ins_callback_counts() {
        assert_eq!(
            callback(
                "GET /callback?code=a%2Fb+c&state=s1 HTTP/1.1\r\n",
                "s1",
                None
            ),
            Some(Back::Code("a/b c".into()))
        );
        assert_eq!(
            callback(
                "GET /callback?state=s1&error=access_denied&error_description=No+thanks HTTP/1.1",
                "s1",
                None
            ),
            Some(Back::Refused {
                error: "access_denied".into(),
                description: Some("No thanks".into()),
            })
        );
        for other in [
            "GET /callback?code=abc&state=other HTTP/1.1",
            "GET /callback?code=abc HTTP/1.1",
            "GET /callback?state=s1 HTTP/1.1",
            "GET /favicon.ico HTTP/1.1",
            "POST /callback?code=abc&state=s1 HTTP/1.1",
            "",
        ] {
            assert_eq!(callback(other, "s1", None), None, "{other}");
        }
    }

    #[test]
    fn a_callback_from_another_issuer_does_not_count() {
        let from = |iss: &str| {
            let line = format!("GET /callback?code=x&state=s1{iss} HTTP/1.1");
            callback(&line, "s1", Some("https://a.dev"))
        };
        assert_eq!(from(""), Some(Back::Code("x".into())));
        assert_eq!(
            from("&iss=https%3A%2F%2Fa.dev%2F"),
            Some(Back::Code("x".into()))
        );
        assert_eq!(from("&iss=https%3A%2F%2Fevil.dev"), None);
    }

    #[test]
    fn the_listener_hands_over_the_code() {
        let pages = Pages {
            done: "Signed in & done".into(),
            refused: "no".into(),
        };
        let back = Loopback::open(|port| format!("app.{port}.s1"), pages).unwrap();
        assert_eq!(back.poll(), None);
        let (port, state) = (back.port(), back.state().to_string());
        let browser = std::thread::spawn(move || {
            let get = |target: &str| {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(stream, "GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut page = String::new();
                let _ = stream.read_to_string(&mut page);
                page
            };
            (
                get("/favicon.ico"),
                get(&format!("/callback?code=c0de&state={state}")),
            )
        });
        let code = loop {
            match back.poll() {
                Some(b) => break b,
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        assert_eq!(code, Back::Code("c0de".into()));
        let (noise, page) = browser.join().unwrap();
        assert!(noise.starts_with("HTTP/1.1 404"));
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("Signed in &amp; done"));
    }
}
