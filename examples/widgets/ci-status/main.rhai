// The check runs on this branch's last commit on GitHub: each one's state
// and how long it took, and the state of them all. It reaches
// api.github.com and nothing else; Arakun adds the GitHub token to the
// request, and the script never sees it.

fn refresh(state) {
    // After a failure, skip a few refreshes before asking GitHub again.
    if type_of(state.wait) == "i64" && state.wait > 0 {
        state.wait -= 1;
        return state;
    }
    let g = git();
    if type_of(g) != "map" || g.owner == "" || g.repo == "" {
        return #{ none: "This project has no GitHub remote" };
    }
    if g.head == "" {
        return #{ none: "This repository has no commits yet" };
    }

    let r = ();
    try {
        r = check_runs(g.owner, g.repo, g.head);
        // 422: GitHub doesn't have the commit, so it is not pushed yet.
        // The branch's head on GitHub is the next best thing.
        if r.status == 422 && g.branch != "" {
            r = check_runs(g.owner, g.repo, g.branch);
            r.pushed = false;
        }
    } catch (err) {
        return failed(state, `Can't reach GitHub: ${err}`);
    }
    if !r.ok || type_of(r.json) != "map" || type_of(r.json.check_runs) != "array" {
        return failed(state, github_error(r, g));
    }

    let runs = [];
    let sha = g.head;
    // A check that ran again shows once: GitHub lists the newest first.
    let seen = #{};
    for c in r.json.check_runs {
        sha = c.head_sha ?? sha;
        let name = c.name ?? "";
        if seen.contains(name) {
            continue;
        }
        seen[name] = true;
        let started = epoch(c.started_at);
        let ended = epoch(c.completed_at);
        runs.push(#{
            name: name,
            status: c.status ?? "",
            conclusion: c.conclusion ?? "",
            secs: if type_of(started) == "i64" && type_of(ended) == "i64" { ended - started } else { () },
        });
    }
    #{
        owner: g.owner,
        repo: g.repo,
        branch: g.branch,
        sha: sha,
        pushed: type_of(r.pushed) != "bool",
        runs: runs,
    }
}

fn check_runs(owner, repo, git_ref) {
    fetch(#{
        url: `https://api.github.com/repos/${owner}/${repo}/commits/${git_ref}/check-runs?per_page=100`,
        auth: "github",
        headers: #{
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    })
}

// What went wrong, in words, for the view.
fn github_error(r, g) {
    let said = if type_of(r.json) == "map" && type_of(r.json.message) == "string" {
        r.json.message.to_lower()
    } else {
        ""
    };
    if r.status == 401 {
        "GitHub did not accept the token. Add a new one in the widget's settings."
    } else if r.status == 429 || (r.status == 403 && said.contains("rate limit")) {
        "GitHub's rate limit is used up. Trying again in a few minutes."
    } else if r.status == 403 {
        "The token can't read checks. Give it Checks: read on this repository."
    } else if r.status == 404 {
        `GitHub can't find ${g.owner}/${g.repo}, or the token can't see it`
    } else if r.status == 422 {
        "This commit is not on GitHub yet"
    } else {
        `GitHub answered ${r.status}`
    }
}

// Keeps the last checks, notes the error and how many refreshes to skip:
// 1, 3, 7, then 15 after failures in a row.
fn failed(state, why) {
    let n = if type_of(state.failures) == "i64" { state.failures + 1 } else { 1 };
    let wait = 1;
    for i in 1..n {
        wait = wait * 2 + 1;
    }
    state.failures = n;
    state.wait = if wait > 15 { 15 } else { wait };
    state.error = why;
    state
}

// Seconds since 1970 of a GitHub time such as 2026-11-28T10:04:12Z, or ()
// when there is none.
fn epoch(s) {
    if type_of(s) != "string" || s.len() < 19 {
        return ();
    }
    try {
        let y = parse_int(s.sub_string(0, 4));
        let mo = parse_int(s.sub_string(5, 2));
        let d = parse_int(s.sub_string(8, 2));
        let secs = parse_int(s.sub_string(11, 2)) * 3600
            + parse_int(s.sub_string(14, 2)) * 60
            + parse_int(s.sub_string(17, 2));
        // Days from the civil date (Howard Hinnant's algorithm).
        let yy = if mo <= 2 { y - 1 } else { y };
        let era = yy / 400;
        let yoe = yy - era * 400;
        let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        return (era * 146097 + doe - 719468) * 86400 + secs;
    } catch {
        return ();
    }
}

// A run's outcome as one word: its conclusion once it is done.
fn outcome(run) {
    if run.status == "in_progress" {
        "running"
    } else if run.status != "completed" {
        "queued"
    } else {
        run.conclusion
    }
}

fn tone_for(k) {
    switch k {
        "success" => "success",
        "failure" | "timed_out" | "startup_failure" => "error",
        "action_required" => "attention",
        "running" => "link",
        _ => "muted",
    }
}

fn word_for(k) {
    switch k {
        "success" => "Passed",
        "failure" => "Failed",
        "timed_out" => "Timed out",
        "startup_failure" => "Didn't start",
        "action_required" => "Needs action",
        "running" => "Running",
        "queued" => "Queued",
        "cancelled" => "Cancelled",
        "skipped" => "Skipped",
        "neutral" => "Neutral",
        "stale" => "Stale",
        _ => "Unknown",
    }
}

// Failures first, then what waits on someone, then what still runs.
fn rank(k) {
    switch tone_for(k) {
        "error" => 0,
        "attention" => 1,
        "link" => 2,
        _ => if k == "queued" { 3 } else if k == "success" { 5 } else { 4 },
    }
}

fn joined(words, sep) {
    let out = "";
    for w in words {
        if out != "" { out += sep; }
        out += w;
    }
    out
}

fn took(secs) {
    if type_of(secs) != "i64" || secs < 0 {
        ""
    } else if secs < 60 {
        `${secs}s`
    } else if secs < 3600 {
        let s = secs % 60;
        if s == 0 { `${secs / 60}m` } else { `${secs / 60}m ${s}s` }
    } else {
        `${secs / 3600}h ${(secs % 3600) / 60}m`
    }
}

fn view(state, size) {
    if type_of(state.none) == "string" {
        return empty(state.none);
    }
    let error = if type_of(state.error) == "string" { state.error } else { "" };
    if type_of(state.runs) != "array" {
        return empty(if error != "" { error } else { "Waiting for GitHub" });
    }

    let failing = 0;
    let action = 0;
    let running = 0;
    let passed = 0;
    for run in state.runs {
        let k = outcome(run);
        switch tone_for(k) {
            "error" => { failing += 1; }
            "attention" => { action += 1; }
            "link" => { running += 1; }
            "success" => { passed += 1; }
            _ => { if k == "queued" { running += 1; } }
        }
    }
    let overall = if failing > 0 {
        badge("Failing", "error")
    } else if action > 0 {
        badge("Needs action", "attention")
    } else if running > 0 {
        badge("Running", "link")
    } else if passed > 0 {
        badge("Passing", "success")
    } else if state.runs.is_empty() {
        badge("No checks", "muted")
    } else {
        badge("Done", "muted")
    };
    let counts = [];
    if passed > 0 { counts.push(`${passed} passed`); }
    if failing > 0 { counts.push(`${failing} failed`); }
    if action > 0 { counts.push(`${action} need action`); }
    if running > 0 { counts.push(`${running} running`); }
    let counts = if counts.is_empty() { "No check runs on this commit" } else { joined(counts, " · ") };

    let out = [];
    if error != "" {
        out.push(text(error, "attention"));
    }
    if size == "small" {
        out.push(overall);
        out.push(text(counts, "muted"));
        return stack(out);
    }

    let short = if type_of(state.sha) == "string" { state.sha.sub_string(0, 7) } else { "" };
    out.push(row([overall, text(`${state.branch} · ${short}`, "muted")]));
    if type_of(state.pushed) == "bool" && !state.pushed {
        out.push(text(`Your last commit is not on GitHub yet. These are the checks on ${state.branch} there.`, "muted"));
    }
    out.push(text(counts, "muted"));

    let sorted = [];
    for r in 0..6 {
        sorted += state.runs.filter(|run| rank(outcome(run)) == r);
    }
    let shown = if size == "wide" { sorted.extract(0, 8) } else { sorted };
    if !shown.is_empty() {
        out.push(list(shown.map(|run| #{
            dot: tone_for(outcome(run)),
            title: run.name,
            detail: word_for(outcome(run)),
            time: took(run.secs),
        })));
    }
    if shown.len() < sorted.len() {
        out.push(text(`and ${sorted.len() - shown.len()} more`, "muted"));
    }
    out.push(link("Checks on GitHub", `https://github.com/${state.owner}/${state.repo}/commit/${state.sha}/checks`));
    stack(out)
}
