//! The network: one HTTP client for the process (connections are kept open and reused, as
//! a browser does) and an HTTP cache on disk that follows the response headers:
//! `Cache-Control` max-age / no-cache / no-store, `Expires`, and revalidation with
//! `ETag` / `Last-Modified` (a 304 keeps the stored body).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The user agent of the Chrome version lienzo matches.
pub const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0 Safari/537.36";

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .save_redirect_history(true)
            .user_agent(USER_AGENT)
            .max_idle_connections(256)
            .max_idle_connections_per_host(16)
            .build()
            .into()
    })
}

/// A fetched resource: its body and the URL it came from after redirects.
pub struct Fetched {
    pub body: Vec<u8>,
    pub url: String,
    /// served from the cache without asking the server
    pub fresh: bool,
}

/// What the cache keeps next to a body.
#[derive(Default)]
struct Meta {
    /// unix seconds until which the body is fresh
    fresh_until: u64,
    etag: Option<String>,
    last_modified: Option<String>,
    /// the URL after redirects
    url: String,
    /// an error status: nothing usable, until fresh_until
    failed: bool,
}

impl Meta {
    fn parse(s: &str) -> Meta {
        let mut m = Meta::default();
        for line in s.lines() {
            let Some((k, v)) = line.split_once(' ') else {
                continue;
            };
            match k {
                "fresh_until" => m.fresh_until = v.parse().unwrap_or(0),
                "etag" => m.etag = Some(v.to_string()),
                "last_modified" => m.last_modified = Some(v.to_string()),
                "url" => m.url = v.to_string(),
                "failed" => m.failed = v == "1",
                _ => {}
            }
        }
        m
    }

    fn write(&self) -> String {
        let mut s = format!(
            "fresh_until {}\nurl {}\nfailed {}\n",
            self.fresh_until, self.url, self.failed as u8
        );
        if let Some(e) = &self.etag {
            s += &format!("etag {e}\n");
        }
        if let Some(l) = &self.last_modified {
            s += &format!("last_modified {l}\n");
        }
        s
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn key(url: &str) -> String {
    format!(
        "{:016x}",
        url.bytes()
            .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64)
                .wrapping_mul(0x100000001b3))
    )
}

/// How long a response stays fresh (RFC 9111 §4.2): no-store and no-cache never, max-age,
/// else Expires, else 10 % of the time since Last-Modified (the heuristic Chrome uses).
fn freshness(h: &ureq::http::HeaderMap) -> Option<u64> {
    let get = |n: &str| {
        h.get(n)
            .and_then(|v| v.to_str().ok())
            .map(str::to_ascii_lowercase)
    };
    let cc = get("cache-control").unwrap_or_default();
    if cc.contains("no-store") {
        return None;
    }
    if cc.contains("no-cache") {
        return Some(0);
    }
    for d in cc.split(',') {
        if let Some(v) = d.trim().strip_prefix("max-age=") {
            return Some(v.trim_matches('"').parse().unwrap_or(0));
        }
    }
    let date = get("date").and_then(|d| httpdate(&d)).unwrap_or_else(now);
    if let Some(e) = get("expires") {
        return Some(httpdate(&e).map_or(0, |e| e.saturating_sub(date)));
    }
    if let Some(lm) = get("last-modified").and_then(|l| httpdate(&l)) {
        return Some(date.saturating_sub(lm) / 10);
    }
    Some(0)
}

/// An IMF-fixdate (`Sun, 06 Nov 1994 08:49:37 GMT`) as unix seconds.
fn httpdate(s: &str) -> Option<u64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 5 {
        return None;
    }
    let day: u64 = p[1].parse().ok()?;
    let mon = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| p[2].to_ascii_lowercase().starts_with(m))? as u64
        + 1;
    let year: u64 = p[3].parse().ok()?;
    let t: Vec<u64> = p[4].split(':').filter_map(|x| x.parse().ok()).collect();
    if t.len() != 3 {
        return None;
    }
    // days from the civil date (Howard Hinnant's algorithm)
    let (y, m) = if mon <= 2 {
        (year - 1, mon + 9)
    } else {
        (year, mon - 3)
    };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + t[0] * 3600 + t[1] * 60 + t[2])
}

/// `url` through the HTTP cache in `dir`: a fresh entry without asking, a stale one
/// revalidated (a 304 keeps it), else fetched. When the network fails a stored body is
/// still served.
pub fn fetch(dir: &Path, url: &str) -> Option<Fetched> {
    // validated moments ago (by `prefetch`, for this same page load): no need to ask again
    if let Some(f) = recent()
        .lock()
        .unwrap()
        .get(url)
        .filter(|r| r.0.elapsed() < RECENT)
        .map(|r| r.1.clone())
    {
        return f.map(|(body, url)| Fetched {
            body,
            url,
            fresh: true,
        });
    }
    let r = fetch_uncached(dir, url);
    recent().lock().unwrap().insert(
        url.to_string(),
        (
            std::time::Instant::now(),
            r.as_ref().map(|f| (f.body.clone(), f.url.clone())),
        ),
    );
    r
}

/// How long a validated response is reused without asking: one page load.
const RECENT: Duration = Duration::from_secs(10);

type Recent = std::collections::HashMap<String, (std::time::Instant, Option<(Vec<u8>, String)>)>;

fn recent() -> &'static std::sync::Mutex<Recent> {
    static R: OnceLock<std::sync::Mutex<Recent>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Forgets what `fetch` validated for the current page load (call before the next one).
pub fn new_page() {
    recent().lock().unwrap().clear();
}

/// Fetches `urls` concurrently (a few connections per host, as a browser does), so the
/// page's own fetches find them ready.
pub fn prefetch(dir: &Path, urls: &[String]) {
    let mut seen = std::collections::HashSet::new();
    let urls: Vec<&String> = urls
        .iter()
        .filter(|u| u.starts_with("http") && seen.insert(u.as_str()))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..urls.len().min(32) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(u) = urls.get(i) else { break };
                    let _ = fetch(dir, u);
                }
            });
        }
    });
}

fn fetch_uncached(dir: &Path, url: &str) -> Option<Fetched> {
    let path: PathBuf = dir.join(key(url));
    let meta_path = path.with_extension("meta");
    let meta = std::fs::read_to_string(&meta_path)
        .ok()
        .map(|s| Meta::parse(&s));
    let body = std::fs::read(&path).ok();
    if let Some(m) = &meta
        && m.fresh_until > now()
    {
        if m.failed {
            return None;
        }
        if let Some(b) = &body {
            return Some(Fetched {
                body: b.clone(),
                url: if m.url.is_empty() {
                    url.to_string()
                } else {
                    m.url.clone()
                },
                fresh: true,
            });
        }
    }
    let t = std::time::Instant::now();
    let mut req = agent().get(url).header("Accept", "*/*");
    if let (Some(m), Some(_)) = (&meta, &body) {
        if let Some(e) = &m.etag {
            req = req.header("If-None-Match", e);
        }
        if let Some(l) = &m.last_modified {
            req = req.header("If-Modified-Since", l);
        }
    }
    let res = req.call();
    if std::env::var_os("LZ_NET").is_some() {
        eprintln!(
            "net {:?} {} {url}",
            t.elapsed(),
            res.as_ref().map(|r| r.status().as_u16()).unwrap_or(0)
        );
    }
    let mut res = match res {
        Ok(r) => r,
        // offline: what we have, stale or not
        Err(_) => {
            return body.map(|b| Fetched {
                body: b,
                url: url.to_string(),
                fresh: false,
            });
        }
    };
    let status = res.status().as_u16();
    let fresh_for = freshness(res.headers());
    let final_url = {
        use ureq::ResponseExt;
        res.get_redirect_history()
            .and_then(|h| h.last())
            .map(|u| u.to_string())
            .unwrap_or_else(|| url.to_string())
    };
    let header = |n: &str| {
        res.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let (etag, last_modified) = (header("etag"), header("last-modified"));
    let _ = std::fs::create_dir_all(dir);
    if status == 304
        && let (Some(b), Some(mut m)) = (body, meta)
    {
        m.fresh_until = now() + fresh_for.unwrap_or(0);
        if etag.is_some() {
            m.etag = etag;
        }
        let _ = std::fs::write(&meta_path, m.write());
        return Some(Fetched {
            body: b,
            url: m.url.clone(),
            fresh: false,
        });
    }
    if status >= 400 {
        // an error status is remembered for a while (Chrome caches 404s by their headers too)
        let m = Meta {
            fresh_until: now() + fresh_for.unwrap_or(0).max(600),
            url: final_url,
            failed: true,
            ..Meta::default()
        };
        let _ = std::fs::write(&meta_path, m.write());
        let _ = std::fs::write(&path, b"");
        return None;
    }
    let mut out = Vec::new();
    res.body_mut()
        .as_reader()
        .take(256 << 20)
        .read_to_end(&mut out)
        .ok()?;
    if let Some(secs) = fresh_for {
        let m = Meta {
            fresh_until: now() + secs,
            etag,
            last_modified,
            url: final_url.clone(),
            failed: false,
        };
        let _ = std::fs::write(&path, &out);
        let _ = std::fs::write(&meta_path, m.write());
    }
    Some(Fetched {
        body: out,
        url: final_url,
        fresh: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_dates() {
        assert_eq!(httpdate("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(httpdate("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
    }

    #[test]
    fn meta_round_trip() {
        let m = Meta {
            fresh_until: 5,
            etag: Some("\"a b\"".into()),
            last_modified: None,
            url: "https://x/y".into(),
            failed: false,
        };
        let p = Meta::parse(&m.write());
        assert_eq!(
            (p.fresh_until, p.etag.as_deref(), p.url.as_str(), p.failed),
            (5, Some("\"a b\""), "https://x/y", false)
        );
    }
}
