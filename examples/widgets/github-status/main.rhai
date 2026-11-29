// GitHub's status page: the overall status, and the components that are
// not operational. It reaches www.githubstatus.com and nothing else.

fn refresh(state) {
    let r = fetch("https://www.githubstatus.com/api/v2/summary.json");
    if !r.ok {
        throw `www.githubstatus.com answered ${r.status}`;
    }
    let s = r.json;
    let down = [];
    for c in s.components {
        // A group only sums up the components in it.
        if c.status != "operational" && c.group != true {
            down.push(#{ name: c.name, status: c.status });
        }
    }
    #{ indicator: s.status.indicator, down: down }
}

fn tone_for(indicator) {
    switch indicator {
        "none" => "success",
        "minor" => "attention",
        "maintenance" => "link",
        _ => "error",
    }
}

fn word_for(indicator) {
    switch indicator {
        "none" => "Operational",
        "minor" => "Minor issues",
        "major" => "Major outage",
        "critical" => "Critical outage",
        "maintenance" => "Maintenance",
        _ => "Unknown",
    }
}

fn dot_for(status) {
    switch status {
        "degraded_performance" => "attention",
        "partial_outage" => "attention",
        "under_maintenance" => "link",
        _ => "error",
    }
}

// "partial_outage" as "partial outage".
fn words(status) {
    let w = status;
    w.replace("_", " ");
    w
}

fn view(state, size) {
    let down = if type_of(state.down) == "array" { state.down } else { [] };
    let overall = badge(word_for(state.indicator), tone_for(state.indicator));
    let small = size == "small";
    let body = if down.is_empty() {
        text("All systems operational", "success")
    } else {
        let shown = if small { down.extract(0, 3) } else { down };
        list(shown.map(|c| #{
            dot: dot_for(c.status),
            title: c.name,
            detail: if small { "" } else { words(c.status) },
        }))
    };
    if small {
        stack([overall, body])
    } else {
        stack([
            row([overall, link("www.githubstatus.com", "https://www.githubstatus.com")]),
            body,
        ])
    }
}
