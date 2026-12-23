//! `arakun crawl` on this machine: a polite, concurrent crawler for static
//! HTML sites. No token and no rate limit; pages that need JavaScript go
//! through Browser Run with `--render` (see `fetch.rs`).
//!
//! It reads robots.txt first. A site that says `Content-Signal: ai-input=no`
//! is not crawled, as Cloudflare's crawler would not crawl it either.

use std::collections::{HashSet, VecDeque};
use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use globset::{Glob, GlobSet, GlobSetBuilder};
use url::{Host, Url};

/// Requests in flight at once to one host.
const HOST_CONCURRENCY: usize = 4;
/// Least time between two requests starting on a host.
const MIN_DELAY: Duration = Duration::from_millis(100);
/// The longest `Crawl-delay` that is waited out; a site that asks for more is not crawled.
const MAX_DELAY: Duration = Duration::from_secs(60);
/// The most pages one crawl may ask for.
pub const MAX_LIMIT: usize = 500;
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

#[derive(Debug)]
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

/// Whether `other` is on the seed's site: the same host and port, or the
/// same host moved from http to https (the usual upgrade).
fn same_site(seed: &Url, other: &Url) -> bool {
    seed.host_str() == other.host_str()
        && (seed.port_or_known_default() == other.port_or_known_default()
            || (seed.scheme() == "http"
                && other.scheme() == "https"
                && seed.port().is_none()
                && other.port().is_none()))
}

// ---- private networks ---------------------------------------------------

fn public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        // 100.64.0.0/10, carrier-grade NAT
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        // 192.0.0.0/24, 198.18.0.0/15, and 240.0.0.0/4
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] & 0xfe) == 18)
        || o[0] >= 240)
}

/// Whether an address is on the public internet. Addresses that carry an
/// IPv4 address (mapped, compatible, NAT64, 6to4) are judged by it.
fn is_public_ip(ip: IpAddr) -> bool {
    let v6 = match ip {
        IpAddr::V4(v4) => return public_v4(v4),
        IpAddr::V6(v6) => v6,
    };
    let s = v6.segments();
    let v4 = |hi: u16, lo: u16| Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    if s[..5] == [0; 5] && (s[5] == 0xffff || s[5] == 0) {
        return public_v4(v4(s[6], s[7]));
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0; 4] {
        return public_v4(v4(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        return public_v4(v4(s[1], s[2]));
    }
    !(v6.is_unspecified()
        || v6.is_loopback()
        || v6.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80)
}

type Lookup<'a> = &'a dyn Fn(&str, u16) -> std::io::Result<Vec<IpAddr>>;

/// Fails if the URL's host is, or resolves to, a non-public address, so a
/// crawl can't be pointed at the machine's own network.
fn require_public(url: &Url, lookup: Lookup) -> Result<(), String> {
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs = match url.host() {
        Some(Host::Ipv4(ip)) => vec![IpAddr::V4(ip)],
        Some(Host::Ipv6(ip)) => vec![IpAddr::V6(ip)],
        Some(Host::Domain(d)) => lookup(d, port).map_err(|e| format!("cannot resolve {d}: {e}"))?, // l10n: CLI error text.
        None => return Err(format!("no host in {url}")), // l10n: CLI error text.
    };
    if addrs.is_empty() {
        return Err(format!("cannot resolve {}", url.host_str().unwrap_or(""))); // l10n: CLI error text.
    }
    match addrs.iter().find(|a| !is_public_ip(**a)) {
        Some(a) => Err(format!(
            "{} is on a private network ({a}); not crawling it", // l10n: CLI error text.
            url.host_str().unwrap_or("")
        )),
        None => Ok(()),
    }
}

fn require_public_dns(url: &Url) -> Result<(), String> {
    require_public(url, &|host, port| {
        Ok((host, port).to_socket_addrs()?.map(|a| a.ip()).collect())
    })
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
        b.add(Glob::new(p).map_err(|e| format!("bad glob {p:?}: {e}"))?); // l10n: CLI error text.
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
}

/// Percent-encoding in one form, so `/caf%c3%a9`, `/café` and `/%7Euser`
/// match `/~user`: unreserved characters decoded, other bytes as `%XX`.
fn normalize_pct(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let hex = (b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit())
        .then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok())
        .flatten()
        .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) if v.is_ascii_alphanumeric() || matches!(v, b'-' | b'.' | b'_' | b'~') => {
                out.push(v as char);
                i += 3;
            }
            Some(v) => {
                out.push_str(&format!("%{v:02X}"));
                i += 3;
            }
            None if b >= 0x80 => {
                out.push_str(&format!("%{b:02X}"));
                i += 1;
            }
            None => {
                out.push(b as char);
                i += 1;
            }
        }
    }
    out
}

impl Robots {
    /// Reads the groups for our agent names; if there are none, those for `*`.
    pub fn parse(text: &str) -> Self {
        #[derive(Default)]
        struct Group {
            agents: Vec<String>,
            rules: Vec<(bool, String)>,
            delay: Option<Duration>,
            ai_input: Option<bool>,
        }
        // A byte order mark would hide the first `User-agent`.
        let text = text.trim_start_matches('\u{feff}');
        let mut groups: Vec<Group> = Vec::new();
        let mut in_agents = false;
        // `Content-Signal` lines before any `User-agent` are for the whole site.
        let mut site_ai_input: Option<bool> = None;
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
            if key == "content-signal" {
                // "no" beats "yes", wherever they come from.
                let slot = match groups.last_mut() {
                    Some(g) => &mut g.ai_input,
                    None => &mut site_ai_input,
                };
                for part in val.split(',') {
                    if let Some((k, v)) = part.split_once('=')
                        && k.trim().eq_ignore_ascii_case("ai-input")
                    {
                        let yes = v.trim().eq_ignore_ascii_case("yes");
                        *slot = Some(slot.unwrap_or(true) && yes);
                    }
                }
                continue;
            }
            let Some(g) = groups.last_mut() else { continue };
            match key.as_str() {
                "allow" if !val.is_empty() => g.rules.push((true, normalize_pct(val))),
                "disallow" if !val.is_empty() => g.rules.push((false, normalize_pct(val))),
                "crawl-delay" => {
                    g.delay = val
                        .parse::<f64>()
                        .ok()
                        .filter(|s| s.is_finite() && *s >= 0.0)
                        .map(|s| Duration::from_secs_f64(s.min(1e6)));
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
        let mut r = Robots {
            ai_input_denied: site_ai_input == Some(false),
            ..Robots::default()
        };
        for g in chosen {
            r.rules.extend(g.rules.iter().cloned());
            r.crawl_delay = g.delay.or(r.crawl_delay);
            // A "no" in any matching group wins.
            r.ai_input_denied |= g.ai_input == Some(false);
        }
        r
    }

    /// Whether `path_and_query` may be fetched: the longest matching rule
    /// wins, and `Allow` wins a tie.
    pub fn allowed(&self, path_and_query: &str) -> bool {
        let path = normalize_pct(path_and_query);
        let best = self
            .rules
            .iter()
            .filter(|(_, p)| pattern_matches(p, &path))
            .max_by_key(|(allow, p)| (p.len(), *allow));
        best.is_none_or(|(allow, _)| *allow)
    }

    pub fn ai_input_denied(&self) -> bool {
        self.ai_input_denied
    }

    /// The pause between requests: the site's, but never below ours. A site
    /// that asks for more than we wait is not crawled, rather than crawled faster.
    pub fn delay(&self) -> Result<Duration, String> {
        let asked = self.crawl_delay.unwrap_or_default();
        if asked > MAX_DELAY {
            return Err(format!(
                "robots.txt asks for a Crawl-delay of {} s, more than the {} s we wait; not crawling it", // l10n: CLI error text.
                asked.as_secs(),
                MAX_DELAY.as_secs()
            ));
        }
        Ok(asked.max(MIN_DELAY))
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
        require_public_dns(&target)?;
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
                .and_then(|l| normalize(target.join(l).ok()?.as_str()));
            match next {
                Some(n) => {
                    target = n;
                    continue;
                }
                None => {
                    return Err(format!(
                        "robots.txt redirects ({status}) without a usable target; not crawling" // l10n: CLI error text.
                    ));
                }
            }
        }
        if !robots_status_readable(status)? {
            return Ok(Robots::default());
        }
        let mut bytes = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(MAX_ROBOTS_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("robots.txt: {e}"))?;
        return Ok(Robots::parse(&String::from_utf8_lossy(&bytes)));
    }
    Err("robots.txt redirects too many times; not crawling".into()) // l10n: CLI error text.
}

/// What robots.txt's status means: `Ok(true)` read it, `Ok(false)` there is
/// none (everything is allowed), `Err` the site does not say, so we don't crawl.
fn robots_status_readable(status: u16) -> Result<bool, String> {
    match status {
        200..=299 => Ok(true),
        401 | 403 | 429 | 500..=599 => Err(format!(
            "robots.txt answered {status}, so the site's rules are unknown; not crawling it" // l10n: CLI error text.
        )),
        _ => Ok(false),
    }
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
    /// Why the first URL could not be read, to say so if nothing else was.
    seed_error: Option<String>,
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(crate::tls::config())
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

/// One page: its HTML and the URL it ended up at, or why it is not a page
/// we may keep (error status, not HTML, out of scope, disallowed, private).
/// Every request, redirect hops included, waits for its turn in `pacer`.
fn get_page(
    start: &Url,
    seed: &Url,
    robots: &Robots,
    filter: &Filter,
    pacer: &Mutex<Pacer>,
) -> Result<(Url, String), String> {
    let mut url = start.clone();
    for _ in 0..=MAX_REDIRECTS {
        require_public_dns(&url)?;
        let wait = pacer.lock().unwrap().reserve(Instant::now());
        std::thread::sleep(wait);
        let mut resp = agent()
            .get(url.as_str())
            .header("Accept", "text/html,application/xhtml+xml")
            .call()
            .map_err(|e| format!("{url}: {e}"))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let next = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .and_then(|l| resolve(&url, l))
                .ok_or_else(|| format!("{url} redirects ({status}) without a usable target"))?; // l10n: CLI error text.
            if !same_site(seed, &next) {
                return Err(format!(
                    "{url} redirects to {next}, which is outside the site; crawl that URL instead" // l10n: CLI error text.
                ));
            }
            if !robots.allowed(&path_and_query(&next)) || !filter.allows(&next) {
                return Err(format!("{url} redirects to {next}, which is not allowed")); // l10n: CLI error text.
            }
            url = next;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("{url} answered {status}"));
        }
        let ctype = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !ctype.is_empty() && !ctype.contains("html") {
            return Err(format!("{url} is not HTML ({ctype})")); // l10n: CLI error text.
        }
        let mut bytes = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(MAX_PAGE_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{url}: {e}"))?;
        return Ok((url, String::from_utf8_lossy(&bytes).into_owned()));
    }
    Err(format!("{start} redirects too many times")) // l10n: CLI error text.
}

/// Crawls from `o.url` and returns the pages in the order they were reached.
pub fn crawl(o: &Options) -> Result<Vec<Page>, String> {
    if o.limit > MAX_LIMIT {
        return Err(format!(
            "--limit {} is more than the {MAX_LIMIT} pages one local crawl may read", // l10n: CLI error text.
            o.limit
        ));
    }
    let seed = normalize(&o.url).ok_or_else(|| format!("not an http(s) URL: {}", o.url))?; // l10n: CLI error text.
    let filter = Filter::new(&o.include, &o.exclude)?;
    require_public_dns(&seed)?;
    let robots = fetch_robots(&seed)?;
    if robots.ai_input_denied() {
        return Err(format!(
            "{} sets `Content-Signal: ai-input=no` in robots.txt; not crawling it", // l10n: CLI error text.
            seed.host_str().unwrap_or("the site") // l10n: CLI error text.
        ));
    }
    if !robots.allowed(&path_and_query(&seed)) {
        return Err(format!("robots.txt does not allow crawling {seed}")); // l10n: CLI error text.
    }
    let limit = o.limit.max(1);
    let max_depth = o.depth.unwrap_or(u64::MAX);
    let pacer = Mutex::new(Pacer::new(robots.delay()?, Instant::now()));

    let mut seen = HashSet::new();
    seen.insert(seed.to_string());
    let state = Mutex::new(State {
        queue: VecDeque::from([(seed.clone(), 0, 0)]),
        seen,
        pages: Vec::new(),
        in_flight: 0,
        next_seq: 1,
        attempts: 0,
        seed_error: None,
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
                    let got = get_page(&url, &seed, &robots, &filter, &pacer);

                    let mut st = state.lock().unwrap();
                    st.in_flight -= 1;
                    if let Err(why) = &got
                        && seq == 0
                    {
                        st.seed_error = Some(why.clone());
                    }
                    if let Ok((final_url, html)) = got {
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
                                if same_site(&seed, &next)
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
    let State {
        mut pages,
        seed_error,
        ..
    } = state.into_inner().unwrap();
    if pages.is_empty() {
        return Err(seed_error.unwrap_or_else(|| format!("no page could be read from {seed}"))); // l10n: CLI error text.
    }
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
        assert_eq!(r.delay(), Ok(Duration::from_secs(2)));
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
        assert_eq!(r.delay(), Ok(MIN_DELAY));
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
    fn robots_site_wide_signal_and_no_beats_yes() {
        let r = Robots::parse("Content-Signal: ai-input=no\nUser-agent: *\nAllow: /\n");
        assert!(r.ai_input_denied());
        let r = Robots::parse("User-agent: *\nContent-Signal: ai-input=yes, ai-input=no\n");
        assert!(r.ai_input_denied());
        let r = Robots::parse(
            "User-agent: *\nContent-Signal: ai-input=no\nContent-Signal: ai-input=yes\n",
        );
        assert!(r.ai_input_denied());
        let r = Robots::parse("Content-Signal: ai-input=yes\nUser-agent: *\n");
        assert!(!r.ai_input_denied());
    }

    #[test]
    fn robots_byte_order_mark_keeps_the_first_group() {
        let r = Robots::parse("\u{feff}User-agent: *\nDisallow: /secret\n");
        assert!(!r.allowed("/secret"));
    }

    #[test]
    fn robots_percent_encoding_is_compared_in_one_form() {
        let r =
            Robots::parse("User-agent: *\nDisallow: /café\nDisallow: /%7Euser\nDisallow: /a%2fb\n");
        assert!(!r.allowed("/caf%C3%A9"));
        assert!(!r.allowed("/caf%c3%a9/x"));
        assert!(!r.allowed("/~user/x"));
        assert!(!r.allowed("/a%2Fb"));
        assert!(r.allowed("/a/b"));
        assert_eq!(normalize_pct("/%7euser%zz%4"), "/~user%zz%4");
    }

    #[test]
    fn crawl_delay_up_to_the_cap_is_kept_and_above_is_refused() {
        let r = Robots::parse("User-agent: *\nCrawl-delay: 60\n");
        assert_eq!(r.delay(), Ok(MAX_DELAY));
        let r = Robots::parse("User-agent: *\nCrawl-delay: 61\n");
        assert!(r.delay().is_err());
        let r = Robots::parse("User-agent: *\nCrawl-delay: 1e300\n");
        assert!(r.delay().is_err());
    }

    #[test]
    fn robots_status_decides_whether_to_crawl() {
        assert_eq!(robots_status_readable(200), Ok(true));
        assert_eq!(robots_status_readable(404), Ok(false));
        assert_eq!(robots_status_readable(410), Ok(false));
        for s in [401, 403, 429, 500, 503] {
            assert!(robots_status_readable(s).is_err(), "{s}");
        }
    }

    #[test]
    fn private_addresses_are_not_public() {
        let ip = |s: &str| is_public_ip(s.parse().unwrap());
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.255",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "fc00::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
        ] {
            assert!(!ip(bad), "{bad}");
        }
        for good in [
            "1.1.1.1",
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(ip(good), "{good}");
        }
    }

    #[test]
    fn hosts_are_resolved_and_refused_if_any_address_is_private() {
        let lookup = |host: &str, _| -> std::io::Result<Vec<IpAddr>> {
            match host {
                "public.test" => Ok(vec!["8.8.8.8".parse().unwrap()]),
                "mixed.test" => Ok(vec![
                    "8.8.8.8".parse().unwrap(),
                    "10.0.0.5".parse().unwrap(),
                ]),
                "local.test" => Ok(vec!["127.0.0.1".parse().unwrap()]),
                "empty.test" => Ok(vec![]),
                _ => Err(std::io::Error::other("nxdomain")),
            }
        };
        let ok = |s: &str| require_public(&u(s), &lookup);
        assert!(ok("https://public.test/").is_ok());
        assert!(ok("https://mixed.test/").is_err());
        assert!(ok("https://local.test/").is_err());
        assert!(ok("https://empty.test/").is_err());
        assert!(ok("https://nope.test/").is_err());
        assert!(ok("http://127.0.0.1:8080/").is_err());
        assert!(ok("http://[::1]/").is_err());
        assert!(ok("http://[::ffff:192.168.0.1]/").is_err());
        assert!(ok("http://169.254.169.254/latest").is_err());
        assert!(ok("http://8.8.8.8/").is_ok());
    }

    #[test]
    fn http_may_upgrade_to_https_on_the_same_host_only() {
        let seed = u("http://x.dev/");
        assert!(same_site(&seed, &u("https://x.dev/a")));
        assert!(!same_site(&seed, &u("https://www.x.dev/")));
        assert!(!same_site(&u("https://x.dev/"), &u("http://x.dev/")));
        assert!(!same_site(&u("http://x.dev:8080/"), &u("https://x.dev/")));
    }

    #[test]
    fn limit_is_capped() {
        let r = crawl(&Options {
            url: "https://x.dev/".into(),
            limit: MAX_LIMIT + 1,
            depth: None,
            include: vec![],
            exclude: vec![],
        });
        assert!(r.unwrap_err().contains("--limit"));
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
