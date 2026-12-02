//! The prompts that hand a Cloudflare problem to an agent session. They stay
//! English, like every prompt (docs/adr/0003-localization.md).

use super::*;

/// What a 5xx Cloudflare answers with means, for a prompt.
fn status_meaning_en(code: u16) -> &'static str {
    match code {
        500 => "the Worker or origin threw an error",
        502 => "the origin sent an invalid response",
        503 => "the origin is unavailable or overloaded",
        504 => "the origin or a subrequest timed out",
        520 => "the origin returned an unexpected response",
        521 => "the origin refused the connection",
        522 => "the connection to the origin timed out",
        523 => "the origin is unreachable",
        524 => "the origin took too long to answer",
        525 => "the SSL handshake with the origin failed",
        526 => "the origin's SSL certificate isn't valid",
        530 => "the origin can't be reached, often a Cloudflare Tunnel that's down",
        _ => "server error",
    }
}

fn list_or_none(v: &[String]) -> String {
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}

/// What a session can use to read the account.
const CF_CLI: &str = "The `cf` CLI on this machine is signed in to this account with read access to everything (find a command with `cf cli search \"<what you want to do>\"`; `cf schema <command>` shows the API call).";

fn tools_hint(mcp: bool, what: &str) -> String {
    if mcp {
        format!("The Cloudflare MCP server is connected: use it to {what}. {CF_CLI}")
    } else {
        format!("Use the `cf` CLI to {what}. {CF_CLI}")
    }
}

fn with_tools(mut p: String, mcp: bool) -> String {
    p.push_str("\n\n");
    p.push_str(CF_CLI);
    if mcp {
        p.push_str(" The Cloudflare MCP server is connected too.");
    }
    p
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// The prompt about a Workflow's errored runs.
pub fn workflow_prompt(f: &Flow, mcp: bool) -> String {
    format!(
        "The Cloudflare Workflow `{}` (Worker `{}`) has {} errored runs ({} complete, {} running).\n\nFind out why they fail and fix the cause in the code. {}",
        f.name,
        f.script,
        f.errored,
        f.complete,
        f.running,
        tools_hint(
            mcp,
            &format!(
                "list the errored instances of the workflow `{}` and read their step errors",
                f.name
            )
        )
    )
}

/// The prompt that checks a zone's DNS records.
pub fn dns_prompt(s: &Snapshot, z: &Zone, mcp: bool) -> String {
    let mut p = format!(
        "Check the DNS of my Cloudflare zone `{}` (status {}). Records:\n",
        z.name, z.status
    );
    for r in z.dns.iter().take(60) {
        let note = match r.tunnel() {
            Some(id) => match s.tunnels.iter().find(|t| t.id == id) {
                Some(t) => format!(" (Tunnel {}, {})", t.name, t.status),
                None if s.tunnels_read => " (a Tunnel that no longer exists)".into(),
                None => String::new(),
            },
            None => String::new(),
        };
        p.push_str(&format!(
            "- {} {} → {}{}{}\n",
            r.kind,
            r.name,
            r.content,
            if r.proxied { " · proxied" } else { "" },
            note
        ));
    }
    p.push_str("\nFind records that route nowhere (deleted Tunnels, Workers or hosts that no longer answer), records that expose an origin IP without the proxy, and anything missing (like www, or mail records). Say what each finding breaks and the exact change. Don't change DNS without asking me first.");
    with_tools(p, mcp)
}

/// The prompt about a zone's SSL/TLS settings.
pub fn ssl_prompt(z: &Zone, mcp: bool) -> String {
    let st = &z.settings;
    let p = format!(
        "My Cloudflare zone `{}` has SSL/TLS mode {}, Always Use HTTPS {}, minimum TLS {} and Development Mode {}.\n\nCheck whether the origins behind it (DNS records, Workers, Tunnels) can take Full (strict), and what else should change. Don't change settings without asking me first.",
        z.name,
        st.ssl_label(),
        on_off(st.always_https),
        if st.min_tls.is_empty() {
            "unknown"
        } else {
            &st.min_tls
        },
        on_off(st.dev_mode)
    );
    with_tools(p, mcp)
}

/// The prompt about a domain that is about to lapse.
pub fn registration_prompt(r: &Registration, mcp: bool) -> String {
    let p = format!(
        "My domain `{}` is registered through Cloudflare and expires {} (auto-renew {}). Tell me what I need to do so it doesn't lapse; don't renew or pay for anything yourself.",
        r.name,
        date(r.expires),
        on_off(r.auto_renew)
    );
    with_tools(p, mcp)
}

/// The prompt about a Pages project whose last deploy failed.
pub fn pages_prompt(pr: &PagesProject, mcp: bool, now: u64) -> String {
    let p = format!(
        "The latest deployment of my Cloudflare Pages project `{}`{} ended with status {} at the {} stage ({}).\n\nRead its build log, find why it failed and fix the cause in this project if the code lives here.",
        pr.name,
        if pr.repo.is_empty() {
            String::new()
        } else {
            format!(" (repo {}, branch {})", pr.repo, pr.branch)
        },
        pr.status,
        pr.stage,
        ago(pr.deployed, now)
    );
    with_tools(p, mcp)
}

/// The prompt that updates `cloudflared` on this machine.
pub fn cloudflared_prompt(installed: &str, latest: &str) -> String {
    format!(
        "`cloudflared` on this machine is {installed} and the latest release is {latest}. Update it the way it was installed (check with `which -a cloudflared` and the package manager) and confirm `cloudflared --version`. If a system service or container runs it, restart that too. Ask me before anything that needs sudo."
    )
}

/// The prompt about a Queue whose delivery is paused.
pub fn queue_prompt(q: &Queue) -> String {
    format!(
        "The Cloudflare Queue `{}` has delivery paused (producers: {}; consumers: {}). Find out whether that's intended and what resuming it would do. Don't resume it without asking me.",
        q.name,
        list_or_none(&q.producers),
        list_or_none(&q.consumers)
    )
}

/// The prompt that reviews the whole account. The issues' lines are what the
/// tab shows, so they are in the reader's language.
pub fn review_prompt(s: &Snapshot, mcp: bool) -> String {
    let mut p = format!(
        "Review my Cloudflare account \"{}\". What Arakun sees right now:\n\n",
        s.account_name
    );
    let issues = s.issues();
    if issues.is_empty() {
        p.push_str("- No open problems.\n");
    }
    for i in &issues {
        p.push_str(&format!("- {}: {}\n", i.title, i.detail));
    }
    p.push_str(
        "\nDomains (requests in 7 days · 5xx in 24 h · cache hit · SSL mode · DNS records):\n",
    );
    for z in &s.zones {
        p.push_str(&format!(
            "- {} ({}): {} · {} · {}% · {} · {}\n",
            z.name,
            z.plan,
            count(z.requests()),
            count(z.server_errors()),
            z.cache_pct(),
            z.settings.ssl_label(),
            z.dns.len()
        ));
    }
    if !s.tunnels.is_empty() {
        p.push_str("\nTunnels (status · hostnames routed · connector versions):\n");
        for t in &s.tunnels {
            let versions: Vec<&str> = t.connectors.iter().map(|c| c.version.as_str()).collect();
            p.push_str(&format!(
                "- {}: {} · {} · {}\n",
                t.name,
                t.status,
                list_or_none(&t.hostnames),
                if versions.is_empty() {
                    "none".into()
                } else {
                    versions.join(", ")
                }
            ));
        }
    }
    p.push_str("\nBusiest Workers in 24 h (requests · CPU p99):\n");
    for w in s.workers.iter().filter(|w| w.requests > 0).take(8) {
        p.push_str(&format!(
            "- {}: {} · {}\n",
            w.name,
            count(w.requests),
            ms(w.cpu_p99)
        ));
    }
    let stored = s.r2_bytes();
    if stored > 0 {
        p.push_str(&format!(
            "\nR2 stores {} (≈ ${:.0}/month at Standard rates); largest:\n",
            bytes(stored),
            s.r2_monthly()
        ));
        for b in s.buckets.iter().take(4) {
            p.push_str(&format!(
                "- {}: {} in {} objects\n",
                b.name,
                bytes(b.size),
                count(b.objects)
            ));
        }
    }
    p.push_str(
        "\nGive me the five most valuable things to do, ordered by impact: reliability first, then security, then cost. For each, say what you found, why it matters and the exact change. ",
    );
    if mcp {
        p.push_str("Use the Cloudflare MCP server to dig into each one (DNS, Tunnels, SSL, Workers logs, R2 lifecycle rules). ");
    }
    p.push_str(CF_CLI);
    p.push(' ');
    p.push_str("This is a review: don't change anything in Cloudflare.");
    p
}

/// The prompt about a Tunnel: down with hostnames routed to it, or connectors behind.
pub fn tunnel_prompt(t: &Tunnel, latest: &str, now: u64) -> String {
    let mut p = format!(
        "My Cloudflare Tunnel `{}` ({}) is {}.",
        t.name, t.id, t.status
    );
    if t.hostnames.is_empty() {
        p.push_str(" No DNS record routes to it.");
    } else {
        p.push_str(&format!(" DNS routes {} to it.", t.hostnames.join(", ")));
    }
    if t.inactive_at > 0 && !t.up() {
        p.push_str(&format!(
            " Its last connector left {}.",
            ago(t.inactive_at, now)
        ));
    }
    p.push_str(if t.remote {
        " It's configured from the dashboard."
    } else {
        " It's configured by a local config file (look in ~/.cloudflared)."
    });
    p.push('\n');
    for c in &t.connectors {
        p.push_str(&format!(
            "\n- connector cloudflared {} from {} (connected {}, data centers {}){}",
            c.version,
            c.origin_ip,
            ago(c.opened, now),
            c.colos.join(", "),
            if outdated(&c.version, latest) {
                format!(" — older than the latest {latest}")
            } else {
                String::new()
            }
        ));
    }
    p.push_str("\n\nIf it's down: find which machine or container should run it and why it stopped; if it's no longer needed, say which DNS records to delete. If connectors are outdated: say how to update each one without dropping traffic. Don't delete Tunnels or DNS records without asking me first.\n\n");
    p.push_str(CF_CLI);
    p
}

/// The prompt that hands a Worker's errors to Droid.
pub fn worker_prompt(w: &Worker, mcp: bool, now: u64) -> String {
    let mut p = if w.errors > 0 {
        format!(
            "The Cloudflare Worker `{}` logged {} errors in the last 24 hours.",
            w.name, w.errors
        )
    } else {
        format!("Check the health of the Cloudflare Worker `{}`.", w.name)
    };
    if !w.domains.is_empty() {
        p.push_str(&format!(" It serves {}.", w.domains.join(", ")));
    }
    if w.requests > 0 {
        p.push_str(&format!(
            " In 24 h it handled {} requests; CPU per request p50 {}, p99 {}.",
            w.requests,
            ms(w.cpu_p50),
            ms(w.cpu_p99)
        ));
    }
    if w.bot_noise() {
        p.push_str(&format!(
            " Nearly all of them come from bots probing for files that don't exist ({}), so visitors aren't affected.",
            w.probed().iter().take(6).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    p.push('\n');
    for (i, s) in w.samples.iter().take(3).enumerate() {
        let what = if s.url.is_empty() {
            s.trigger.clone()
        } else {
            format!(
                "{} {}",
                s.trigger.split(' ').next().unwrap_or_default(),
                s.url
            )
        };
        p.push_str(&format!(
            "\n{} ({}, {}):\n```\n{}\n```\n",
            if i == 0 {
                "Latest error"
            } else {
                "Earlier error"
            },
            ago(s.when, now),
            what.trim(),
            s.message
        ));
    }
    if w.bot_noise() {
        p.push_str("\nIf this project doesn't hold the Worker's code, say so before changing anything. Check whether the zone already blocks these paths (a WAF custom rule) and whether real routes also log errors; if it's only bots, propose the smallest change that keeps them out of the Worker and its logs, without touching how real pages render.");
    } else {
        p.push_str("\nIf this project doesn't hold the Worker's code, say so before changing anything. Otherwise find the cause in the code and fix it.");
    }
    if mcp {
        p.push_str(" The Cloudflare MCP server is connected: use it to query this Worker's logs (Workers Observability) for more context.");
    } else {
        p.push_str(&format!(
            " For live logs you can run `npx wrangler tail {} --format pretty`.",
            w.name
        ));
    }
    p.push(' ');
    p.push_str(CF_CLI);
    p
}

/// The prompt that asks Droid where a domain's 5xx come from.
pub fn zone_prompt(z: &Zone, workers: &[&Worker], mcp: bool) -> String {
    let mut p = format!(
        "The domain `{}` (Cloudflare zone, {} plan) answered {} server errors (5xx) out of {} requests in the last 24 hours.\n\nBy status:\n",
        z.name,
        z.plan,
        z.server_errors(),
        z.served()
    );
    for (code, n) in z.server_statuses() {
        p.push_str(&format!("- {n} × {code}: {}\n", status_meaning_en(code)));
    }
    if !z.failing.is_empty() {
        p.push_str("\nURLs with the most 5xx:\n");
        for f in &z.failing {
            p.push_str(&format!(
                "- {} × {} https://{}{}\n",
                f.count, f.status, f.host, f.path
            ));
        }
    }
    if !workers.is_empty() {
        p.push_str("\nWorkers on this domain:\n");
        for w in workers {
            p.push_str(&format!("- {} ({})\n", w.name, w.domains.join(", ")));
        }
    }
    p.push_str("\nFind out where each kind of error comes from and what fixes it. Tell real failures apart from bots probing for files that don't exist. ");
    if mcp {
        p.push_str("The Cloudflare MCP server is connected: use it to check the zone's DNS records, Cloudflare Tunnels, SSL/TLS mode and the Workers' logs. ");
    }
    p.push_str("Don't change Cloudflare settings without asking me first; if the fix is in this project's code, make it. ");
    p.push_str(CF_CLI);
    p
}

/// The prompt that asks Droid why AI Gateway requests fail.
pub fn gateway_prompt(g: &Gateway, mcp: bool, now: u64) -> String {
    let mut p = format!(
        "Requests through my Cloudflare AI Gateway `{}` are failing: {} of the last {} failed ({} logged in total).\n\nLatest requests:\n",
        g.id,
        g.failures(),
        g.recent.len(),
        g.logged
    );
    for c in g.recent.iter().take(8) {
        p.push_str(&format!(
            "- {} {} → {} ({})\n",
            c.provider,
            c.model,
            c.status,
            ago(c.when, now)
        ));
    }
    p.push_str("\nFind which app sends these requests and why they fail (for example, 401 is a bad key, 402 missing credits or billing, 429 a rate limit), then fix it if the cause is in this project. ");
    p.push_str(&tools_hint(
        mcp,
        &format!("read the gateway `{}`'s logs and settings", g.id),
    ));
    p
}
