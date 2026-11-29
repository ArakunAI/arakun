// This repository's open pull requests: the ones ready to merge first, then
// the ones waiting on a review, then the rest. One GraphQL request to
// api.github.com gives each one's review state and checks; Arakun adds the
// GitHub token to it, and the script never sees it.

fn query() {
    `query($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 30, orderBy: {field: UPDATED_AT, direction: DESC}) {
      totalCount
      nodes {
        number title url isDraft reviewDecision mergeable
        author { login }
        commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
      }
    }
  }
}`
}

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

    let r = ();
    try {
        r = fetch(#{
            url: "https://api.github.com/graphql",
            method: "POST",
            auth: "github",
            headers: #{ "Content-Type": "application/json" },
            body: to_json(#{ query: query(), variables: #{ owner: g.owner, name: g.repo } }),
        });
    } catch (err) {
        return failed(state, `Can't reach GitHub: ${err}`);
    }
    let repo = if r.ok && type_of(r.json) == "map" && type_of(r.json.data) == "map" {
        r.json.data.repository
    } else {
        ()
    };
    if type_of(repo) != "map" {
        return failed(state, github_error(r, g));
    }

    let prs = [];
    for p in repo.pullRequests?.nodes ?? [] {
        let checks = "";
        for c in p.commits?.nodes ?? [] {
            checks = c.commit?.statusCheckRollup?.state ?? "";
        }
        prs.push(#{
            number: p.number,
            title: p.title ?? "",
            url: p.url ?? "",
            draft: type_of(p.isDraft) == "bool" && p.isDraft,
            review: p.reviewDecision ?? "",
            mergeable: p.mergeable ?? "",
            checks: checks,
            author: p.author?.login ?? "",
        });
    }
    #{ owner: g.owner, repo: g.repo, total: repo.pullRequests?.totalCount ?? prs.len(), prs: prs }
}

// What went wrong, in words, for the view. GraphQL can answer 200 with
// errors, so their type counts as much as the status.
fn github_error(r, g) {
    let kind = "";
    let said = "";
    if type_of(r.json) == "map" {
        if type_of(r.json.errors) == "array" && !r.json.errors.is_empty() {
            kind = r.json.errors[0]["type"] ?? "";
            said = r.json.errors[0].message ?? "";
        } else if type_of(r.json.message) == "string" {
            said = r.json.message;
        }
    }
    if r.status == 401 {
        "GitHub did not accept the token. Add a new one in the widget's settings."
    } else if kind == "RATE_LIMITED" || r.status == 429 || (r.status == 403 && said.to_lower().contains("rate limit")) {
        "GitHub's rate limit is used up. Trying again in a few minutes."
    } else if kind == "NOT_FOUND" || r.status == 404 {
        `GitHub can't find ${g.owner}/${g.repo}, or the token can't see it`
    } else if r.status == 403 || kind == "FORBIDDEN" {
        "The token can't read pull requests. Give it Pull requests: read on this repository."
    } else if said != "" {
        `GitHub said: ${said}`
    } else {
        `GitHub answered ${r.status}`
    }
}

// Keeps the last pull requests, notes the error and how many refreshes to
// skip: 1, 3, 7, then 15 after failures in a row.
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

// Where a pull request stands, as one word. Ready to merge: not a draft, no
// conflicts, checks passing or none, and approved or no review required.
fn stand(pr) {
    if pr.draft {
        "draft"
    } else if pr.mergeable == "CONFLICTING" {
        "conflict"
    } else if pr.checks == "FAILURE" || pr.checks == "ERROR" {
        "failing"
    } else if pr.review == "CHANGES_REQUESTED" {
        "changes"
    } else if pr.review == "REVIEW_REQUIRED" {
        "review"
    } else if pr.checks == "PENDING" || pr.checks == "EXPECTED" {
        "running"
    } else {
        "ready"
    }
}

fn tone_for(s) {
    switch s {
        "ready" => "success",
        "review" | "changes" => "attention",
        "running" => "link",
        "failing" | "conflict" => "error",
        _ => "muted",
    }
}

fn word_for(s) {
    switch s {
        "ready" => "Ready to merge",
        "review" => "Needs review",
        "running" => "Checks running",
        "changes" => "Changes requested",
        "failing" => "Checks failing",
        "conflict" => "Has conflicts",
        _ => "Draft",
    }
}

// "Approved · checks pass", for the tab.
fn summary(pr) {
    let review = switch pr.review {
        "APPROVED" => "Approved",
        "CHANGES_REQUESTED" => "Changes requested",
        "REVIEW_REQUIRED" => "Review required",
        _ => "No review required",
    };
    let checks = switch pr.checks {
        "SUCCESS" => "checks pass",
        "FAILURE" | "ERROR" => "checks fail",
        "PENDING" | "EXPECTED" => "checks running",
        _ => "no checks",
    };
    let out = `${review} · ${checks}`;
    if pr.author != "" {
        out += ` · ${pr.author}`;
    }
    out
}

fn view(state, size) {
    if type_of(state.none) == "string" {
        return empty(state.none);
    }
    let error = if type_of(state.error) == "string" { state.error } else { "" };
    if type_of(state.prs) != "array" {
        return empty(if error != "" { error } else { "Waiting for GitHub" });
    }

    let sorted = [];
    for s in ["ready", "review", "running", "changes", "failing", "conflict", "draft"] {
        sorted += state.prs.filter(|pr| stand(pr) == s);
    }
    let ready = state.prs.filter(|pr| stand(pr) == "ready").len();
    let review = state.prs.filter(|pr| stand(pr) == "review").len();
    let total = if type_of(state.total) == "i64" { state.total } else { state.prs.len() };

    let out = [];
    if error != "" {
        out.push(text(error, "attention"));
    }
    if size == "small" {
        out.push(row([
            stat(#{ label: "ready", value: ready, tone: if ready > 0 { "success" } else { "muted" } }),
            stat(#{ label: "need review", value: review, tone: if review > 0 { "attention" } else { "muted" } }),
            stat(#{ label: "open", value: total }),
        ]));
        return stack(out);
    }

    out.push(row([
        badge(`${ready} ready to merge`, if ready > 0 { "success" } else { "muted" }),
        text(`${total} open`, "muted"),
    ]));
    if sorted.is_empty() {
        out.push(empty("No open pull requests"));
        return stack(out);
    }
    let shown = if size == "wide" { sorted.extract(0, 6) } else { sorted };
    let tab = size == "tab";
    for pr in shown {
        let s = stand(pr);
        let name = `#${pr.number} ${pr.title}`;
        let line = [
            dot(tone_for(s), word_for(s)),
            if pr.url.starts_with("https://") { link(name, pr.url) } else { text(name) },
        ];
        if tab {
            line.push(text(summary(pr), "muted"));
        }
        out.push(row(line));
    }
    let more = total - shown.len();
    if more > 0 {
        out.push(link(`and ${more} more on GitHub`, `https://github.com/${state.owner}/${state.repo}/pulls`));
    }
    stack(out)
}
