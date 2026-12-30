//! `arakun doctor [--json]`: what Arakun and its agents need on this computer,
//! one line per check with the command that fixes it. The setup finds the
//! agents and `gh` the same way (`onboarding`); this adds their sign-ins and
//! the tools and system parts the README lists under Requirements. Works
//! without the app, and reads no secret: only whether a sign-in is there.

use serde::Serialize;

use crate::agent::AgentKind;
use crate::connection::agents::AgentConnection;
use crate::connection::{self, Connection as _, SignIn, github::INSTALL_URL};
use crate::onboarding::{self, Readiness};

const USAGE: &str = "\
usage: arakun doctor [--json]

Checks what Arakun and its agents need on this computer: the agents and their
sign-ins, Node.js and npm, git, the GitHub CLI, the browser tabs, the sandbox and
the graphics driver. Prints one line per check, and the command that fixes what
is missing. --json prints the same as JSON. Exits 1 when no agent can run a
session, else 0.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    /// Works, but less: a missing sign-in or optional tool.
    Warn,
    /// Arakun can't run a session.
    Fail,
    /// Not installed, and not needed: an agent the user may not want.
    Off,
}

impl Status {
    fn mark(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
            Status::Off => "-",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Check {
    name: String,
    status: Status,
    detail: String,
    /// The command, or the page, that fixes it.
    fix: Option<String>,
}

fn check(name: &str, status: Status, detail: &str, fix: Option<&str>) -> Check {
    Check {
        name: name.into(),
        status,
        detail: detail.into(),
        fix: fix.map(Into::into),
    }
}

pub fn cli(args: &[String]) -> i32 {
    let as_json = match args {
        [] => false,
        [a] if a == "--json" => true,
        [a] if crate::control::is_help(a) => {
            println!("{USAGE}");
            return 0;
        }
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    // What the app would see, started from the desktop.
    crate::platform::import_login_path();
    let checks = run();
    if as_json {
        let out = json(&checks);
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else {
        print!("{}", text(&checks));
    }
    if ok(&checks) { 0 } else { 1 }
}

/// What `--json` prints.
fn json(checks: &[Check]) -> serde_json::Value {
    serde_json::json!({ "ok": ok(checks), "checks": checks })
}

/// Every check, in the order they print.
fn run() -> Vec<Check> {
    // It asks GitHub, so it runs while the rest look on disk.
    let github = std::thread::spawn(onboarding::find_github);
    let mut checks = agents();
    checks.push(node());
    checks.push(tool(
        "git",
        "git",
        "changes, environments and branches",
        "install git: https://git-scm.com/downloads",
    ));
    checks.push(gh(github.join().unwrap_or(connection::Status::Offline)));
    #[cfg(target_os = "linux")]
    checks.push(tool(
        "bwrap",
        "bwrap",
        "sandboxed and headless agents",
        "install bubblewrap (sudo apt install bubblewrap, or your system's package)",
    ));
    checks.push(browser(crate::browser::health()));
    #[cfg(target_os = "linux")]
    {
        checks.push(display(crate::window_error::check_display()));
        checks.push(vulkan(has_vulkan_driver()));
    }
    checks
}

/// Arakun can run a session when nothing failed.
fn ok(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.status != Status::Fail)
}

// ---------------------------------------------------------------------------
// Agents

/// One row per agent, and a failed one when none of them can run.
fn agents() -> Vec<Check> {
    let mut checks: Vec<Check> = onboarding::find_agents()
        .into_iter()
        .map(|row| {
            let c = AgentConnection::new(row.agent);
            agent(
                row.agent,
                row.state,
                signed_in(&c.check()),
                c.sign_in().as_ref().and_then(command_line),
            )
        })
        .collect();
    checks.push(workers_ai(
        AgentConnection::new(AgentKind::WorkersAi).check(),
    ));
    if let Some(none) = no_agent(&checks) {
        checks.push(none);
    }
    checks
}

/// Whether the agent has a sign-in Arakun can see; `None` when it can't tell.
fn signed_in(status: &connection::Status) -> Option<bool> {
    use connection::Status as S;
    match status {
        S::Ready { .. } => Some(true),
        S::NeedsSignIn | S::Expired => Some(false),
        _ => None,
    }
}

/// A sign-in run in a terminal, as the line to type: the program by its
/// name, not where it was found.
fn command_line(sign_in: &SignIn) -> Option<String> {
    let SignIn::Terminal { program, args } = sign_in else {
        return None;
    };
    let name = std::path::Path::new(program)
        .file_stem()
        .map_or_else(|| program.clone(), |n| n.to_string_lossy().into_owned());
    Some(
        std::iter::once(name)
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn agent(
    agent: AgentKind,
    state: Readiness,
    signed_in: Option<bool>,
    sign_in: Option<String>,
) -> Check {
    let name = agent.label();
    let (installed, first_use) = match state {
        Readiness::Ready => ("installed", false),
        Readiness::OnFirstUse => ("the first session installs it with npm", true),
        Readiness::Missing => {
            let (what, url) = onboarding::install_link(agent);
            let fix = format!("{what}: {url}");
            return check(name, Status::Off, "not installed", Some(&fix));
        }
    };
    match signed_in {
        // Neither installed nor signed in: an agent the user may not want.
        Some(false) if first_use => check(
            name,
            Status::Off,
            &format!("{installed}; no sign-in found"),
            sign_in.as_deref(),
        ),
        Some(false) => check(
            name,
            Status::Warn,
            &format!("{installed}; no sign-in found"),
            sign_in.as_deref(),
        ),
        Some(true) => check(name, Status::Ok, &format!("{installed}, signed in"), None),
        None if first_use => check(name, Status::Ok, installed, None),
        None => check(
            name,
            Status::Ok,
            &format!("{installed}; sign-in not checked"),
            None,
        ),
    }
}

/// Workers AI runs in Arakun itself, on a Cloudflare token.
fn workers_ai(status: connection::Status) -> Check {
    let name = AgentKind::WorkersAi.label();
    match status {
        connection::Status::NeedsSetup { what } => {
            check(name, Status::Off, "no Cloudflare API token", Some(&what))
        }
        _ => check(name, Status::Ok, "Cloudflare API token found", None),
    }
}

/// The failed row when no agent can run a session.
fn no_agent(agents: &[Check]) -> Option<Check> {
    agents.iter().all(|c| c.status == Status::Off).then(|| {
        check(
            "Agents",
            Status::Fail,
            "no agent can run a session",
            Some("install one of the agents above and sign it in"),
        )
    })
}

// ---------------------------------------------------------------------------
// Tools

fn node() -> Check {
    if crate::agent::which("npm").is_some() {
        return check("Node.js", Status::Ok, "npm found", None);
    }
    check(
        "Node.js",
        Status::Warn,
        "no npm: Claude Code and Codex need it",
        Some("install Node.js with npm: https://nodejs.org"),
    )
}

/// A program on the `PATH` that some features need.
fn tool(name: &str, program: &str, for_what: &str, fix: &str) -> Check {
    tool_check(name, crate::agent::which(program).is_some(), for_what, fix)
}

fn tool_check(name: &str, found: bool, for_what: &str, fix: &str) -> Check {
    if found {
        return check(name, Status::Ok, "found", None);
    }
    check(
        name,
        Status::Warn,
        &format!("not found; needed for {for_what}"),
        Some(fix),
    )
}

/// The GitHub CLI's sign-in, as `arakun doctor` prints it.
const GH_LOGIN: &str = "gh auth login";

fn gh(state: connection::Status) -> Check {
    use connection::Status as Gh;
    let name = "GitHub CLI";
    match state {
        Gh::Ready { .. } => check(name, Status::Ok, "gh is signed in", None),
        Gh::Missing { .. } => check(
            name,
            Status::Warn,
            "no gh; needed for CI, pull requests and the GitHub tab",
            Some(&format!("install it from {INSTALL_URL}, then {GH_LOGIN}")),
        ),
        Gh::Offline => check(
            name,
            Status::Warn,
            "GitHub did not answer; is this computer online?",
            None,
        ),
        _ => check(name, Status::Warn, "gh is not signed in", Some(GH_LOGIN)),
    }
}

// ---------------------------------------------------------------------------
// System

const APPARMOR_DOC: &str =
    "https://github.com/ArakunAI/arakun/blob/main/docs/browser.md#browser-tabs-on-ubuntu";

fn browser(health: crate::browser::Health) -> Check {
    use crate::browser::Health;
    let name = "Browser tabs";
    match health {
        Health::Ready => check(name, Status::Ok, "ready", None),
        Health::NotBuilt => check(name, Status::Off, "this build has no browser tabs", None),
        Health::NoRuntime(path) => {
            let fix = if crate::update::release_build() {
                if cfg!(windows) {
                    "install Arakun again: irm https://arakun.ai/install.ps1 | iex"
                } else {
                    "install Arakun again: curl -fsSL https://arakun.ai/install | sh"
                }
            } else {
                "tools/install-cef.sh"
            };
            check(
                name,
                Status::Warn,
                &format!("no browser runtime at {}", path.display()),
                Some(fix),
            )
        }
        Health::SandboxBlocked => check(
            name,
            Status::Warn,
            "AppArmor blocks Chromium's sandbox; arakun needs a profile",
            Some(&format!("add the profile in {APPARMOR_DOC}")),
        ),
    }
}

#[cfg(target_os = "linux")]
fn display(found: Result<(), String>) -> Check {
    match found {
        Ok(()) => check("Desktop", Status::Ok, "Wayland or X11 answers", None),
        Err(e) => check(
            "Desktop",
            Status::Warn,
            &format!("{e}; the window can't open here"),
            Some("run it on your desktop, or arakun server serve on a machine without one"),
        ),
    }
}

#[cfg(target_os = "linux")]
fn vulkan(found: bool) -> Check {
    if found {
        return check("Vulkan", Status::Ok, "a driver is installed", None);
    }
    check(
        "Vulkan",
        Status::Warn,
        "no Vulkan driver found; the window may not open",
        Some(
            "install mesa-vulkan-drivers (Debian, Ubuntu, Fedora), vulkan-radeon, vulkan-intel \
             or vulkan-swrast (Arch), or the NVIDIA driver",
        ),
    )
}

/// Whether a Vulkan driver is installed: a manifest where the Vulkan loader
/// looks for one, or a variable that names one.
#[cfg(target_os = "linux")]
fn has_vulkan_driver() -> bool {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    if var("VK_DRIVER_FILES").is_some() || var("VK_ICD_FILENAMES").is_some() {
        return true;
    }
    let data_dirs = var("XDG_DATA_DIRS")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<std::path::PathBuf> = vec![
        crate::platform::data_home().join("vulkan/icd.d"),
        "/etc/vulkan/icd.d".into(),
    ];
    dirs.extend(
        data_dirs
            .split(':')
            .filter(|d| !d.is_empty())
            .map(|d| std::path::Path::new(d).join("vulkan/icd.d")),
    );
    dirs.iter().any(|d| has_manifest(d))
}

#[cfg(target_os = "linux")]
fn has_manifest(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "json"))
    })
}

// ---------------------------------------------------------------------------
// Output

/// One line per check, the fix below it, and a last line that sums it up.
fn text(checks: &[Check]) -> String {
    let wide = checks
        .iter()
        .map(|c| c.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for c in checks {
        out.push_str(&format!(
            "{:<5} {:<wide$}  {}\n",
            c.status.mark(),
            c.name,
            c.detail
        ));
        if let Some(fix) = &c.fix {
            out.push_str(&format!("{:<5} {:<wide$}  fix: {fix}\n", "", ""));
        }
    }
    let warnings = checks.iter().filter(|c| c.status == Status::Warn).count();
    out.push('\n');
    out.push_str(&match (ok(checks), warnings) {
        (false, _) => "Arakun can't run a session yet: fix what says FAIL.\n".to_string(),
        (true, 0) => "Everything Arakun needs is here.\n".to_string(),
        (true, 1) => "Arakun can run sessions; 1 thing could be better.\n".to_string(),
        (true, n) => format!("Arakun can run sessions; {n} things could be better.\n"),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_says_whether_it_is_signed_in() {
        let login = || Some("grok login".to_string());
        let ready = agent(AgentKind::GrokBuild, Readiness::Ready, Some(true), login());
        assert_eq!(ready.status, Status::Ok);
        assert_eq!(ready.detail, "installed, signed in");
        assert_eq!(ready.fix, None);

        let out = agent(AgentKind::GrokBuild, Readiness::Ready, Some(false), login());
        assert_eq!(out.status, Status::Warn);
        assert_eq!(out.fix.as_deref(), Some("grok login"));

        let droid = agent(AgentKind::Droid, Readiness::Ready, None, None);
        assert_eq!(droid.status, Status::Ok);
        assert!(droid.detail.contains("not checked"));

        let npm = agent(AgentKind::Claude, Readiness::OnFirstUse, Some(true), None);
        assert_eq!(npm.status, Status::Ok);
        assert!(npm.detail.contains("npm"));
        // An adapter not installed and not signed in is an agent not in use.
        let codex = Some("codex login".to_string());
        let unused = agent(AgentKind::Codex, Readiness::OnFirstUse, Some(false), codex);
        assert_eq!(unused.status, Status::Off);
        assert!(unused.fix.unwrap().starts_with("codex login"));

        let missing = agent(AgentKind::OpenCode, Readiness::Missing, Some(false), None);
        assert_eq!(missing.status, Status::Off);
        assert!(missing.fix.unwrap().contains("https://"));
    }

    #[test]
    fn a_connection_that_cant_tell_is_no_answer() {
        use connection::Status as S;
        assert_eq!(signed_in(&S::Ready { who: None }), Some(true));
        assert_eq!(signed_in(&S::NeedsSignIn), Some(false));
        assert_eq!(signed_in(&S::Expired), Some(false));
        assert_eq!(signed_in(&S::Unknown { why: "x".into() }), None);
        assert_eq!(signed_in(&S::Offline), None);
    }

    #[test]
    fn the_sign_in_shows_the_program_by_its_name() {
        let line = command_line(&SignIn::Terminal {
            program: "/home/u/.local/bin/claude".into(),
            args: vec!["/login".into()],
        });
        assert_eq!(line.as_deref(), Some("claude /login"));
        let droid = command_line(&SignIn::Terminal {
            program: "droid".into(),
            args: vec![],
        });
        assert_eq!(droid.as_deref(), Some("droid"));
        let form = SignIn::Form(connection::Form { fields: vec![] });
        assert_eq!(command_line(&form), None);
    }

    #[test]
    fn it_fails_only_when_no_agent_can_run() {
        let no_token = || connection::Status::NeedsSetup {
            what: "set CLOUDFLARE_API_TOKEN".into(),
        };
        let off = vec![
            agent(AgentKind::Claude, Readiness::Missing, None, None),
            workers_ai(no_token()),
        ];
        let none = no_agent(&off).unwrap();
        assert_eq!(none.status, Status::Fail);
        assert_eq!(off[1].fix.as_deref(), Some("set CLOUDFLARE_API_TOKEN"));

        // A missing sign-in is a warning: the agent still starts and asks.
        let one = vec![
            agent(AgentKind::Claude, Readiness::Ready, Some(false), None),
            workers_ai(no_token()),
        ];
        assert!(no_agent(&one).is_none());
        assert!(ok(&one));

        let mut all = off.clone();
        all.push(none);
        assert!(!ok(&all));
    }

    #[test]
    fn gh_says_how_to_sign_in() {
        use crate::connection::{Install, Status as Gh};
        assert_eq!(gh(Gh::Ready { who: None }).status, Status::Ok);
        assert_eq!(gh(Gh::NeedsSignIn).fix.as_deref(), Some("gh auth login"));
        let none = gh(Gh::Missing {
            install: Install::Page(INSTALL_URL.into()),
        });
        assert!(none.fix.unwrap().contains("https://cli.github.com"));
        // Offline is not signed out: signing in again would not help.
        assert_eq!(gh(Gh::Offline).fix, None);
    }

    #[test]
    fn the_browser_check_points_at_the_apparmor_profile() {
        use crate::browser::Health;
        let blocked = browser(Health::SandboxBlocked);
        assert_eq!(blocked.status, Status::Warn);
        assert!(blocked.fix.unwrap().contains("#browser-tabs-on-ubuntu"));
        assert_eq!(browser(Health::NotBuilt).status, Status::Off);
        let missing = browser(Health::NoRuntime("/x/libcef.so".into()));
        assert!(missing.detail.contains("/x/libcef.so"));
        assert!(missing.fix.is_some());
    }

    #[test]
    fn a_missing_tool_names_what_needs_it() {
        let found = tool_check("git", true, "branches", "install git");
        assert_eq!(found.status, Status::Ok);
        let missing = tool_check("git", false, "branches", "install git");
        assert_eq!(missing.status, Status::Warn);
        assert_eq!(missing.detail, "not found; needed for branches");
    }

    #[test]
    fn the_text_lines_up_and_sums_up() {
        let checks = vec![
            check("git", Status::Ok, "found", None),
            check(
                "GitHub CLI",
                Status::Warn,
                "not signed in",
                Some("gh auth login"),
            ),
        ];
        assert_eq!(
            text(&checks),
            "ok    git         found\n\
             warn  GitHub CLI  not signed in\n\
             \x20                 fix: gh auth login\n\
             \n\
             Arakun can run sessions; 1 thing could be better.\n"
        );
        let failed = vec![check("Agents", Status::Fail, "none", None)];
        assert!(text(&failed).ends_with("fix what says FAIL.\n"));
    }

    #[test]
    fn json_names_the_status_in_lower_case() {
        let v = serde_json::to_value(check("git", Status::Warn, "x", Some("y"))).unwrap();
        assert_eq!(v["status"], "warn");
        assert_eq!(v["fix"], "y");
        let v = serde_json::to_value(check("git", Status::Ok, "x", None)).unwrap();
        assert!(v["fix"].is_null());
    }

    #[test]
    fn the_usage_line_matches_the_command_list() {
        assert_eq!(
            crate::cli::usage("doctor").as_deref(),
            Some("arakun doctor [--json]")
        );
        assert!(USAGE.starts_with("usage: arakun doctor [--json]\n"));
    }

    #[test]
    fn json_shape_of_doctor() {
        let checks = [
            check("git", Status::Ok, "/usr/bin/git", None),
            check("gh", Status::Warn, "not signed in", Some("gh auth login")),
            check("agents", Status::Fail, "none", None),
            check("Codex", Status::Off, "not installed", None),
        ];
        crate::json_shape::Shape::new("arakun doctor --json", [json(&checks)])
            .words(&["checks[].status"])
            .check();
    }
}
