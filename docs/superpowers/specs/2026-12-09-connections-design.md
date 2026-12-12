# Connections: one way to set up and sign in

## Why

Arakun works with many things a person has to install or sign in to: seven
coding agents and the ACP registry's, git, the `gh` CLI, the Arakun account,
Linear, PostHog, Doop, Cloudflare, 1Password, MCP servers, arakun-pilot. Each
does it its own way today:

- About 17 types say "signed out", one per integration (`github::Problem`,
  `linear::ApiError`, `doop::Error`, `cloudflare::LoadError`, …).
- Failures are found by matching English text, sometimes text Arakun itself
  localized (`github::problem_of` keeps a table of every string it showed).
- After a sign-in in a terminal (agents, `gh`, `cf`), nothing notices it
  finished. Only the MCP sign-in card waits for the result.
- Onboarding shows whether an agent is installed, not whether it is signed in;
  `arakun doctor` knows, with its own copy of the sign-in commands.
- git identity is never checked, and a push to an HTTPS remote with no
  credential helper fails with git's raw text (`GIT_TERMINAL_PROMPT=0`).
- Agents from the ACP registry can't sign in from Arakun at all.
- The same keyring and `sessions.json` code is written six and three times.
- Two GitHub sign-ins (`gh` and the Arakun account) are never shown together.

## What changes for the person

- **Settings › Connections** lists everything Arakun works with, in three
  groups: **Agents**, **Code** (git, GitHub CLI, Arakun account) and
  **Services** (Linear, PostHog, Doop, Cloudflare, 1Password, MCP servers,
  arakun-pilot). Each row says how it stands and offers the one thing that
  fixes it.
- **Sign in finishes by itself.** After a sign-in starts, the row waits and
  turns Ready when it worked, or says why it didn't, without reopening anything.
- **Onboarding** shows the same rows: its Agents step shows sign-in state and a
  Sign in button, and its Connect step adds git identity and the GitHub rows.
- **A rail mark** appears only when something the person uses needs them (an
  expired agent sign-in, `gh` signed out while the GitHub tab is on). It opens
  the row.
- **Failures say what to do in place.** A push that fails for want of
  credentials, an agent whose sign-in expired, `gh` signed out: each shows the
  row's fix where it failed, the same fix the page offers.
- **`arakun doctor`** prints the same list.

## Connections page

Settings › Connections, in the Arakun group after Account. Someone opens it to
see why an agent or a tool doesn't work, or to sign in before they need it; the
one action on each row is what fixes it. Designed in a background run: not
approved yet.

```
Connections
Everything Arakun signs in to or sets up, and how each one stands.

AGENTS
┌──────────────────────────────────────────────────────────────────────┐
│ Claude Code                                                          │
│ ● Signed in as sam@example.com                            Sign out   │  quiet
│ Codex                                                                │
│ ● Not signed in                                        [ Sign in ]   │
│ Devin                                                                │
│ ◌ Waiting for the sign-in to finish                         Cancel   │
│ Workers AI                                                           │
│ ● Needs an account ID and an API token                 [ Set up ]    │
│   Account ID  [ 0123abcd…            ]                               │
│   API token   [ ••••••••             ]                               │
│   Enter both the account ID and the API token.     Cancel  [ Save ]  │
│ Droid                                                                │
│   Droid keeps its sign-in to itself, so Arakun can't see …           │
└──────────────────────────────────────────────────────────────────────┘
CODE
┌──────────────────────────────────────────────────────────────────────┐
│ git                                                                  │
│ ● Couldn't check: no answer in time                   [ Try again ]  │
└──────────────────────────────────────────────────────────────────────┘
▸ 2 connections not used or not checked
```

A group is a card under its caption, as every Settings section is. A row is the
label, a status line under it with its mark, and the action on the right. Rows
keep the registry's order.

| State | Mark | Status line | Action |
| --- | --- | --- | --- |
| Checking (first check, after 400 ms) | none | Checking… | none |
| `Ready { who }` | green | Signed in as {who}, or Ready | Sign out, quiet, when `sign_out()` exists |
| `NeedsSignIn` | amber | Not signed in | Sign in |
| `Expired` | amber | The sign-in expired | Sign in |
| `Missing` | amber | Not installed | Install: opens the page, or runs the command in a terminal |
| `NeedsSetup { what }` | amber | {what} | Set up |
| `Offline` | gray | Couldn't check: no answer in time | Try again (checks again) |
| `Unknown { why }` | gray | {why} | Sign in when `sign_in()` exists; Sign out, quiet, when `sign_out()` exists |
| `Off` | gray, folded | Not used | Set up when `sign_in()` exists |
| Waiting | spinner | Waiting for the sign-in to finish… | Cancel, quiet |
| Failed | red | Why: the wait ran out, or what `submit` said | Try again (starts the sign-in again) |

The mark is never alone: the status line says the same in words. A row with
no action has none: no disabled button.

**Signing in.** Sign in, Set up and Try again start the connection's
`sign_in()`:

- `Terminal`: Settings closes and the terminal opens where the shell opens an
  agent's sign-in today. The row waits.
- `Browser`: the page opens; Settings stays. The row waits.
- `Form`: the fields open under the row, the first one focused. Secret fields
  show dots. Enter or Save keeps them (`submit`, off the UI thread); Esc or
  Cancel closes them. An error shows under the fields; success closes them and
  checks the row again.

A row that is `Unknown` isn't waited for: it would never turn Ready, so the
wait would only run out. It is checked again when the window comes back.

A wait checks the row every `POLL` until it is Ready (the wait ends, the row
shows Ready) or `WAIT` runs out (Failed). The wait lives with the shell, not
the dialog, so closing Settings for a terminal sign-in doesn't stop it, and
reopening shows where it got to.

**Checks** run all at once off the UI thread with `Registry::check_all`, at
most 5 seconds, when the page opens and again each time the window becomes
active. The last answers stay between openings, so a second visit shows them
at once.

**Not used.** Off rows sit under one fold under the last group, closed by
default: "n connections not used or not checked". `Unknown` rows that offer
nothing to do fold there too: the ACP registry's agents are dozens of rows
that say "can't see whether it is signed in" until PR 9 lets them sign in. The fold is a button with its open state for screen readers.

**An empty group** is left out, caption and all: Code and Services stay hidden
until a connection joins them. A group whose rows are all Off is left out too.

**Search** finds the section by its name, its words (sign in, install, set up,
token, …) and the label of any connection. A search for a label shows only the
rows it names.

**Agent sections** keep their own status line and notices; the Sign in and
Sign out buttons there become "Open Connections", which selects this page.

**Keyboard and screen readers.** Every button is reached with Tab and named by
its words; the fold says whether it is open. Nothing moves while idle: only the
spinner of a waiting row loops, and it stands still with Reduce motion.

Decided against: a menu for Sign out (one quiet button is fewer steps and the
row has room); a group per fold of Off rows (three folds for two rows); an
"empty" line per group (it says nothing the missing caption doesn't).

## The model

A new module, `core/src/connection/`, used by the app, `arakun-server` and
`arakun doctor`.

```rust
pub trait Connection: Send + Sync {
    /// Stable: "agent:claude", "git", "github-cli", "arakun-account", "linear".
    fn id(&self) -> &str;
    fn group(&self) -> Group;              // Agents, Code, Services
    fn label(&self) -> SharedString;
    /// Blocking, off the UI thread, bounded by a timeout.
    fn check(&self) -> Status;
    fn sign_in(&self) -> Option<SignIn>;
    fn sign_out(&self) -> Option<SignOut>;
    /// Keeps what the person typed into a SignIn::Form.
    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString>;
    /// Turns a failure text from this integration into a problem it knows.
    fn classify(&self, error: &str) -> Option<Problem>;
}

pub enum Status {
    Ready { who: Option<String> },   // "rik@…", "rikvisser", a workspace
    NeedsSignIn,
    Expired,
    Missing { install: Install },    // not installed
    NeedsSetup { what: Text },       // installed, signed in, not usable yet
    Offline,                         // could not ask: never shown as signed out
    Unknown { why: Text },           // the integration can't tell
    Off,                             // not used; not counted as a problem
}

pub enum SignIn {
    Terminal { program: String, args: Vec<String> },
    Browser { url: String },             // OAuth, then check() until Ready
    Form(Form),                          // API key, identity, URL + token
    // Added with the connections that need them:
    DeviceCode,                          // the Arakun account (PR 5)
    Acp { methods: Vec<AuthMethod> },    // registry agents (PR 9)
}
```

`Problem` holds a `Status` plus the fix (`SignIn`, a command, or a page), so a
failure anywhere turns into the same row. Errors carry a `Problem` when one
is known, so a view never parses its own words back.

**The registry** (`connection::Registry`) holds every connection. Core
registers agents, git and the GitHub CLI; the app adds the Arakun account and
the services, whose code lives in `src/`. `arakun-server` registers only what
core has, so the split needs no new `host.rs` field.

**Waiting for a sign-in** (`connection::Watch`) generalizes
`extensions_view/signin.rs`: Waiting → Done or Failed(why). It calls `check()`
every 2 seconds for up to 5 minutes, and again when the window gets focus.

**A CLI table** (`connection::cli`) covers what goes through a CLI (agents,
`gh`, `cf`, `op`): how to find the program, how to check, how to sign in and
out, and the text that means signed out. `AgentSpec`'s `login`, `logout` and
`login_hint` move into it, and doctor's copies go.

**One credential store** (`connection::credentials`) replaces the six
`move_to_keyring` copies and the three `sessions.json` stores (Linear, PostHog,
Doop), on top of `secret_store`. `account.rs`, `arakun_teams` and `voice.rs`
stop calling `platform::keyring` directly.

## Each connection

**Agents.** `check()` is today's `doctor::signed_in`, moved to core. Droid,
Workers AI and registry agents say `Unknown` where they can't tell, never Ready.
Workers AI's missing-token text becomes a `NeedsSetup` with a Form (account
id + token). Registry agents get the ACP `authMethods` / `authenticate`
handshake: the row offers each method the agent declares, an env-var method
becomes a Form whose value goes to the credential store and into that agent's
environment.

**git.**
- Identity: reads `user.name` and `user.email` on each check (not once into a
  `OnceLock`), `NeedsSetup` when either is missing, fixed with a Form that runs
  `git config --global`.
- Credentials: `classify` knows "could not read Username", "Authentication
  failed", "Permission denied (publickey)" and an unknown host key. The fix for
  an HTTPS github.com remote is `gh auth setup-git` (when `gh` is signed in);
  for SSH it opens a terminal on `ssh -T` for the host. `git::run` returns the
  `Problem` with its error, so push and pull show the fix.

**GitHub, two rows, linked.** "GitHub CLI" is the `gh` session (no token kept,
as today). "Arakun account" is the device-flow sign-in for Teams, the relay,
cloud and phone. When both are signed in as different GitHub users, both rows
say so. `gh` timing out is `Offline`, not signed out. `github::Problem`,
`problem_of` and the repeated "gh auth login" matches go.

**Services.** Linear, PostHog, Doop, Cloudflare, 1Password, MCP servers and
arakun-pilot each implement the trait over their code as it is; their
signed-out errors map to `Status`. Each stays behind its existing cargo
feature, if it has one.

## Not in this

- Statuses of a remote environment's server: a remote session keeps today's
  sign-in (a terminal on that server). Reporting server statuses is a later
  step; `arakun-server` already has the registry for it.
- One GitHub token for everything (rejected: it would keep a token Arakun
  doesn't keep today, with broad scopes).
- A Connections tab of its own (rejected: a page most people rarely open).

## Constraints

- **Where code lives:** the trait, registry, watch, CLI table, credential store,
  agents, git and GitHub CLI in `core/`; the account and services in `src/`.
- **Platforms:** git credential helpers differ (osxkeychain, Credential Manager,
  libsecret), so the hints name the platform's helper under `cfg`. Windows
  OpenSSH agent: the SSH fix says to start the service when it is off.
- **Optional parts:** no new feature; Connections is not optional.
- **Interface:** the page and the rail mark follow `docs/design.md`, `theme`,
  `ui`, `ui::motion`; every string is a `t!` key; `design-ui` sets the states and
  mockup before the UI pull request. New glossary words: **Connection**,
  **Sign-in**.
- **Storage:** no new files; the credential store keeps the existing keyring
  accounts and `sessions.json` paths, so nobody is signed out by the move.
- **Privacy:** one new call, `gh api user`, to compare the two GitHub users; it
  goes to GitHub through `gh` only. `docs/privacy.md` says so.
- **License:** nothing in `cloud/`.

## Decision

A trait and registry in core (ADR 0010), over a table only (API-key and OAuth
services don't fit one) or a page over today's code (keeps the duplication).
