# Connections: Implementation Plan

> **For agentic workers:** build each pull request with `lfg` or `tdd`. Steps use
> checkbox (`- [ ]`) syntax for tracking.

**Goal:** One `Connection` model in core that every agent, git, GitHub and
service uses, shown as Settings › Connections and in onboarding, with sign-ins
that finish by themselves and failures that show their fix in place.

**Spec:** `docs/superpowers/specs/2026-12-09-connections-design.md`. ADR 0010.

**Shape:** a Linear project, one issue per pull request. PR 1 is the base; 2–6
stack on 1 and not on each other; 7 needs 1 and lands with whatever of 3–6 has
merged; 8 needs 7; 9 needs 3.

```
1 core model ─┬─ 2 credential store
              ├─ 3 agents ──── 9 registry agents (ACP authenticate)
              ├─ 4 git
              ├─ 5 GitHub
              ├─ 6 services (needs 2)
              └─ 7 Settings › Connections ── 8 onboarding, rail, doctor
```

## Global constraints

- Build and test without the browser: `--no-default-features --features extras`.
- Refactor pull requests (2, parts of 3, 5, 6) change no behavior. A person
  signed in before is signed in after: keyring accounts and `sessions.json`
  paths stay as they are.
- No `t!` text is matched to find a problem. Text matching is only for a CLI's
  own output, inside that connection's `classify`, with a test per phrase.
- `check()` never blocks the UI thread and never takes longer than its timeout;
  a timeout is `Offline`.
- No code behind `team` or `coderlabs`; nothing in `cloud/`.
- Tests in `#[cfg(test)] mod tests` at the bottom of the file they test.

## 1. Core model — `feat(connection): add the connection model and registry`

Files: `core/src/connection/{mod,status,sign_in,registry,watch,cli}.rs`,
`core/src/lib.rs`, `GLOSSARY.md` (Connection, Sign-in), `locales/en.arb`.

- [ ] `Status`, `Group`, `SignIn`, `SignOut`, `Form`, `Install`, `Problem`, the
      `Connection` trait as in the spec.
- [ ] `Registry`: register, list by group, find by id, `check_all` on a thread
      pool with a per-connection timeout.
- [ ] `Watch`: Waiting → Done / Failed, from `src/extensions_view/signin.rs`
      (which then uses it).
- [ ] `cli::CliConnection`: program lookup, check command, sign-in/out args,
      signed-out phrases.
- Test: watch transitions with a fake clock; a check that hangs is `Offline`;
  `CliConnection::classify` per phrase; the extensions sign-in card's tests pass.
- Check: clippy, `cargo test -p arakun-core connection`, `cargo test extensions_view`.

## 2. Credential store — `refactor(secrets): keep service sign-ins in one store`

Files: `core/src/connection/credentials.rs`; callers in `src/linear/mod.rs`,
`src/posthog/mod.rs`, `src/doop/mod.rs`, `src/github/pilot.rs`,
`core/src/agent/{cliproxy,seats,account}.rs`, `src/arakun_teams/{mod,store}.rs`,
`src/voice.rs`.

- [ ] `Sessions<T>` (the shared `sessions.json` + keyring shape) and one
      `move_to_keyring`.
- [ ] Move each caller; drop the copies. Direct `platform::keyring` calls go
      through `secret_store`.
- Test: a store written by today's Linear, PostHog and Doop code loads unchanged
  (fixtures); a plaintext secret moves to the keyring once.
- Check: clippy, tests for the modules touched.

## 3. Agents — `feat(agent): report agent sign-in as a connection`

Files: `core/src/agent/{kind,cli_login,workers_ai,launch}.rs`,
`core/src/connection/agents.rs`, `src/doctor.rs`, `src/settings_view.rs`.

- [ ] Move `doctor::signed_in` into the agent connections; doctor calls them.
- [ ] `login` / `logout` / `login_hint` read from the connection; doctor's
      hand-written commands go.
- [ ] `says_not_signed_in` and `describe_error` become `classify`; drop the bare
      `contains("auth")` match.
- [ ] Workers AI: missing token → `NeedsSetup` with a Form; the English
      paragraph becomes `t!` keys.
- [ ] Settings' per-agent Sign in / Sign out events collapse into one
      `SignIn(connection id)` event.
- Test: each agent's `check()` against fixture home folders; `classify` on the
  current error texts (keep today's cases); Workers AI with no credentials.
- Check: clippy, `cargo test agent`, `cargo test doctor`.

## 4. git — `feat(git): check identity and explain credential failures`

Files: `core/src/git.rs`, `core/src/connection/git.rs`,
`src/shell/rail_blocks.rs`, `src/profile_dialog.rs`, `src/git_dialogs.rs`.

- [ ] Identity read on each check; drop the `OnceLock` in `rail_blocks.rs`.
- [ ] `NeedsSetup` with a name/email Form → `git config --global`.
- [ ] `git::run` attaches a `Problem` for missing credentials, SSH publickey,
      unknown host key and "tell me who you are".
- [ ] Fixes: `gh auth setup-git` for an HTTPS github.com remote when `gh` is
      signed in; `ssh -T git@<host>` in a terminal otherwise; Windows OpenSSH
      agent hint under `cfg(windows)`.
- [ ] Push and pull failures show the fix button in place.
- Test: `classify` on recorded stderr for each case; identity with a temp
  `HOME` and `GIT_CONFIG_GLOBAL`; a push to a local HTTPS-less remote is unaffected.
- Check: clippy, `cargo test git`.

## 5. GitHub — `refactor(github): use connections for gh and the account`

Files: `src/github/mod.rs`, `src/github_view/mod.rs`, `src/branches.rs`,
`src/ci/mod.rs`, `src/onboarding.rs`, `src/shell/github.rs`,
`core/src/connection/github.rs`, `src/arakun_teams/connection.rs`, `docs/privacy.md`.

- [ ] "GitHub CLI" connection over `gh auth status`; a timeout is `Offline`.
- [ ] "Arakun account" connection over `Teams`' session (registered by the app).
- [ ] Both users known: rows say when they differ (`gh api user` once per check).
- [ ] Remove `github::Problem`, `problem_of`, its string table and the three
      "gh auth login" matches; errors carry a `Problem`.
- [ ] Onboarding runs `gh auth login` instead of copying it.
- Test: offline is not signed out; mismatch; `gh_fix` replaced, CI view tests pass.
- Check: clippy, `cargo test github`, `cargo test ci`, `cargo test branches`.

## 6. Services — `refactor(connection): report services as connections`

Files: `src/{linear,posthog,doop,cloudflare}/`, `core/src/password_manager.rs`,
`src/extensions_view/`, `src/github/pilot.rs`.

- [ ] One connection each over today's code, behind its existing feature.
- [ ] Their `SignedOut` errors map to `Status`; Cloudflare's `signing_in()` uses
      `Watch` instead of only clearing the error.
- Test: each maps signed in, signed out and offline.
- Check: clippy, tests for each module.

## 7. Settings › Connections — `feat(settings): add the connections page`

First: `design-ui` for the page, the row's states (each `Status`, Waiting,
Failed) and the Form. Then `ui-change` and `ui-copy`.

Files: `src/settings_registry.rs` (`Section::Connections`),
`src/settings_view.rs`, `src/connections_view.rs`, `locales/en.arb`, `docs/`.

- [ ] Rows grouped Agents / Code / Services; one action per row; Watch while
      signing in; Off rows folded under "Not used".
- [ ] Agent sections link to their row instead of their own sign-in block.
- [ ] Search finds rows by name.
- Test: row state from each `Status`; `design_lint`, `a11y_lint`, `words_lint`,
  `l10n_lint`.
- Check: clippy, `cargo test settings`, headless screenshots, `design-review`.

## 8. Onboarding, rail, doctor — `feat(onboarding): show connections during setup`

Files: `src/onboarding.rs`, `src/shell/onboarding.rs`, `src/sidebar.rs`,
`src/doctor.rs`, README and `docs/cli.md`.

- [ ] Agents step: the agent rows, with sign-in state and Sign in.
- [ ] Connect step: git identity, GitHub CLI, Arakun account.
- [ ] Rail mark when a connection that is in use needs the person; opens the row.
- [ ] `arakun doctor [--json]` prints from the registry; the JSON keeps its fields.
- Test: onboarding steps with fake connections; doctor JSON snapshot.
- Check: clippy, `cargo test onboarding`, `cargo test doctor`, `design-review`.

## 9. Registry agents — `feat(agent): sign in to acp registry agents`

Files: `core/src/agent/{acp,registry,launch,thread}.rs`,
`core/src/connection/agents.rs`, `docs/privacy.md`, ADR 0009 note.

- [ ] Read `authMethods` from `initialize`; call `authenticate` with the chosen
      method; env-var methods become a Form kept in the credential store and
      passed to that agent's `agent-homes/<id>` environment.
- [ ] `_auth/status_update` updates the row, not only a hint label.
- [ ] Remove the "can't sign in yet" text (`en.arb`).
- Test: a fake ACP agent with each method kind; a key reaches only its agent.
- Check: clippy, `cargo test agent`.
