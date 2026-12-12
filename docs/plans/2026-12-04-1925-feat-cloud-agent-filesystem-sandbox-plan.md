---
title: Run cloud agents inside the filesystem sandbox - Plan
type: feat
date: 2026-12-04
topic: cloud-agent-filesystem-sandbox
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-plan-bootstrap
execution: code
---

# Run cloud agents inside the filesystem sandbox - Plan

## Goal Capsule

- **Objective:** An agent on a cloud machine can write only its session's folder, its own tool folders, caches and a temporary folder, as on the desktop with Sandbox agents on.
- **Means:** bubblewrap, started by `as-agent` after the switch to the user `agent` (KTD1), running the command core's sandbox builds (KTD2). Each place on the server keeps its own choice. The choice is on by default where the server is told so, which is the cloud machine (KTD4). The owner turns it off per project from the app (KTD5).
- **Product authority:** The Product Contract wins on behavior. The KTDs win on mechanism within it.
- **Execution profile:** Four pull requests, stacked, each with its own issue under ARAKUN-443 (#1509). See Sequencing.
- **Stop conditions:** Stop and report if a step would copy code across the `cloud/` license line, touch the private `team` or `coderlabs` features, or if bwrap started by `as-agent` fails on the test Worker.
- **Who finishes:** The executor opens each draft, gets the required checks green and marks it ready. A person merges.
- **Open blockers:** None. The probe of 4 Dec 2026 (comment on ARAKUN-443) found that unprivileged user namespaces work in a Cloudflare container and Landlock does not.

---

## Product Contract

### Summary

On a cloud machine, a session's agent runs inside bubblewrap by default. It can change its own folder (`/work/<repo>` or one of its environments) and its tool and cache folders. Everything else is read-only: other projects in `/work`, `agent`'s shell files and sign-ins outside its tool's folder, the repository's Git config and hooks. Secret files in the workspace stay hidden. In Settings › Project, the owner turns this off for a project that lives on a server, as for a project on this computer.

### Problem Frame

Today `arakun-server` never sandboxes an agent. `sandbox::set_projects` is called only by the app (`src/shell.rs`), so `sandbox::wanted` is always false on a server. On a cloud machine an agent runs as `agent`. It can write anything `agent` or the group `work` owns: every repository in `/work`, `/home/agent/.bashrc`, the Claude Code and Codex settings and hooks, and `.git/hooks` that the server's own git later runs. ARAKUN-844 decided the sandbox is on by default for cloud sessions, with the owner able to turn it off per project.

### Key Decisions

- **bubblewrap, not Landlock.** In a Cloudflare container, Landlock answers `ENOSYS`, and unprivileged user namespaces work for `agent` (no capabilities, `no_new_privs`). (Probe, 4 Dec 2026.)
- **Core builds the sandbox; `as-agent` only starts it.** One policy for the desktop and the cloud, including the frozen Git config and hooks and the hidden secret files. (session-settled: user-approved, chosen over a fixed policy written in `as-agent`.)
- **On by default on the cloud machine, off by default elsewhere.** A self-hosted `arakun-server` keeps today's behavior unless its operator says otherwise. (ARAKUN-844, "Sandbox".)
- **The choice is per place on the server**, set from the app's project settings. Today a server keeps a project's other settings too (Settings › Project says "This project comes from a server, which keeps its own settings").

### Requirements

- R1. On a cloud machine, a new session's agent (Claude Code, Codex) starts inside bubblewrap unless its place has the sandbox off.
- R2. Inside, the agent can write its workspace, the repository's shared Git folder (but not its config, hooks or `commondir`), its own folders in `/home/agent` (`.claude`, `.codex` and the rest of `own()`), the caches in `/home/agent` and its own `/tmp`. Everything else is read-only or hidden, as on the desktop.
- R3. The model key still reaches the agent, and still does not reach `arakun-server`'s environment.
- R4. The owner turns the sandbox off or on for a project on a server in Settings › Project. The choice survives a restart of the server and the machine (it is in the server's store, on the disk).
- R5. A server that isn't told to sandbox by default (any `arakun-server` other than the cloud machine) behaves as today until a place is turned on.
- R6. An older app with a newer server sees no new prompt and keeps working. A newer app with an older server shows no switch for it.
- R7. Workers AI, which runs its tools in arakun itself, refuses to start sandboxed with the message it gives today.

### Scope Boundaries

- No control socket on the server. A sandboxed agent there gets no `request_secret` card and no `arakun` commands, as `docs/server.md` already says ("A sandboxed agent there doesn't get the card yet").
- No network limits. Those are ARAKUN-444 / ADR 0006.
- The terminal is not sandboxed. It is the owner's own shell.
- `arakun-server`'s inheritable and bounding capability sets (the probe's last finding) go to a separate issue.
- Saved secrets and "Pass to agents" for server projects are not part of this. `pass` stays empty on the server.

### Success Criteria

- On the test Worker, a Claude Code session in `/work/<repo>` has `bwrap` as its adapter's ancestor. From inside the session, `touch /work/other/x`, `touch ~/.bashrc` and `touch .git/hooks/pre-commit` fail, and `touch ./x` and `touch /tmp/x` work.
- Turning the switch off in the app and starting a new session runs the adapter without bwrap, and the choice is still off after the machine sleeps and wakes.

---

## Planning Contract

### Key Technical Decisions

- **KTD1. bwrap starts inside `as-agent`.** `cloud/machine/run` gets a sixth name, `/opt/arakun/bin/sandbox`. `as-agent sandbox <args>` loads `model.env` as root, drops to `agent` with `setpriv` as it does now (no capabilities, `no_new_privs`), and runs `/usr/bin/bwrap <args>`. bwrap can't go outside `sudo` instead: sudo is setuid and can't raise privileges under bwrap's `no_new_privs`, and bwrap's `--tmpfs /run` would hide `model.env`. The command inside bwrap is the usual override, `/opt/arakun/bin/claude-acp`. Running as `agent` already, it reaches `as-agent claude-acp` without sudo. That second `as-agent` can't read `model.env` (hidden), and doesn't need to: the key is already in the environment. Letting `arakun` pass bwrap's arguments gives it no new way to the key. It can already reach an agent's environment through a terminal as `agent` (cloud/README.md, Users).
- **KTD2. The server points core's runner at it.** `hs::find_runner` already reads `ARAKUN_BWRAP`, and on a server only `agent::sandbox` calls it (the headless sandbox is the app's). The entrypoint sets `ARAKUN_BWRAP=/opt/arakun/bin/sandbox` for the server. `Session::read`, `write` and `command` then also run as `agent`, which is right.
- **KTD3. A sandbox for an agent of another user.** When `platform::agent_home()` differs from `platform::home()` (`ARAKUN_AGENT_HOME` is set, as on the cloud machine), `Session::new`:
  - takes the agent's home for `own`, `CACHES`, `own_frozen`, the hide list and `claude_dir`/`codex_dir`;
  - leaves out binds whose source is in the server's own home (the agents' folder, the memory root, the control socket's folder). `agent` can't reach them, and bwrap, running as `agent`, would fail on them. No `ARAKUN_SOCKET` inside;
  - makes its session folder under a folder `agent` can write, named by `ARAKUN_SANDBOXES` (the image makes `/var/lib/arakun-sandboxes`, `arakun:work`, 2770; root owns `/var/lib`, so `agent` can't plant a link in its place). The server runs with umask 002, and the setgid folder gives what it makes there the group `work`, so `agent` can write its `tmp`. `remove_leftovers` looks there too;
  - creates the files it freezes in `agent`'s home (`materialize`, and `seed` of `.claude.json`) as `agent`, through `agent_files::runner()`, the program that already writes `agent`'s files. The `.git` stand-ins in `/work` are made as now: `/work` is the group `work`'s, setgid.
- **KTD4. A sandbox choice per place.** `store::Place` gains `sandbox: Option<bool>`; `None` means the server's default. The default is on when the server's environment has `ARAKUN_SERVER_SANDBOX=1`, which the cloud entrypoint sets (U1). The daemon calls `sandbox::set_projects` with every place and its answer at start, and again when places or a choice change. `pass` and `secrets` stay empty. Environments (worktrees) of a place are covered by `wanted`'s shared-Git-folder match.
- **KTD5. One message to change it.** `ClientMsg::PlaceSandbox { path, on }` sets the choice and answers with a new `inbox`. `inbox_place` gains `"sandbox": bool`, the answer in force. An app that gets no `sandbox` field shows no switch (R6). The relay doesn't parse these frames: they are end-to-end encrypted, so `cloud/` doesn't change for it.
- **KTD6. The app's switch.** For a project with places on a server, Settings › Project shows "Sandbox agents" for each server it has places on. Turning it sends `PlaceSandbox` for each of the project's places on that server. The copy comes from `ui-copy`, and the layout of a project with folders both here and on a server from `design-ui`.

### High-Level Technical Design

```
arakun-server (user arakun, ARAKUN_BWRAP=/opt/arakun/bin/sandbox)
  thread.rs connect(): wanted(cwd) -> Session::new (other-user mode) -> wrap(spec)
  spawns: /opt/arakun/bin/sandbox <bwrap args> -- /usr/bin/env -u ... /opt/arakun/bin/claude-acp
    run  -> sudo -n -E as-agent sandbox <args>
    as-agent (root): load model.env, nice, oom 500, setpriv -> agent, no caps, no_new_privs
      /usr/bin/bwrap <args>                  (unprivileged user namespace, as agent)
        /opt/arakun/bin/claude-acp -> run -> as-agent claude-acp (already agent)
          claude-agent-acp
```

### Sequencing

1. U1, the image, ships alone: nothing uses `sandbox` yet. It carries every `machine/` change of this plan, the entrypoint's variables included, because each image change resets every machine's disk and needs a notice a week ahead (cloud/README.md, Changing the image). A server without U3 ignores the variables.
2. U2, core, ships alone: it only changes behavior when `ARAKUN_AGENT_HOME` differs from home *and* a project is sandboxed, which nothing on a server asks for yet.
3. U3, the server, stacks on U1 and U2 and turns it on for the cloud machine. Try it on the test Worker before marking it ready.
4. U4, the protocol and the app, stacks on U3.

## Implementation Units

### U1. The image runs bwrap as `agent`

**Goal:** `/opt/arakun/bin/sandbox <args>` runs `bwrap <args>` as `agent`, with the model key, without capabilities.

**Requirements:** R1, R3

**Files:** `cloud/machine/Dockerfile` (install `bubblewrap`; link `run` as `/opt/arakun/bin/sandbox`; make `/var/lib/arakun-sandboxes`), `cloud/machine/as-agent` (a `sandbox` program: `/usr/bin/bwrap`, which takes the arguments as they come), `cloud/machine/run` and `sudoers` (the name in their headers), `cloud/machine/entrypoint.sh` (`ARAKUN_SERVER_SANDBOX=1`, `ARAKUN_BWRAP`, `ARAKUN_SANDBOXES` for the server), `cloud/README.md` (Users, Tools).

**Approach:** `as-agent sandbox` loads `model.env` like the adapters do, not like `terminal`. It applies the same Codex `DEFAULT_AUTH_REQUEST` rule only to the inner `codex-acp`, which already does it.

**Test scenarios:** The image builds. On the test Worker, from a terminal as `agent`: `/opt/arakun/bin/sandbox --ro-bind / / --bind /work/a /work/a --proc /proc --dev /dev -- sh -c 'touch /work/a/x && ! touch /work/b/x'` succeeds. `grep Cap /proc/self/status` inside shows all zeros.

**Verification:** Build and deploy to the test Worker by hand (cloud/README.md, The test Worker), run the scenarios, and deploy `main` again afterwards.

### U2. Core sandboxes an agent of another user

**Goal:** KTD3.

**Requirements:** R2, R3

**Files:** `core/src/agent/sandbox.rs` (`Session::new`, `bwrap_args`, tests), `core/src/agent/agent_files.rs` (a helper to create a file or folder as the agent, if none fits), `core/src/paths.rs` (if the sandboxes folder becomes a named path), `docs/storage-and-env.md` (`ARAKUN_SANDBOXES`).

**Approach:** One function decides the mode (`agent_home() != home()`), so tests can drive it with `ARAKUN_AGENT_HOME`. Leave the desktop path unchanged.

**Test scenarios** (in `sandbox.rs` tests, with `ARAKUN_AGENT_HOME` pointing at a temp folder):
- `own`, the caches and the frozen files are under the agent's home, not `$HOME`.
- No bind's source is under `$HOME`, and no `ARAKUN_SOCKET` is set.
- The session folder is under `ARAKUN_SANDBOXES`, and its `tmp` is mode 2770.
- Without `ARAKUN_AGENT_HOME`, the arguments are the same as before (a snapshot of an existing test).

**Verification:** `cargo test --locked --no-default-features --features extras sandbox`, and clippy.

### U3. The server sandboxes its places

**Goal:** KTD4. The cloud machine turns it on.

**Requirements:** R1, R5, R7

**Files:** `core/src/server/store.rs` (`Place.sandbox`, serde default), `core/src/server/daemon.rs` (call `set_projects` at start and on change), `docs/server.md`, `docs/storage-and-env.md`, `cloud/README.md`, new `docs/adr/0007-cloud-agents-run-in-bubblewrap.md`.

**Test scenarios:**
- A store without the field loads, with `sandbox: None`.
- With `ARAKUN_SERVER_SANDBOX=1`, `wanted` is true for a place and for a worktree of its repository. Without it, it is false. An explicit `Some(false)` wins over the default.
- Workers AI in a sandboxed place gives today's error.

**Verification:** The tests, then the Success Criteria on the test Worker with a real Claude Code session.

### U4. The owner turns it off per project

**Goal:** KTD5 and KTD6.

**Requirements:** R4, R6

**Files:** `core/src/phone/mod.rs` (`ClientMsg::PlaceSandbox`), `core/src/phone/wire.rs` (`inbox_place` `sandbox`), `core/src/server/daemon.rs` (handle it), `src/shell/servers.rs` (read it, send it), `src/model.rs` (the server places' choice), `src/settings_view.rs` (the switch for a project on a server), `locales/en.arb`, `src/shell/phone.rs` (keep the phone's match exhaustive), `docs/server.md`.

**Test scenarios:** The daemon test sets a place off and on and sees it in `inbox`. The wire test checks that `sandbox` is in `inbox_place`. The app reads an `inbox` without `sandbox` as "no switch".

**Verification:** The tests, `design-review` of the settings row in `arakun dev`, then on the test Worker: switch off, new session, no bwrap; sleep and wake, still off.

## Verification Contract

- Each unit's tests and the AGENTS.md "Before you commit" checks for what it touches.
- U1 and U3 on a real container on the test Worker, deployed by hand. The machine is removed afterwards, and `main` is deployed again.
- This dev machine limits unprivileged user namespaces (AppArmor), so bwrap tests that need them run in CI, not here.

## Definition of Done

All four pull requests are merged. The Success Criteria hold on production after the deploy. ARAKUN-443 is closed with a comment that links ADR 0007.
