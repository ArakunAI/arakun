//! `arakun crawl` on this machine: a polite, concurrent crawler for static
//! HTML sites. No token and no rate limit; pages that need JavaScript go
//! through Browser Run with `--render` (see `fetch.rs`).
//!
//! It reads robots.txt first. A site that says `Content-Signal: ai-input=no`
//! is not crawled, as Cloudflare's crawler would not crawl it either.

use std::collections::{HashSet, VecDeque};
use std::io::Read as _;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use globset::{Glob, GlobSet, GlobSetBuilder};
use url::Url;

/// Requests in flight at once to one host.
const HOST_CONCURRENCY: usize = 4;
/// Least time between two requests starting on a host.
const MIN_DELAY: Duration = Duration::from_millis(100);
/// The longest `Crawl-delay` that is waited out.
const MAX_DELAY: Duration = Duration::from_secs(10);
const PAGE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_PAGE_BYTES: u64 = 2 << 20;
const MAX_ROBOTS_BYTES: u64 = 512 * 1024;
const MAX_REDIRECTS: usize = 5;
/// Names this crawler answers to in robots.txt, besides `*`.
const AGENT_TOKENS: &[&str] = &["arakun-agent", "arakun"];

pub struct Options {
    pub url: String,
    pub limit: usize,
    pub depth: Option<u64>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

pub struct Page {
    pub url: String,
    pub text: String,
}

// ---- URLs ---------------------------------------------------------------

/// A URL as the crawler compares it: http(s) only, no fragment, an empty
/// path as `/`. The `url` crate already lowercases the host and drops a
/// default port.
fn normalize(raw: &str) -> Option<Url> {
    let mut u = Url::parse(raw.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return None;
    }
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    if u.query() == Some("") {
        u.set_query(None);
    }
    Some(u)
}

/// A link found on `base`, made absolute and normalized.
fn resolve(base: &Url, href: &str) -> Option<Url> {
    let href = href.trim();
    let lower = href.get(..11).unwrap_or(href).to_ascii_lowercase();
    if href.is_empty()
        || href.starts_with('#')
        || ["mailto:", "javascript:", "tel:", "data:", "sms:"]
            .iter()
            .any(|s| lower.starts_with(s))
    {
        return None;
    }
    normalize(base.join(href).ok()?.as_str())
}

/// The same site: same scheme family is not enough, host and port must match.
fn same_site(a: &Url, b: &Url) -> bool {
    a.host_str() == b.host_str() && a.port_or_known_default() == b.port_or_known_default()
}

/// Files that are not pages, which are not worth a request.
fn is_asset(u: &Url) -> bool {
    let name = u.path().rsplit('/').next().unwrap_or("");
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "svg"
            | "webp"
            | "avif"
            | "ico"
            | "pdf"
            | "zip"
            | "tar"
            | "gz"
            | "xz"
            | "bz2"
            | "css"
            | "js"
            | "mjs"
            | "map"
            | "json"
            | "xml"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "mp3"
            | "mp4"
            | "webm"
            | "wav"
            | "dmg"
            | "exe"
            | "deb"
            | "rpm"
            | "wasm"
    )
}

fn glob_set(patterns: &[String]) -> Result<Option<GlobSet>, String> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        b.add(Glob::new(p).map_err(|e| format!("bad glob {p:?}: {e}"))?);
    }
    b.build().map(Some).map_err(|e| e.to_string())
}

/// Include and exclude globs, matched against the whole URL and its path.
struct Filter {
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
}

impl Filter {
    fn new(include: &[String], exclude: &[String]) -> Result<Self, String> {
        Ok(Filter {
            include: glob_set(include)?,
            exclude: glob_set(exclude)?,
        })
    }

    fn allows(&self, u: &Url) -> bool {
        let hit = |set: &GlobSet| set.is_match(u.as_str()) || set.is_match(u.path());
        self.include.as_ref().is_none_or(hit) && !self.exclude.as_ref().is_some_and(hit)
    }
}

/// `href` values of the `<a>` tags in a page, in order.
fn extract_links(html: &str) -> Vec<String> {
    let bytes = html.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1].eq_ignore_ascii_case(&b'a') && {
            bytes[i + 2].is_ascii_whitespace()
        } {
            let start = i + 2;
            let end = tag_end(bytes, start);
            if let Some(href) = attr(&html[start..end], "href") {
                out.push(href);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Where the tag that starts at `from` ends: its `>` outside of quotes.
fn tag_end(bytes: &[u8], from: usize) -> usize {
    let mut quote = None;
    for (j, &b) in bytes.iter().enumerate().skip(from) {
        match (quote, b) {
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), _) if q == b => quote = None,
            (None, b'>') => return j,
            _ => {}
        }
    }
    bytes.len()
}

/// The value of attribute `name` in the inside of a tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(name) {
        let at = from + rel;
        let after = at + name.len();
        from = after;
        let boundary = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let Some(value) = tag[after..].trim_start().strip_prefix('=') else {
            continue;
        };
        if !boundary {
            continue;
        }
        let value = value.trim_start();
        let raw = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value
                .split(|c: char| c.is_ascii_whitespace() || c == '>')
                .next()
                .unwrap_or(""),
        };
        return Some(raw.replace("&amp;", "&"));
    }
    None
}

// ---- robots.txt and Content Signals -------------------------------------

/// The rules of robots.txt that apply to this crawler.
#[derive(Default, Debug, PartialEq)]
pub struct Robots {
    /// `(allow, pattern)`.
    rules: Vec<(bool, String)>,
    crawl_delay: Option<Duration>,
    /// `Content-Signal: ai-input=no` for this crawler.
    ai_input_denied: bool,
    /// The whole site is closed (robots.txt answered with a server error).
    closed: bool,
}

impl Robots {
    pub fn closed() -> Self {
        Robots {
            closed: true,
            ..Robots::default()
        }
    }

    /// Reads the groups for our agent names; if there are none, those for `*`.
    pub fn parse(text: &str) -> Self {
        #[derive(Default)]
        struct Group {
            agents: Vec<String>,
            rules: Vec<(bool, String)>,
            delay: Option<Duration>,
            ai_input: Option<bool>,
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut in_agents = false;
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            let Some((key, val)) = line.split_once(':') else {
                continue;
            };
            let (key, val) = (key.trim().to_ascii_lowercase(), val.trim());
            if key == "user-agent" {
                if !in_agents || groups.is_empty() {
                    groups.push(Group::default());
                }
                in_agents = true;
                groups
                    .last_mut()
                    .unwrap()
                    .agents
                    .push(val.to_ascii_lowercase());
                continue;
            }
            in_agents = false;
            let Some(g) = groups.last_mut() else { continue };
            match key.as_str() {
                "allow" if !val.is_empty() => g.rules.push((true, val.to_string())),
                "disallow" if !val.is_empty() => g.rules.push((false, val.to_string())),
                "crawl-delay" => {
                    g.delay = val
                        .parse::<f64>()
                        .ok()
                        .filter(|s| s.is_finite() && *s >= 0.0)
                        .map(|s| Duration::from_secs_f64(s.min(MAX_DELAY.as_secs_f64())));
                }
                "content-signal" => {
                    for part in val.split(',') {
                        if let Some((k, v)) = part.split_once('=')
                            && k.trim().eq_ignore_ascii_case("ai-input")
                        {
                            g.ai_input = Some(v.trim().eq_ignore_ascii_case("yes"));
                        }
                    }
                }
                _ => {}
            }
        }
        let named = |g: &&Group| g.agents.iter().any(|a| AGENT_TOKENS.contains(&a.as_str()));
        let mut chosen: Vec<&Group> = groups.iter().filter(named).collect();
        if chosen.is_empty() {
            chosen = groups
                .iter()
                .filter(|g| g.agents.iter().any(|a| a == "*"))
                .collect();
        }
        let mut r = Robots::default();
        for g in chosen {
            r.rules.extend(g.rules.iter().cloned());
            r.crawl_delay = g.delay.or(r.crawl_delay);
            if let Some(v) = g.ai_input {
                // A "no" in any matching group wins.
                r.ai_input_denied |= !v;
            }
        }
        r
    }

    /// Whether `path_and_query` may be fetched: the longest matching rule
    /// wins, and `Allow` wins a tie.
    pub fn allowed(&self, path_and_query: &str) -> bool {
        if self.closed {
            return false;
        }
        let best = self
            .rules
            .iter()
            .filter(|(_, p)| pattern_matches(p, path_and_query))
            .max_by_key(|(allow, p)| (p.len(), *allow));
        best.is_none_or(|(allow, _)| *allow)
    }

    pub fn ai_input_denied(&self) -> bool {
        self.ai_input_denied
    }

    /// The pause between requests: the site's, but never below ours.
    pub fn delay(&self) -> Duration {
        self.crawl_delay.unwrap_or_default().max(MIN_DELAY)
    }
}

/// robots.txt matching: a prefix, with `*` for any run and `$` for the end.
fn pattern_matches(pattern: &str, path: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = path;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(r) = rest.strip_prefix(part) else {
                return false;
            };
            rest = r;
        } else if i == parts.len() - 1 && anchored {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else {
                return false;
            };
            rest = &rest[at + part.len()..];
        }
    }
    !anchored || rest.is_empty()
}

fn path_and_query(u: &Url) -> String {
    match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_string(),
    }
}

fn fetch_robots(origin: &Url) -> Result<Robots, String> {
    let url = origin.join("/robots.txt").map_err(|e| e.to_string())?;
    let mut target = url;
    for _ in 0..=MAX_REDIRECTS {
        let mut resp = agent()
            .get(target.as_str())
            .call()
            .map_err(|e| format!("robots.txt: {e}"))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let next = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .and_then(|l| target.join(l).ok());
            match next {
                Some(n) => {
                    target = n;
                    continue;
                }
                None => return Ok(Robots::default()),
            }
        }
        return match status {
            200..=299 => {
                let mut text = String::new();
                let _ = resp
                    .body_mut()
                    .as_reader()
                    .take(MAX_ROBOTS_BYTES)
                    .read_to_string(&mut text);
                Ok(Robots::parse(&text))
            }
            // RFC 9309: a server error means "do not crawl"; no file means "all allowed".
            500..=599 => Ok(Robots::closed()),
            _ => Ok(Robots::default()),
        };
    }
    Ok(Robots::default())
}

// ---- pacing and scheduling ----------------------------------------------

/// Spaces out the starts of requests to one host.
struct Pacer {
    next: Instant,
    delay: Duration,
}

impl Pacer {
    fn new(delay: Duration, now: Instant) -> Self {
        Pacer { next: now, delay }
    }

    /// How long to wait before a request that is ready at `now`, and books its slot.
    fn reserve(&mut self, now: Instant) -> Duration {
        let start = self.next.max(now);
        self.next = start + self.delay;
        start - now
    }
}

/// Whether one more page may start: pages kept plus pages in flight must
/// stay under the cap, so a failure frees its slot for another URL.
fn may_start(done: usize, in_flight: usize, limit: usize) -> bool {
    done + in_flight < limit
}

/// Workers for a crawl: one host, so the per-host limit, and no more than pages.
fn workers_for(limit: usize) -> usize {
    HOST_CONCURRENCY.min(limit).max(1)
}

struct State {
    queue: VecDeque<(Url, u64, usize)>,
    seen: HashSet<String>,
    pages: Vec<(usize, Page)>,
    in_flight: usize,
    next_seq: usize,
    attempts: usize,
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(PAGE_TIMEOUT))
            // Redirects are followed by hand so each hop stays in scope and allowed.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(concat!(
                "Arakun-Agent/",
                env!("ARAKUN_VERSION"),
                " (+https://github.com/ArakunAI/arakun)"
            ))
            .build()
            .into()
    })
}

/// One page: its HTML and the URL it ended up at, or `None` if it is not
/// a page we may keep (error status, not HTML, out of scope, disallowed).
fn get_page(start: &Url, seed: &Url, robots: &Robots, filter: &Filter) -> Option<(Url, String)> {
    let mut url = start.clone();
    for _ in 0..=MAX_REDIRECTS {
        let mut resp = agent()
            .get(url.as_str())
            .header("Accept", "text/html,application/xhtml+xml")
            .call()
            .ok()?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let next = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .and_then(|l| resolve(&url, l))?;
            if !same_site(&next, seed)
                || !robots.allowed(&path_and_query(&next))
                || !filter.allows(&next)
            {
                return None;
            }
            url = next;
            continue;
        }
        if !(200..300).contains(&status) {
            return None;
        }
        let ctype = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ctype.is_empty() && !ctype.contains("html") {
            return None;
        }
        let mut bytes = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(MAX_PAGE_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        return Some((url, String::from_utf8_lossy(&bytes).into_owned()));
    }
    None
}

/// Crawls from `o.url` and returns the pages in the order they were reached.
pub fn crawl(o: &Options) -> Result<Vec<Page>, String> {
    let seed = normalize(&o.url).ok_or_else(|| format!("not an http(s) URL: {}", o.url))?;
    let filter = Filter::new(&o.include, &o.exclude)?;
    let robots = fetch_robots(&seed)?;
    if robots.ai_input_denied() {
        return Err(format!(
            "{} sets `Content-Signal: ai-input=no` in robots.txt; not crawling it",
            seed.host_str().unwrap_or("the site")
        ));
    }
    if !robots.allowed(&path_and_query(&seed)) {
        return Err(format!("robots.txt does not allow crawling {seed}"));
    }
    let limit = o.limit.max(1);
    let max_depth = o.depth.unwrap_or(u64::MAX);
    let pacer = Mutex::new(Pacer::new(robots.delay(), Instant::now()));

    let mut seen = HashSet::new();
    seen.insert(seed.to_string());
    let state = Mutex::new(State {
        queue: VecDeque::from([(seed.clone(), 0, 0)]),
        seen,
        pages: Vec::new(),
        in_flight: 0,
        next_seq: 1,
        attempts: 0,
    });
    let wake = Condvar::new();
    // Failed URLs free their slot, so bound the total work for sites of dead links.
    let max_attempts = limit.saturating_mul(4).saturating_add(8);

    std::thread::scope(|scope| {
        for _ in 0..workers_for(limit) {
            scope.spawn(|| {
                loop {
                    let (url, depth, seq) = {
                        let mut st = state.lock().unwrap();
                        loop {
                            let exhausted = st.attempts >= max_attempts || st.pages.len() >= limit;
                            if !exhausted
                                && may_start(st.pages.len(), st.in_flight, limit)
                                && let Some(item) = st.queue.pop_front()
                            {
                                st.in_flight += 1;
                                st.attempts += 1;
                                break item;
                            }
                            if st.in_flight == 0 && (exhausted || st.queue.is_empty()) {
                                wake.notify_all();
                                return;
                            }
                            st = wake.wait(st).unwrap();
                        }
                    };
                    let wait = pacer.lock().unwrap().reserve(Instant::now());
                    std::thread::sleep(wait);
                    let got = get_page(&url, &seed, &robots, &filter);

                    let mut st = state.lock().unwrap();
                    st.in_flight -= 1;
                    if let Some((final_url, html)) = got {
                        // A redirect's target counts as seen, so a link to it is not read twice.
                        let fresh = st.seen.insert(final_url.to_string()) || final_url == url;
                        if !fresh {
                            wake.notify_all();
                            continue;
                        }
                        if depth < max_depth {
                            for href in extract_links(&html) {
                                let Some(next) = resolve(&final_url, &href) else {
                                    continue;
                                };
                                if same_site(&next, &seed)
                                    && !is_asset(&next)
                                    && robots.allowed(&path_and_query(&next))
                                    && filter.allows(&next)
                                    && st.seen.insert(next.to_string())
                                {
                                    let n = st.next_seq;
                                    st.next_seq += 1;
                                    st.queue.push_back((next, depth + 1, n));
                                }
                            }
                        }
                        let text = crate::agent::web::html_to_markdown(&html);
                        st.pages.push((
                            seq,
                            Page {
                                url: final_url.to_string(),
                                text,
                            },
                        ));
                    }
                    wake.notify_all();
                }
            });
        }
    });
    let mut pages = state.into_inner().unwrap().pages;
    pages.sort_by_key(|(seq, _)| *seq);
    pages.truncate(limit);
    Ok(pages.into_iter().map(|(_, p)| p).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        normalize(s).unwrap()
    }

    #[test]
    fn normalizes_urls() {
        assert_eq!(
            u("HTTPS://Example.COM:443/a#top").as_str(),
            "https://example.com/a"
        );
        assert_eq!(u("https://example.com").as_str(), "https://example.com/");
        assert_eq!(
            u("https://example.com/a?").as_str(),
            "https://example.com/a"
        );
        assert_eq!(u("https://x.dev/a/./b/../c").as_str(), "https://x.dev/a/c");
        assert!(normalize("ftp://example.com/").is_none());
        assert!(normalize("not a url").is_none());
    }

    #[test]
    fn resolves_links() {
        let base = u("https://x.dev/docs/guide/");
        let r = |h: &str| resolve(&base, h).map(|u| u.to_string());
        assert_eq!(
            r("intro").as_deref(),
            Some("https://x.dev/docs/guide/intro")
        );
        assert_eq!(r("../api#s").as_deref(), Some("https://x.dev/docs/api"));
        assert_eq!(r("/a?b=1").as_deref(), Some("https://x.dev/a?b=1"));
        assert_eq!(r("//y.dev/z").as_deref(), Some("https://y.dev/z"));
        assert_eq!(r("#top"), None);
        assert_eq!(r("mailto:a@b.c"), None);
        assert_eq!(r("JavaScript:void(0)"), None);
        assert_eq!(r(""), None);
    }

    #[test]
    fn scope_is_the_same_host_and_port() {
        let seed = u("https://x.dev/docs");
        assert!(same_site(&seed, &u("https://x.dev/other")));
        assert!(same_site(&seed, &u("https://X.dev:443/")));
        assert!(!same_site(&seed, &u("https://blog.x.dev/")));
        assert!(!same_site(&seed, &u("https://x.dev:8443/")));
        assert!(!same_site(&seed, &u("https://evil.com/x.dev")));
    }

    #[test]
    fn skips_assets() {
        assert!(is_asset(&u("https://x.dev/a/logo.PNG")));
        assert!(is_asset(&u("https://x.dev/app.js?v=1")));
        assert!(!is_asset(&u("https://x.dev/docs/v1.2/intro")));
        assert!(!is_asset(&u("https://x.dev/docs/page.html")));
        assert!(!is_asset(&u("https://x.dev/")));
    }

    #[test]
    fn include_and_exclude_globs() {
        let f = Filter::new(&["**/docs/**".into()], &["**/docs/old/**".into()]).unwrap();
        assert!(f.allows(&u("https://x.dev/docs/a")));
        assert!(!f.allows(&u("https://x.dev/blog/a")));
        assert!(!f.allows(&u("https://x.dev/docs/old/a")));
        assert!(
            Filter::new(&[], &[])
                .unwrap()
                .allows(&u("https://x.dev/any"))
        );
        assert!(Filter::new(&["[".into()], &[]).is_err());
    }

    #[test]
    fn extracts_links_from_html() {
        let html = r#"
            <nav><a href="/a">A</a> <A class="x" HREF='/b?x=1&amp;y=2'>B</A>
            <a data-href="/no" href=/c>C</a>
            <a title="a > b" href="/d">D</a>
            <abbr href="/not-a-link">x</abbr> <a>no href</a>
            <a href="">empty</a></nav>"#;
        assert_eq!(extract_links(html), ["/a", "/b?x=1&y=2", "/c", "/d", ""]);
    }

    const ROBOTS: &str = "\
User-agent: *
Disallow: /private/
Allow: /private/open/
Disallow: /*.pdf$
Crawl-delay: 2
Content-Signal: search=yes, ai-train=no

User-agent: otherbot
Disallow: /
";

    #[test]
    fn robots_rules() {
        let r = Robots::parse(ROBOTS);
        assert!(r.allowed("/"));
        assert!(r.allowed("/docs/a"));
        assert!(!r.allowed("/private/x"));
        assert!(r.allowed("/private/open/x"));
        assert!(!r.allowed("/files/a.pdf"));
        assert!(r.allowed("/files/a.pdf?x=1"));
        assert!(!r.ai_input_denied());
        assert_eq!(r.delay(), Duration::from_secs(2));
    }

    #[test]
    fn robots_named_group_beats_star_and_groups_share_rules() {
        let r = Robots::parse(
            "User-agent: *\nDisallow: /\n\nUser-agent: Foo\nUser-agent: Arakun-Agent\nDisallow: /x\n",
        );
        assert!(r.allowed("/y"));
        assert!(!r.allowed("/x/1"));
    }

    #[test]
    fn robots_allow_wins_a_tie_and_empty_disallow_allows() {
        let r = Robots::parse("User-agent: *\nDisallow: /a\nAllow: /a\n");
        assert!(r.allowed("/a"));
        let r = Robots::parse("User-agent: *\nDisallow:\n");
        assert!(r.allowed("/anything"));
        assert_eq!(r.delay(), MIN_DELAY);
    }

    #[test]
    fn robots_content_signals() {
        let r = Robots::parse("User-agent: *\nContent-Signal: ai-train=no, ai-input=no\n");
        assert!(r.ai_input_denied());
        let r = Robots::parse("User-agent: *\nContent-Signal: ai-train=no, ai-input=yes\n");
        assert!(!r.ai_input_denied());
        // A signal for another agent does not apply to us.
        let r = Robots::parse("User-agent: other\nContent-Signal: ai-input=no\n");
        assert!(!r.ai_input_denied());
        let r = Robots::parse("User-agent: *\ncontent-signal: AI-INPUT=No\n");
        assert!(r.ai_input_denied());
    }

    #[test]
    fn robots_closed_site_allows_nothing_and_crawl_delay_is_capped() {
        assert!(!Robots::closed().allowed("/"));
        let r = Robots::parse("User-agent: *\nCrawl-delay: 9999\n");
        assert_eq!(r.delay(), MAX_DELAY);
    }

    #[test]
    fn robots_patterns() {
        assert!(pattern_matches("/a", "/abc"));
        assert!(pattern_matches("/*/edit", "/x/y/edit"));
        assert!(!pattern_matches("/*/edit", "/x/y"));
        assert!(pattern_matches("/a$", "/a"));
        assert!(!pattern_matches("/a$", "/ab"));
        assert!(pattern_matches("/*.php$", "/i/x.php"));
        assert!(!pattern_matches("/*.php$", "/i/x.php5"));
    }

    #[test]
    fn pacer_spaces_requests() {
        let t0 = Instant::now();
        let mut p = Pacer::new(Duration::from_millis(100), t0);
        assert_eq!(p.reserve(t0), Duration::ZERO);
        assert_eq!(p.reserve(t0), Duration::from_millis(100));
        assert_eq!(p.reserve(t0), Duration::from_millis(200));
        // Later than the booked slots: no wait.
        assert_eq!(p.reserve(t0 + Duration::from_secs(5)), Duration::ZERO);
    }

    #[test]
    fn page_cap_and_concurrency() {
        assert!(may_start(0, 0, 1));
        assert!(!may_start(0, 1, 1));
        assert!(!may_start(3, 0, 3));
        assert!(may_start(2, 0, 3));
        assert!(!may_start(2, 1, 3));
        assert_eq!(workers_for(1), 1);
        assert_eq!(workers_for(100), HOST_CONCURRENCY);
    }
}
