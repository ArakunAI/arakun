//! Where this install came from, so a post or a link can be matched with the
//! installs it brought. Sent once, on the launch that asks about telemetry,
//! and only with usage counts on: as any usage event, it waits for the answer.
//!
//! The OS keeps a note of where a downloaded file came from: macOS in its
//! quarantine record, Windows in the Mark of the Web that Explorer copies from
//! the zip, Linux browsers in tags on the file. Of that note only the host of
//! the page the download started from and the `utm_` values of its links are
//! sent, never a path or a whole link. When it says nothing about where the
//! person came from, the setup asks instead (`Heard`).

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::Path;
use std::sync::OnceLock;

use crate::t;

/// Our own sites: a download started there says nothing about how the person
/// found them, so the setup still asks.
const OWN_HOSTS: [&str; 2] = ["arakun.ai", "arakun.dev"];
/// The longest `utm_` value kept: a campaign name, not a sentence.
const MAX_VALUE: usize = 64;

/// What the OS noted about the download.
#[derive(Debug, Default, PartialEq, Eq)]
struct Download {
    /// The page the download started from.
    referrer: Option<String>,
    /// The file's own link.
    url: Option<String>,
}

/// What is sent of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    referrer_host: Option<String>,
    utm_source: Option<String>,
    utm_medium: Option<String>,
    utm_campaign: Option<String>,
}

impl Origin {
    fn from_download(d: &Download) -> Option<Origin> {
        let utm = |key: &str| {
            [&d.referrer, &d.url]
                .into_iter()
                .flatten()
                .find_map(|link| query_value(link, key))
        };
        let origin = Origin {
            referrer_host: d.referrer.as_deref().and_then(host),
            utm_source: utm("utm_source"),
            utm_medium: utm("utm_medium"),
            utm_campaign: utm("utm_campaign"),
        };
        (origin != Origin::default()).then_some(origin)
    }

    /// Whether it says where the person came from, beyond our own site.
    fn known(&self) -> bool {
        self.utm_source.is_some()
            || self
                .referrer_host
                .as_deref()
                .is_some_and(|h| !OWN_HOSTS.iter().any(|own| is_or_under(h, own)))
    }

    fn props(&self) -> Vec<(&'static str, &str)> {
        // l10n: telemetry property names, not shown.
        [
            ("referrer_host", &self.referrer_host),
            ("utm_source", &self.utm_source),
            ("utm_medium", &self.utm_medium),
            ("utm_campaign", &self.utm_campaign),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.as_deref().map(|v| (k, v)))
        .collect()
    }
}

/// The setup's answers to "Where did you hear about Arakun?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    X,
    GitHub,
    Search,
    YouTube,
    Forum,
    Friend,
    Other,
}

impl Heard {
    pub const ALL: [Heard; 7] = [
        Heard::X,
        Heard::GitHub,
        Heard::Search,
        Heard::YouTube,
        Heard::Forum,
        Heard::Friend,
        Heard::Other,
    ];

    /// What is sent: the same whatever the language.
    fn value(self) -> &'static str {
        // l10n: telemetry values, not shown.
        match self {
            Heard::X => "x",
            Heard::GitHub => "github",
            Heard::Search => "search",
            Heard::YouTube => "youtube",
            Heard::Forum => "forum",
            Heard::Friend => "friend",
            Heard::Other => "other",
        }
    }

    pub fn label(self) -> gpui::SharedString {
        match self {
            Heard::X => t!("onboarding-heard-x"),
            Heard::GitHub => t!("onboarding-heard-github"),
            Heard::Search => t!("onboarding-heard-search"),
            Heard::YouTube => t!("onboarding-heard-youtube"),
            Heard::Forum => t!("onboarding-heard-forum"),
            Heard::Friend => t!("onboarding-heard-friend"),
            Heard::Other => t!("onboarding-heard-other"),
        }
    }
}

/// Whether this launch is the install's first: it asks about telemetry.
/// Read once at start, before the answer can change it.
fn first_launch() -> &'static bool {
    static FIRST: OnceLock<bool> = OnceLock::new();
    FIRST.get_or_init(crate::telemetry::should_ask)
}

/// What the OS noted, read once.
fn detected() -> &'static Option<Origin> {
    static FOUND: OnceLock<Option<Origin>> = OnceLock::new();
    FOUND.get_or_init(|| read_download().and_then(|d| Origin::from_download(&d)))
}

/// On the first launch, reads the OS's note and queues what it says.
pub fn send_detected() {
    if !*first_launch() {
        return;
    }
    if let Some(origin) = detected() {
        let mut props = origin.props();
        // l10n: a telemetry value, not shown.
        props.push(("from", "download"));
        crate::telemetry::capture(crate::telemetry::events::INSTALL_SOURCE, &props);
    }
}

/// Whether the setup asks where the person heard about Arakun: the first
/// launch, and the OS's note does not say.
pub fn ask() -> bool {
    *first_launch() && !detected().as_ref().is_some_and(Origin::known)
}

/// Queues the setup's answer.
pub fn send_answer(answer: Heard) {
    crate::telemetry::capture(
        crate::telemetry::events::INSTALL_SOURCE,
        // l10n: a telemetry value, not shown.
        &[("from", "setup"), ("answer", answer.value())],
    );
}

// ---- reading links ------------------------------------------------------------

/// The host of `link`, lower case, without `www.`; None for a link that is
/// not http(s).
fn host(link: &str) -> Option<String> {
    let (scheme, rest) = link.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    // Past any user name, and without the port.
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let valid = !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    valid.then(|| host.to_string())
}

fn is_or_under(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|sub| sub.ends_with('.'))
}

/// The value of `key` in `link`'s query, lower case, when it is a short plain
/// word: anything else could carry more than a campaign's name.
fn query_value(link: &str, key: &str) -> Option<String> {
    let query = link.split('#').next()?.split_once('?')?.1;
    let value = query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        k.eq_ignore_ascii_case(key).then_some(v)
    })?;
    let value = value.replace('+', " ").replace("%20", " ");
    let value = value.trim().to_ascii_lowercase();
    let plain = !value.is_empty()
        && value.len() <= MAX_VALUE
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b' '));
    plain.then_some(value)
}

/// The `ReferrerUrl` and `HostUrl` of a Mark of the Web.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_zone(text: &str) -> Download {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k.trim().eq_ignore_ascii_case(name) && !v.trim().is_empty())
                .then(|| v.trim().to_string())
        })
    };
    Download {
        referrer: field("ReferrerUrl"),
        url: field("HostUrl"),
    }
}

/// The event id in a `com.apple.quarantine` value: `flags;time;agent;id`.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn quarantine_id(value: &str) -> Option<&str> {
    let id = value.trim_end_matches('\0').split(';').nth(3)?.trim();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')).then_some(id)
}

// ---- what the OS noted ---------------------------------------------------------

#[cfg(windows)]
fn read_download() -> Option<Download> {
    // Explorer copies the zip's Mark of the Web onto what it unpacks.
    let mut stream = std::env::current_exe().ok()?.into_os_string();
    stream.push(":Zone.Identifier");
    let d = parse_zone(&std::fs::read_to_string(stream).ok()?);
    (d != Download::default()).then_some(d)
}

#[cfg(target_os = "macos")]
fn read_download() -> Option<Download> {
    // A copy from the disk image keeps the image's quarantine value, whose id
    // names the download in LaunchServices' record of them.
    let exe = std::env::current_exe().ok()?;
    let value = xattr(&exe, "com.apple.quarantine")?;
    let id = quarantine_id(&value)?;
    let db = crate::platform::home()
        .join("Library/Preferences/com.apple.LaunchServices.QuarantineEventsV2");
    let conn = rusqlite::Connection::open_with_flags(
        db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.query_row(
        // l10n: SQL, not shown.
        "SELECT LSQuarantineOriginURLString, LSQuarantineDataURLString \
         FROM LSQuarantineEvent WHERE LSQuarantineEventIdentifier = ?1",
        [id],
        |row| {
            Ok(Download {
                referrer: row.get(0)?,
                url: row.get(1)?,
            })
        },
    )
    .ok()
}

#[cfg(target_os = "linux")]
fn read_download() -> Option<Download> {
    // Unpacking drops the tags, so the archive in Downloads is read too.
    let exe = std::env::current_exe().ok();
    let archive = newest_archive(&crate::platform::home().join("Downloads"));
    [exe, archive].into_iter().flatten().find_map(|path| {
        let d = Download {
            referrer: xattr(&path, "user.xdg.referrer.url"),
            url: xattr(&path, "user.xdg.origin.url"),
        };
        (d != Download::default()).then_some(d)
    })
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn read_download() -> Option<Download> {
    None
}

/// The newest app archive, `arakun-<tag>-linux-<arch>.tar.gz`, in `dir`.
#[cfg(target_os = "linux")]
fn newest_archive(dir: &Path) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            // Not `arakun-server-…`, which has no window to launch.
            name.starts_with("arakun-")
                && !name.starts_with("arakun-server-")
                && name.contains("-linux-")
                && name.ends_with(".tar.gz")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

/// An extended attribute of `path` as text.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn xattr(path: &Path, name: &str) -> Option<String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = CString::new(name).ok()?;
    let mut buf = vec![0u8; 4096];
    // SAFETY: both names are NUL-terminated and live past the call, and the
    // buffer is as long as the length passed.
    #[cfg(target_os = "linux")]
    let len = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    // SAFETY: as above; position 0 and no options read the whole value.
    #[cfg(target_os = "macos")]
    let len = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            0,
            0,
        )
    };
    let len = usize::try_from(len).ok()?;
    buf.truncate(len);
    let text = String::from_utf8(buf).ok()?;
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(referrer: Option<&str>, url: Option<&str>) -> Download {
        Download {
            referrer: referrer.map(Into::into),
            url: url.map(Into::into),
        }
    }

    #[test]
    fn keeps_the_host_and_utm_values_only() {
        let d = download(
            Some(
                "https://arakun.ai/download?utm_source=X&utm_medium=social&utm_campaign=launch-week&ref=me@example.com",
            ),
            Some("https://github.com/ArakunAI/arakun/releases/download/v1/arakun.zip"),
        );
        let o = Origin::from_download(&d).unwrap();
        assert_eq!(o.referrer_host.as_deref(), Some("arakun.ai"));
        assert_eq!(o.utm_source.as_deref(), Some("x"));
        assert_eq!(o.utm_medium.as_deref(), Some("social"));
        assert_eq!(o.utm_campaign.as_deref(), Some("launch-week"));
        assert!(o.known());
        let sent: Vec<_> = o.props().into_iter().map(|(_, v)| v).collect();
        assert!(!sent.iter().any(|v| v.contains('/') || v.contains('@')));
    }

    #[test]
    fn utm_values_come_from_the_file_link_too() {
        let d = download(None, Some("https://arakun.ai/dl/macos?utm_source=x#top"));
        let o = Origin::from_download(&d).unwrap();
        assert_eq!(o.referrer_host, None);
        assert_eq!(o.utm_source.as_deref(), Some("x"));
    }

    #[test]
    fn our_own_site_alone_says_nothing() {
        let o =
            Origin::from_download(&download(Some("https://www.arakun.ai/download"), None)).unwrap();
        assert_eq!(o.referrer_host.as_deref(), Some("arakun.ai"));
        assert!(!o.known());
        let docs =
            Origin::from_download(&download(Some("https://docs.arakun.dev/"), None)).unwrap();
        assert!(!docs.known());
        let x = Origin::from_download(&download(Some("https://t.co/abc"), None)).unwrap();
        assert!(x.known());
        // A look-alike is someone else's site.
        let other = Origin::from_download(&download(Some("https://notarakun.ai/"), None)).unwrap();
        assert!(other.known());
    }

    #[test]
    fn nothing_usable_is_none() {
        assert_eq!(Origin::from_download(&download(None, None)), None);
        assert_eq!(
            Origin::from_download(&download(Some("about:blank"), Some("file:///tmp/a.zip"))),
            None
        );
    }

    #[test]
    fn host_drops_user_port_and_www() {
        assert_eq!(
            host("HTTPS://user:pw@WWW.Example.com:8443/a?b").as_deref(),
            Some("example.com")
        );
        assert_eq!(host("ftp://example.com/"), None);
        assert_eq!(host("https://exa mple.com/"), None);
    }

    #[test]
    fn utm_values_that_are_not_plain_words_are_dropped() {
        assert_eq!(
            query_value("https://a.b/?utm_source=me%40example.com", "utm_source"),
            None
        );
        assert_eq!(query_value("https://a.b/?utm_source=", "utm_source"), None);
        let long = format!("https://a.b/?utm_campaign={}", "a".repeat(MAX_VALUE + 1));
        assert_eq!(query_value(&long, "utm_campaign"), None);
        assert_eq!(
            query_value("https://a.b/?UTM_Campaign=Launch+Week", "utm_campaign").as_deref(),
            Some("launch week")
        );
    }

    #[test]
    fn reads_a_mark_of_the_web() {
        let text = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://t.co/abc\r\nHostUrl=https://arakun.ai/dl/windows?utm_source=x\r\n";
        assert_eq!(
            parse_zone(text),
            download(
                Some("https://t.co/abc"),
                Some("https://arakun.ai/dl/windows?utm_source=x")
            )
        );
        assert_eq!(
            parse_zone("[ZoneTransfer]\nZoneId=3\n"),
            Download::default()
        );
    }

    #[test]
    fn reads_the_quarantine_event_id() {
        assert_eq!(
            quarantine_id("0083;6750a1b2;Safari;8F2E1C3A-1B2C-4D5E-8F90-ABCDEF012345\0"),
            Some("8F2E1C3A-1B2C-4D5E-8F90-ABCDEF012345")
        );
        assert_eq!(quarantine_id("0083;6750a1b2;Safari;"), None);
        assert_eq!(quarantine_id("0083;6750a1b2;Safari;x' OR 1"), None);
    }
}
