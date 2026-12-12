//! Reading the snapshot: what needs attention, the agent sessions that take
//! a problem on (their prompts are in `prompts.rs`), and how numbers are
//! written.

use gpui::SharedString;

use super::*;

/// What an issue is about, to build its prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    Worker(String),
    Zone(String),
    Gateway(String),
    Workflow(String),
    Queue(String),
    Tunnel(String),
    /// DNS records of a zone that route nowhere.
    Dns(String),
    /// A zone's SSL/TLS settings.
    Ssl(String),
    /// A domain registered through Cloudflare.
    Registration(String),
    Pages(String),
    /// `cloudflared` on this machine.
    Cloudflared,
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub high: bool,
    /// Errors that bots probing for files cause; nothing a visitor sees.
    pub bots: bool,
    pub title: String,
    pub detail: String,
    pub subject: Subject,
}

/// An agent session to start: its tab title, first prompt, and the Workers whose
/// project should host it.
#[derive(Clone, Debug)]
pub struct Ask {
    pub title: String,
    pub prompt: String,
    pub workers: Vec<String>,
}

/// What a 5xx Cloudflare answers with means.
pub fn status_meaning(code: u16) -> SharedString {
    match code {
        500 => t!("cloudflare-status-500"),
        502 => t!("cloudflare-status-502"),
        503 => t!("cloudflare-status-503"),
        504 => t!("cloudflare-status-504"),
        520 => t!("cloudflare-status-520"),
        521 => t!("cloudflare-status-521"),
        522 => t!("cloudflare-status-522"),
        523 => t!("cloudflare-status-523"),
        524 => t!("cloudflare-status-524"),
        525 => t!("cloudflare-status-525"),
        526 => t!("cloudflare-status-526"),
        530 => t!("cloudflare-status-530"),
        _ => t!("cloudflare-status-other"),
    }
}

/// The share of 5xx at which a domain counts as failing.
const FAILING_PCT: u64 = 2;

/// A gateway whose last request is older than this has no caller left, so its
/// failures are history, not something to fix.
const GATEWAY_STALE_SECS: u64 = 7 * 86_400;

impl Snapshot {
    /// Problems worth a look, the worst first.
    pub fn issues(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        for w in self.workers.iter().filter(|w| w.errors > 0) {
            let issue = if w.bot_noise() {
                Issue {
                    high: false,
                    bots: true,
                    title: t!(
                        "cloudflare-issue-worker-bots",
                        worker = w.name.as_str(),
                        n = w.errors,
                        errors = count(w.errors)
                    )
                    .to_string(),
                    detail: t!(
                        "cloudflare-issue-worker-bots-detail",
                        paths = w
                            .probed()
                            .iter()
                            .take(3)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                    .to_string(),
                    subject: Subject::Worker(w.name.clone()),
                }
            } else {
                Issue {
                    high: w.errors >= 10,
                    bots: false,
                    title: t!(
                        "cloudflare-issue-worker-errors",
                        worker = w.name.as_str(),
                        n = w.errors,
                        errors = count(w.errors)
                    )
                    .to_string(),
                    detail: w.samples.first().map_or_else(
                        || t!("cloudflare-issue-worker-errors-detail").to_string(),
                        |s| one_line(&s.message),
                    ),
                    subject: Subject::Worker(w.name.clone()),
                }
            };
            out.push(issue);
        }
        for z in &self.zones {
            // Errors of hostnames since removed are fixed: they only wait to leave the window.
            let (bad, all, gone) = (z.live_server_errors(), z.served(), z.gone_errors());
            if bad == 0 || (bad < 20 && bad * 100 < all * FAILING_PCT) {
                continue;
            }
            let worst: Vec<(u16, u64)> = if gone > 0 {
                // By status, among the hostnames that still answer.
                let mut by: Vec<(u16, u64)> = Vec::new();
                for f in z.failing.iter().filter(|f| z.resolves(&f.host)) {
                    match by.iter_mut().find(|(c, _)| *c == f.status) {
                        Some((_, n)) => *n += f.count,
                        None => by.push((f.status, f.count)),
                    }
                }
                by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                by
            } else {
                z.server_statuses()
            };
            let mut detail = worst
                .iter()
                .take(2)
                .map(|(c, n)| format!("{} × {c} ({})", count(*n), status_meaning(*c)))
                .collect::<Vec<_>>()
                .join(" · ");
            if gone > 0 {
                detail.push_str(" · ");
                detail.push_str(&t!(
                    "cloudflare-issue-zone-gone",
                    n = gone,
                    count = count(gone)
                ));
            }
            out.push(Issue {
                high: bad >= 100,
                bots: false,
                title: t!(
                    "cloudflare-issue-zone-errors",
                    zone = z.name.as_str(),
                    n = bad,
                    errors = count(bad)
                )
                .to_string(),
                detail,
                subject: Subject::Zone(z.name.clone()),
            });
        }
        for g in &self.gateways {
            let failed = g.failures();
            let Some(last) = g.recent.first() else {
                continue;
            };
            if failed == 0 || last.ok || self.fetched.saturating_sub(last.when) > GATEWAY_STALE_SECS
            {
                continue;
            }
            let mut detail = t!(
                "cloudflare-issue-gateway-latest",
                model = last.model.as_str(),
                status = last.status.to_string(),
                ago = ago(last.when, self.fetched)
            )
            .to_string();
            if last.status == 402 {
                detail.push_str(". ");
                detail.push_str(&t!("cloudflare-issue-gateway-credit"));
            }
            out.push(Issue {
                high: false,
                bots: false,
                title: t!(
                    "cloudflare-issue-gateway-failing",
                    gateway = g.id.as_str(),
                    failed = failed,
                    total = g.recent.len()
                )
                .to_string(),
                detail,
                subject: Subject::Gateway(g.id.clone()),
            });
        }
        for f in self.flows.iter().filter(|f| f.errored > 0) {
            out.push(Issue {
                high: false,
                bots: false,
                title: t!(
                    "cloudflare-issue-workflow",
                    workflow = f.name.as_str(),
                    count = f.errored
                )
                .to_string(),
                detail: t!(
                    "cloudflare-issue-workflow-detail",
                    worker = f.script.as_str()
                )
                .to_string(),
                subject: Subject::Workflow(f.name.clone()),
            });
        }
        for q in self.queues.iter().filter(|q| q.paused) {
            out.push(Issue {
                high: false,
                bots: false,
                title: t!("cloudflare-issue-queue-paused", queue = q.name.as_str()).to_string(),
                detail: t!("cloudflare-issue-queue-paused-detail").to_string(),
                subject: Subject::Queue(q.name.clone()),
            });
        }
        self.network_issues(&mut out);
        out.sort_by_key(|i| (!i.high, i.bots));
        out
    }

    /// Tunnels, DNS, SSL, registrations, Pages and the local `cloudflared`.
    fn network_issues(&self, out: &mut Vec<Issue>) {
        let latest = self.latest_cloudflared();
        for t in &self.tunnels {
            if !t.up() && !t.hostnames.is_empty() {
                // Down for weeks is a leftover to clean up; down this week is an outage.
                let days = if t.inactive_at > 0 {
                    self.fetched.saturating_sub(t.inactive_at) / 86_400
                } else {
                    u64::MAX
                };
                let (tunnel, status) = (t.name.as_str(), t.status.as_str());
                let (hosts, count) = (plural_list(&t.hostnames), t.hostnames.len());
                let (high, title, detail) = if days <= 7 {
                    (
                        true,
                        t!(
                            "cloudflare-issue-tunnel-down",
                            tunnel = tunnel,
                            status = status,
                            hosts = hosts,
                            count = count
                        ),
                        t!("cloudflare-issue-tunnel-down-detail"),
                    )
                } else {
                    let title = if days == u64::MAX {
                        t!(
                            "cloudflare-issue-tunnel-idle-always",
                            tunnel = tunnel,
                            status = status,
                            hosts = hosts,
                            count = count
                        )
                    } else {
                        t!(
                            "cloudflare-issue-tunnel-idle-days",
                            tunnel = tunnel,
                            status = status,
                            days = days,
                            hosts = hosts,
                            count = count
                        )
                    };
                    (false, title, t!("cloudflare-issue-tunnel-idle-detail"))
                };
                out.push(Issue {
                    high,
                    bots: false,
                    title: title.to_string(),
                    detail: detail.to_string(),
                    subject: Subject::Tunnel(t.name.clone()),
                });
            }
            let old: Vec<&Connector> = t
                .connectors
                .iter()
                .filter(|c| outdated(&c.version, &latest))
                .collect();
            if let Some(c) = old.first() {
                out.push(Issue {
                    high: false,
                    bots: false,
                    title: t!(
                        "cloudflare-issue-tunnel-outdated",
                        tunnel = t.name.as_str(),
                        version = c.version.as_str(),
                        latest = latest.as_str()
                    )
                    .to_string(),
                    detail: t!(
                        "cloudflare-issue-tunnel-outdated-detail",
                        count = old.len(),
                        ip = c.origin_ip.as_str()
                    )
                    .to_string(),
                    subject: Subject::Tunnel(t.name.clone()),
                });
            }
        }
        let local = &self.cloudflared;
        if outdated(&local.installed, &latest) {
            out.push(Issue {
                high: false,
                bots: false,
                title: t!(
                    "cloudflare-issue-cloudflared-outdated",
                    version = local.installed.as_str(),
                    latest = latest.as_str()
                )
                .to_string(),
                detail: t!("cloudflare-issue-cloudflared-outdated-detail").to_string(),
                subject: Subject::Cloudflared,
            });
        }
        for z in &self.zones {
            let dangling: Vec<String> = self
                .dangling_tunnel_records()
                .into_iter()
                .filter(|r| z.dns.iter().any(|x| std::ptr::eq(x, *r)))
                .map(|r| r.name.clone())
                .collect();
            if !dangling.is_empty() {
                out.push(Issue {
                    high: false,
                    bots: false,
                    title: t!(
                        "cloudflare-issue-dns-dangling",
                        zone = z.name.as_str(),
                        hosts = plural_list(&dangling),
                        count = dangling.len()
                    )
                    .to_string(),
                    detail: t!("cloudflare-issue-dns-dangling-detail").to_string(),
                    subject: Subject::Dns(z.name.clone()),
                });
            }
            if z.status == "pending" {
                out.push(Issue {
                    high: false,
                    bots: false,
                    title: t!("cloudflare-issue-zone-pending", zone = z.name.as_str()).to_string(),
                    detail: t!("cloudflare-issue-zone-pending-detail").to_string(),
                    subject: Subject::Dns(z.name.clone()),
                });
            }
            let st = &z.settings;
            if st.read && st.weak_ssl() && z.status == "active" {
                out.push(Issue {
                    high: st.ssl == "off",
                    bots: false,
                    title: t!(
                        "cloudflare-issue-ssl-weak",
                        zone = z.name.as_str(),
                        mode = st.ssl_label()
                    )
                    .to_string(),
                    detail: t!("cloudflare-issue-ssl-weak-detail").to_string(),
                    subject: Subject::Ssl(z.name.clone()),
                });
            }
            if st.read && st.dev_mode {
                out.push(Issue {
                    high: false,
                    bots: false,
                    title: t!("cloudflare-issue-dev-mode", zone = z.name.as_str()).to_string(),
                    detail: t!("cloudflare-issue-dev-mode-detail").to_string(),
                    subject: Subject::Ssl(z.name.clone()),
                });
            }
        }
        for r in &self.registrations {
            let days = r.expires.saturating_sub(self.fetched) / 86_400;
            if r.expires > 0 && days <= 30 && !r.auto_renew {
                out.push(Issue {
                    high: true,
                    bots: false,
                    title: t!(
                        "cloudflare-issue-registration",
                        domain = r.name.as_str(),
                        days = days
                    )
                    .to_string(),
                    detail: t!("cloudflare-issue-registration-detail").to_string(),
                    subject: Subject::Registration(r.name.clone()),
                });
            }
        }
        for p in self.pages.iter().filter(|p| p.failed()) {
            out.push(Issue {
                high: false,
                bots: false,
                title: if p.stage.is_empty() {
                    t!(
                        "cloudflare-issue-pages-failed-unknown",
                        project = p.name.as_str()
                    )
                } else {
                    t!(
                        "cloudflare-issue-pages-failed",
                        project = p.name.as_str(),
                        stage = p.stage.as_str()
                    )
                }
                .to_string(),
                detail: if p.branch.is_empty() {
                    ago(p.deployed, self.fetched)
                } else {
                    t!(
                        "cloudflare-issue-pages-branch",
                        branch = p.branch.as_str(),
                        ago = ago(p.deployed, self.fetched)
                    )
                    .to_string()
                },
                subject: Subject::Pages(p.name.clone()),
            });
        }
    }

    /// The Droid session for an issue.
    pub fn ask(&self, subject: &Subject, mcp: bool, now: u64) -> Option<Ask> {
        match subject {
            Subject::Worker(name) => {
                let w = self.worker(name)?;
                Some(Ask {
                    title: format!("Worker {name}"),
                    prompt: worker_prompt(w, mcp, now),
                    workers: vec![name.clone()],
                })
            }
            Subject::Zone(name) => {
                let z = self.zones.iter().find(|z| &z.name == name)?;
                let workers = self.workers_on(z);
                Some(Ask {
                    title: t!("cloudflare-ask-zone", zone = name.as_str()).to_string(),
                    prompt: zone_prompt(z, &workers, mcp),
                    workers: workers.iter().map(|w| w.name.clone()).collect(),
                })
            }
            Subject::Gateway(id) => {
                let g = self.gateways.iter().find(|g| &g.id == id)?;
                Some(Ask {
                    // l10n: Cloudflare's product name and the gateway's.
                    title: format!("AI Gateway {id}"),
                    prompt: gateway_prompt(g, mcp, now),
                    workers: Vec::new(),
                })
            }
            Subject::Workflow(name) => {
                let f = self.flows.iter().find(|f| &f.name == name)?;
                Some(Ask {
                    title: format!("Workflow {name}"),
                    prompt: workflow_prompt(f, mcp),
                    workers: vec![f.script.clone()],
                })
            }
            Subject::Tunnel(name) => {
                let t = self.tunnel(name)?;
                Some(Ask {
                    title: format!("Tunnel {name}"),
                    prompt: tunnel_prompt(t, &self.latest_cloudflared(), now),
                    workers: Vec::new(),
                })
            }
            Subject::Dns(zone) => {
                let z = self.zone(zone)?;
                Some(Ask {
                    title: t!("cloudflare-ask-dns", zone = zone.as_str()).to_string(),
                    prompt: dns_prompt(self, z, mcp),
                    workers: Vec::new(),
                })
            }
            Subject::Ssl(zone) => {
                let z = self.zone(zone)?;
                Some(Ask {
                    title: t!("cloudflare-ask-ssl", zone = zone.as_str()).to_string(),
                    prompt: ssl_prompt(z, mcp),
                    workers: Vec::new(),
                })
            }
            Subject::Registration(name) => {
                let r = self.registrations.iter().find(|r| &r.name == name)?;
                Some(Ask {
                    title: t!("cloudflare-ask-domain", domain = name.as_str()).to_string(),
                    prompt: registration_prompt(r, mcp),
                    workers: Vec::new(),
                })
            }
            Subject::Pages(name) => {
                let pr = self.pages.iter().find(|p| &p.name == name)?;
                Some(Ask {
                    title: format!("Pages {name}"),
                    prompt: pages_prompt(pr, mcp, now),
                    workers: Vec::new(),
                })
            }
            Subject::Cloudflared => Some(Ask {
                title: t!("cloudflare-ask-cloudflared").to_string(),
                prompt: cloudflared_prompt(&self.cloudflared.installed, &self.latest_cloudflared()),
                workers: Vec::new(),
            }),
            Subject::Queue(name) => {
                let q = self.queues.iter().find(|q| &q.name == name)?;
                Some(Ask {
                    title: format!("Queue {name}"),
                    prompt: queue_prompt(q),
                    workers: q.consumers.clone(),
                })
            }
        }
    }

    /// A session that reviews the whole account.
    pub fn review(&self, mcp: bool, now: u64) -> Ask {
        let _ = now;
        Ask {
            title: t!("cloudflare-ask-review").to_string(),
            prompt: review_prompt(self, mcp),
            workers: Vec::new(),
        }
    }
}

fn one_line(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// "a.dev", "a.dev and b.dev", "a.dev, b.dev and 3 more".
fn plural_list(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => t!("cloudflare-list-two", a = a.as_str(), b = b.as_str()).to_string(),
        [a, b, rest @ ..] => t!(
            "cloudflare-list-more",
            a = a.as_str(),
            b = b.as_str(),
            count = rest.len()
        )
        .to_string(),
    }
}

/// "just now", "4m ago", "2h ago", "3d ago".
pub fn ago(t: u64, now: u64) -> String {
    let d = now.saturating_sub(t);
    if d >= 86_400 {
        format!("{}d ago", d / 86_400)
    } else {
        crate::account::ago(t, now)
    }
}

/// 950 → "950", 12_643 → "12.6k", 3_400_000 → "3.4M".
pub fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => trim_unit(n as f64 / 1e3, "k"),
        _ => trim_unit(n as f64 / 1e6, "M"),
    }
}

pub fn bytes(n: u64) -> String {
    match n {
        0 => "0 B".into(),
        1..1_000_000 => format!("{} KB", n.div_ceil(1000)),
        1_000_000..1_000_000_000 => trim_unit(n as f64 / 1e6, " MB"),
        1_000_000_000..1_000_000_000_000 => trim_unit(n as f64 / 1e9, " GB"),
        _ => trim_unit(n as f64 / 1e12, " TB"),
    }
}

/// Milliseconds: "0.4 ms", "19 ms", "1.2 s".
pub fn ms(v: f64) -> String {
    if v >= 1000. {
        format!("{} s", trim_unit(v / 1000., "").trim())
    } else if v >= 10. {
        format!("{v:.0} ms")
    } else {
        format!("{v:.1} ms")
    }
}

fn trim_unit(v: f64, unit: &str) -> String {
    if v >= 100. {
        format!("{v:.0}{unit}")
    } else {
        format!("{}{unit}", format!("{v:.1}").trim_end_matches(".0"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            account_name: "Acme".into(),
            fetched: 1_000_000,
            zones: vec![
                Zone {
                    name: "example.com".into(),
                    plan: "Free".into(),
                    statuses: vec![(200, 2329), (530, 1446), (504, 259)],
                    failing: vec![Failing {
                        host: "dev.example.com".into(),
                        path: "/x".into(),
                        status: 530,
                        count: 37,
                    }],
                    ..Default::default()
                },
                Zone {
                    name: "quiet.dev".into(),
                    statuses: vec![(200, 1000), (500, 3)],
                    ..Default::default()
                },
            ],
            workers: vec![
                Worker {
                    name: "blog".into(),
                    errors: 108,
                    domains: vec!["blog.example.com".into()],
                    samples: vec![ErrorSample {
                        message: "boom   at x\nmore".into(),
                        when: 999_880,
                        trigger: "GET /p".into(),
                        url: "https://blog.example.com/p".into(),
                    }],
                    ..Default::default()
                },
                Worker {
                    name: "api".into(),
                    errors: 1,
                    ..Default::default()
                },
                Worker {
                    name: "site".into(),
                    errors: 40,
                    samples: vec![
                        ErrorSample {
                            url: "https://k.xyz/.env".into(),
                            ..Default::default()
                        },
                        ErrorSample {
                            url: "https://k.xyz/wp-login.php".into(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            gateways: vec![Gateway {
                id: "default".into(),
                logged: 8,
                recent: vec![AiCall {
                    model: "claude".into(),
                    provider: "anthropic".into(),
                    status: 402,
                    when: 999_000,
                    ..Default::default()
                }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn issues_rank_and_explain() {
        let s = snapshot();
        let issues = s.issues();
        let titles: Vec<&str> = issues.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "blog logged 108 errors in 24 h",
                "example.com answered 1.7k server errors (5xx) in 24 h",
                "api logged 1 error in 24 h",
                "AI Gateway default: 1 of the last 1 request failed",
                "site: 40 errors in 24 h, from bots probing for files",
            ]
        );
        assert_eq!(
            issues[4].detail,
            "Scanners asked for /.env, /wp-login.php. Visitors aren't affected."
        );
        let site = s
            .ask(&Subject::Worker("site".into()), true, s.fetched)
            .unwrap();
        assert!(
            site.prompt
                .contains("bots probing for files that don't exist (/.env, /wp-login.php)")
        );
        assert!(site.prompt.contains("WAF custom rule"));
        assert_eq!(issues[0].detail, "boom at x");
        assert!(
            issues[1]
                .detail
                .starts_with("1.4k × 530 (the origin can't be reached")
        );
        assert!(
            issues[3]
                .detail
                .ends_with("Out of credit: add funds or use your own provider key.")
        );
    }

    #[test]
    fn network_issues() {
        let record = |name: &str, content: &str| DnsRecord {
            id: String::new(),
            kind: "CNAME".into(),
            name: name.into(),
            content: content.into(),
            proxied: true,
        };
        let s = Snapshot {
            fetched: 1_000_000,
            tunnels_read: true,
            cloudflared: LocalCloudflared {
                installed: "2026.9.3".into(),
                latest: "2026.10.4".into(),
            },
            tunnels: vec![
                Tunnel {
                    id: "t1".into(),
                    name: "dev".into(),
                    status: "down".into(),
                    hostnames: vec!["dev.a.mx".into()],
                    inactive_at: 1_000_000 - 3600,
                    ..Default::default()
                },
                Tunnel {
                    id: "t4".into(),
                    name: "stale".into(),
                    status: "down".into(),
                    hostnames: vec!["s.a.mx".into()],
                    inactive_at: 1_000_000 - 9 * 86_400,
                    ..Default::default()
                },
                Tunnel {
                    id: "t2".into(),
                    name: "web".into(),
                    status: "healthy".into(),
                    connectors: vec![Connector {
                        version: "2026.9.0".into(),
                        origin_ip: "1.2.3.4".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Tunnel {
                    id: "t3".into(),
                    name: "old".into(),
                    status: "inactive".into(),
                    ..Default::default()
                },
            ],
            zones: vec![Zone {
                name: "a.mx".into(),
                status: "active".into(),
                dns: vec![
                    record("dev.a.mx", "t1.cfargotunnel.com"),
                    record("gone.a.mx", "t9.cfargotunnel.com"),
                ],
                settings: ZoneSettings {
                    read: true,
                    ssl: "flexible".into(),
                    ..Default::default()
                },
                ..Default::default()
            }],
            registrations: vec![Registration {
                name: "a.mx".into(),
                expires: 1_000_000 + 10 * 86_400,
                auto_renew: false,
            }],
            ..Default::default()
        };
        let titles: Vec<String> = s.issues().into_iter().map(|i| i.title).collect();
        assert_eq!(
            titles,
            vec![
                "Tunnel dev is down, but dev.a.mx still routes to it",
                "a.mx expires in 10 days and won't renew",
                "Tunnel stale has been down for 9 days; s.a.mx still routes to it",
                "Tunnel web runs cloudflared 2026.9.0; the latest is 2026.10.4",
                "cloudflared on this machine is 2026.9.3; the latest is 2026.10.4",
                "a.mx: gone.a.mx points to a deleted Tunnel",
                "a.mx uses SSL mode Flexible",
            ]
        );
        let ask = s
            .ask(&Subject::Tunnel("dev".into()), false, s.fetched)
            .unwrap();
        assert!(
            ask.prompt.contains("DNS routes dev.a.mx to it") && ask.prompt.contains("`cf` CLI")
        );
        assert!(
            s.ask(&Subject::Dns("a.mx".into()), false, s.fetched)
                .unwrap()
                .prompt
                .contains("(a Tunnel that no longer exists)")
        );
    }

    #[test]
    fn old_gateway_failures_are_not_issues() {
        let mut s = snapshot();
        s.gateways[0].recent[0].when = s.fetched - 8 * 86_400;
        assert!(
            s.issues()
                .iter()
                .all(|i| i.subject != Subject::Gateway("default".into()))
        );
    }

    #[test]
    fn prompts_carry_the_evidence() {
        let s = snapshot();
        let zone = s
            .ask(&Subject::Zone("example.com".into()), true, s.fetched)
            .unwrap();
        assert_eq!(zone.workers, vec!["blog".to_string()]);
        assert!(zone.prompt.contains("1446 × 530"));
        assert!(zone.prompt.contains("37 × 530 https://dev.example.com/x"));
        assert!(zone.prompt.contains("Cloudflare Tunnels"));
        let worker = s
            .ask(&Subject::Worker("blog".into()), false, s.fetched)
            .unwrap();
        assert!(worker.prompt.contains("`blog` logged 108 errors"));
        assert!(
            worker
                .prompt
                .contains("2m ago, GET https://blog.example.com/p")
        );
        assert!(worker.prompt.contains("wrangler tail blog"));
        let gw = s
            .ask(&Subject::Gateway("default".into()), true, s.fetched)
            .unwrap();
        assert!(gw.prompt.contains("anthropic claude → 402"));
        let review = s.review(true, s.fetched);
        assert!(review.prompt.contains("example.com (Free)"));
        assert!(
            review
                .prompt
                .ends_with("don't change anything in Cloudflare.")
        );
    }

    #[test]
    fn formatting() {
        assert_eq!(
            (count(950), count(12_643), count(3_400_000), count(1_000)),
            ("950".into(), "12.6k".into(), "3.4M".into(), "1k".into())
        );
        assert_eq!(
            (
                bytes(89_526_865),
                bytes(887_226_369_364),
                bytes(1_735_000_000_000),
                bytes(0)
            ),
            (
                "89.5 MB".into(),
                "887 GB".into(),
                "1.7 TB".into(),
                "0 B".into()
            )
        );
        assert_eq!(
            (ms(0.42), ms(19.98), ms(525.6), ms(1240.)),
            (
                "0.4 ms".into(),
                "20 ms".into(),
                "526 ms".into(),
                "1.2 s".into()
            )
        );
    }
}
