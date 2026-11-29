// The project's branch and its sessions, with how many need you.
// Arakun gives a widget only the title, state, agent and branch of each
// session: never its messages.

fn refresh(state) {
    let g = git();
    let branch = if type_of(g) == "map" { g.branch } else { "" };
    #{ branch: branch, sessions: sessions() }
}

// A session's state as a tone: amber only for the ones waiting on you.
fn dot_for(state) {
    switch state {
        "needs you" => "attention",
        "working" => "link",
        "error" => "error",
        _ => "success",
    }
}

fn view(state, size) {
    let all = if type_of(state.sessions) == "array" { state.sessions } else { [] };
    let branch = if type_of(state.branch) == "string" && state.branch != "" {
        state.branch
    } else {
        "No branch"
    };
    let waiting = all.filter(|s| s.state == "needs you").len();
    let need = stat(#{
        label: if waiting == 1 { "needs you" } else { "need you" },
        value: waiting,
        tone: if waiting > 0 { "attention" } else { "muted" },
    });
    let head = row([badge(branch), need]);
    if all.is_empty() {
        return stack([head, empty("No sessions in this project yet")]);
    }
    let small = size == "small";
    let shown = if small { all.extract(0, 3) } else { all };
    // The agent only where there is room for it: the tab.
    let rows = shown.map(|s| #{
        dot: dot_for(s.state),
        title: s.title,
        detail: if small { "" } else { s.state },
        time: if size == "tab" { s.agent } else { "" },
    });
    if small {
        stack([need, list(rows)])
    } else {
        stack([head, list(rows)])
    }
}
