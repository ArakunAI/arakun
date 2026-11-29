// Your Linear team's current cycle: days left, issues done of the total, the
// scope still open day by day, and the issues you have in progress. One
// GraphQL request to api.linear.app, which only reads; Arakun adds the API
// key to it, and the script never sees it.

fn query() {
    `query {
  viewer {
    teams(first: 20) {
      nodes {
        key name
        activeCycle {
          number name startsAt endsAt
          scopeHistory completedScopeHistory
          issueCountHistory completedIssueCountHistory
        }
      }
    }
    assignedIssues(first: 20, orderBy: updatedAt, filter: { state: { type: { eq: "started" } } }) {
      nodes { identifier title url state { name } team { key } }
    }
  }
}`
}

fn refresh(state) {
    // After a failure, skip a few refreshes before asking Linear again.
    if type_of(state.wait) == "i64" && state.wait > 0 {
        state.wait -= 1;
        return state;
    }
    let r = ();
    try {
        r = fetch(#{
            url: "https://api.linear.app/graphql",
            method: "POST",
            auth: "linear",
            headers: #{ "Content-Type": "application/json" },
            body: to_json(#{ query: query() }),
        });
    } catch (err) {
        return failed(state, `Can't reach Linear: ${err}`);
    }
    let viewer = if r.ok && type_of(r.json) == "map" && type_of(r.json.data) == "map" {
        r.json.data.viewer
    } else {
        ()
    };
    if type_of(viewer) != "map" {
        return failed(state, linear_error(r));
    }

    // The first of your teams with a cycle running.
    let team = ();
    for t in viewer.teams?.nodes ?? [] {
        if type_of(team) == "()" && type_of(t.activeCycle) == "map" {
            team = t;
        }
    }
    if type_of(team) == "()" {
        return #{ none: "None of your teams has a cycle running" };
    }
    let c = team.activeCycle;
    let scope = c.scopeHistory ?? [];
    let closed = c.completedScopeHistory ?? [];
    let burn = [];
    for i in 0..scope.len() {
        let done = if i < closed.len() { num(closed[i]) } else { 0.0 };
        burn.push(num(scope[i]) - done);
    }
    // There is no clock in a widget. The histories have one entry for each
    // day of the cycle so far, so the days left are its length minus those.
    let days = 0;
    let starts = epoch(c.startsAt);
    let ends = epoch(c.endsAt);
    if type_of(starts) == "i64" && type_of(ends) == "i64" {
        days = (ends - starts + 43200) / 86400;
    }
    let left = days - (if scope.is_empty() { 0 } else { scope.len() - 1 });

    let mine = [];
    for i in viewer.assignedIssues?.nodes ?? [] {
        mine.push(#{
            id: i.identifier ?? "",
            title: i.title ?? "",
            url: i.url ?? "",
            state: i.state?.name ?? "",
            team: i.team?.key ?? "",
        });
    }
    #{
        team: team.key ?? "",
        team_name: team.name ?? "",
        cycle: c.number ?? 0,
        cycle_name: c.name ?? "",
        days: days,
        days_left: if left > 0 { left } else { 0 },
        done: last(c.completedIssueCountHistory),
        total: last(c.issueCountHistory),
        burn: burn,
        mine: mine,
    }
}

// What went wrong, in words, for the view. Linear answers most errors with
// 400 and a code in the error's extensions.
fn linear_error(r) {
    let code = "";
    let said = "";
    if type_of(r.json) == "map" && type_of(r.json.errors) == "array" && !r.json.errors.is_empty() {
        let e = r.json.errors[0];
        code = e.extensions?.code ?? "";
        said = e.message ?? "";
    }
    if r.status == 401 || code == "AUTHENTICATION_ERROR" {
        "Linear did not accept the API key. Add a new one in the widget's settings."
    } else if r.status == 429 || code == "RATELIMITED" {
        "Linear's rate limit is used up. Trying again in a few minutes."
    } else if r.status == 403 || code == "FORBIDDEN" {
        "The API key can't read your teams. Give it read access."
    } else if said != "" {
        `Linear said: ${said}`
    } else {
        `Linear answered ${r.status}`
    }
}

// Keeps the last cycle, notes the error and how many refreshes to skip: 1,
// 3, 7, then 15 after failures in a row.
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

fn num(x) {
    switch type_of(x) {
        "i64" => x.to_float(),
        "f32" => x,
        _ => 0.0,
    }
}

// The last entry of a history, as a whole number.
fn last(history) {
    if type_of(history) != "array" || history.is_empty() {
        0
    } else {
        num(history[history.len() - 1]).round().to_int()
    }
}

// Seconds since 1970 of a time such as 2026-11-23T08:00:00.000Z, or ()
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

fn days_word(n) {
    if n == 1 { "1 day" } else { `${n} days` }
}

fn view(state, size) {
    if type_of(state.none) == "string" {
        return empty(state.none);
    }
    let error = if type_of(state.error) == "string" { state.error } else { "" };
    if type_of(state.cycle) != "i64" {
        return empty(if error != "" { error } else { "Waiting for Linear" });
    }

    let done = if type_of(state.done) == "i64" { state.done } else { 0 };
    let total = if type_of(state.total) == "i64" { state.total } else { 0 };
    let open = if total > done { total - done } else { 0 };
    let days = if type_of(state.days_left) == "i64" { state.days_left } else { 0 };
    let mine = if type_of(state.mine) == "array" { state.mine } else { [] };

    let out = [];
    if error != "" {
        out.push(text(error, "attention"));
    }
    if size == "small" {
        out.push(text(`${open} left · Cycle ${state.cycle} · ${days_word(days)}`));
        return stack(out);
    }

    let title = if type_of(state.cycle_name) == "string" && state.cycle_name != "" {
        `Cycle ${state.cycle} · ${state.cycle_name}`
    } else {
        `Cycle ${state.cycle}`
    };
    out.push(row([
        badge(title, "link"),
        text(`${state.team_name} · ${days_word(days)} left`, if days <= 1 { "attention" } else { "muted" }),
    ]));
    let share = if total > 0 { done.to_float() / total.to_float() } else { 0.0 };
    out.push(meter(share, `${done} of ${total} issues done`));
    if type_of(state.burn) == "array" && state.burn.len() > 1 {
        out.push(text("Scope still open, day by day", "muted"));
        out.push(sparkline(state.burn));
    }

    if mine.is_empty() {
        out.push(empty("You have nothing in progress"));
        return stack(out);
    }
    out.push(text("Your issues in progress", "muted"));
    if size == "tab" {
        for i in mine {
            let name = `${i.id} ${i.title}`;
            out.push(row([
                dot("link", i.state),
                if i.url.starts_with("https://") { link(name, i.url) } else { text(name) },
            ]));
        }
    } else {
        out.push(list(mine.extract(0, 5).map(|i| #{
            dot: "link",
            title: `${i.id} ${i.title}`,
            detail: i.state,
        })));
        if mine.len() > 5 {
            out.push(text(`and ${mine.len() - 5} more`, "muted"));
        }
    }
    stack(out)
}
