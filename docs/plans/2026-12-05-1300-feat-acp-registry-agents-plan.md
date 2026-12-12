---
title: Run any agent from the ACP registry - Plan
type: feat
date: 2026-12-05
topic: acp-registry-agents
execution: code
---

# Run any agent from the ACP registry - Plan

## Goal Capsule

- **Objective:** a user can pick any agent listed in the [ACP registry](https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json) (Gemini CLI, GitHub Copilot, Goose, Qwen Code, Cline and about 40 more) and run a session with it, the same way as the built-in agents.
- **Means:** a new variant `AgentKind::Registry(RegistryId)` whose spec is built from the registry entry (ADR 0009). Arakun installs the pinned npx package, the binary (only when its sha256 matches) or the uvx package into its own folder, and runs it with a private home of its own.
- **Execution profile:** one parent issue (#2547, ARAKUN-1118), one issue and pull request per unit. U1 comes first. U2, U3 and U4 each need U1 and are independent of one another. U5 needs U1.
- **Stop conditions:** stop and report if a unit would touch code behind the private `team` or `coderlabs` features, or if U3 needs a crate whose license is not on the `deny.toml` allow-list.
- **Who finishes:** the executor opens each draft and marks it ready. A person merges.

---

## Where things stand (2026-12-05)

- `AgentKind` (`core/src/agent/kind.rs`) is a `Copy` enum of 8 agents, each with a `&'static AgentSpec`. It appears 873 times in 73 files and is matched exhaustively in 34 places (`grep -rn "AgentKind::WorkersAi =>"`). Stored threads keep it as its serde id, and `from_id` reads an unknown id as Droid.
- `launch::resolve` (`core/src/agent/launch.rs:930`) builds a `LaunchSpec` for each kind. The Claude and Codex adapters are npm packages pinned in `AgentSpec::adapter` and installed into `agents_dir()`. That code is the pattern for npx.
- The sandbox (`core/src/agent/sandbox.rs`) shows each agent its own home folders (`own()`) and scrubs the environment of other tools' secrets (`foreign_secret`, `AGENT_VARS`).
- The default agent is stored as an index into `AgentKind::ALL` (`src/model.rs:17`). That cannot name a registry agent.
- Pickers: `offered_agents` (`src/shell/menus.rs:1931`) and the phone's `agentChoices` (`phone/src/lib/places.ts:22`). The phone already shows an unknown agent key by its key.
- The registry, version `1.0.0`: `{version, agents[], extensions[]}`. Each agent has `id`, `name`, `version`, `description`, `license`, `icon` (an SVG URL) and `distribution` with one or more of:
  - `npx`: `{package: "name@version", args, env?}`. 23 agents.
  - `binary`: per platform (`linux-x86_64`, `darwin-aarch64`, `windows-x86_64`, `-musl` variants and others) `{archive, cmd, args, sha256?, env?}`. 24 agents. Archives are `.tar.gz`, `.zip`, `.tar.bz2`, a bare file or an `.exe`. 37 of 143 entries have no `sha256`.
  - `uvx`: `{package: "name==version", args, env?}`. 2 agents.
- Seven registry entries are agents Arakun has already: `claude-acp`, `codex-acp`, `cursor`, `devin`, `opencode` (and `opencode-v2`), `antigravity-acp`, `factory-droid`. The built-in agent wins, and those entries are hidden.

## Decisions (ADR 0009)

- **A variant, not a new model.** `AgentKind::Registry(RegistryId)`. `RegistryId` is an interned `&'static str`; there are fewer than 100 entries, so leaking them is fine. That keeps `AgentKind` `Copy`. Each exhaustive `match` gets one generic arm. Its serde id is `registry:<id>`. An older Arakun reads that id as Droid, which is what it does with any unknown id.
- **sha256 or nothing.** A binary is installed only when the archive's sha256 matches the registry's. An entry without one shows as unavailable on that platform. npx and uvx packages install at the exact version the registry pins.
- **A private home.** Each registry agent runs with `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` (and `USERPROFILE`/`APPDATA` on Windows) pointing into `agent-homes/<id>`, with or without the sandbox. It signs in and keeps its settings there, and never sees another agent's sign-in. The cost: a sign-in the user already made with that CLI in their own home is not reused.

## Units

### U1. Registry agents in the model, launched with npx — #2549

- New `core/src/agent/registry.rs`:
  - `Registry` is the parsed `registry.json`. It's fetched from the CDN with `ureq`, cached at `agents/registry.json` (a new entry in `core/src/paths.rs`, then regenerate the tables), and refreshed in the background at most once a day. Offline with no cache, there are no registry agents.
  - `RegistryId` (interned), `entries()`, `entry(id)`, and `available(entry, platform)`: the first of npx / binary-with-sha256 / uvx that this build can run. For U1 that is npx only.
  - Entries whose id names a built-in agent are hidden (a const table, tested).
- `kind.rs`:
  - Add `AgentKind::Registry(RegistryId)`. `spec()` returns a leaked `AgentSpec` built from the entry: label = `name`, `cli` = `name`, `install_url` = `website` or `repository`, no login/logout, no adapter, `plan: false`, `override_var: None`.
  - `ALL` stays the built-ins. A new `AgentKind::all()` returns them followed by the registry agents.
  - `id()` returns `registry:<id>`. Serialize and deserialize by `id()` instead of the derive, and keep the built-ins' ids unchanged; the existing test proves it.
  - `icon()` for a registry agent: a generic agent glyph from `ui::icon` (the SVG comes in U2).
- `launch.rs`:
  - `resolve` for `Registry`: `npm install --prefix agents/registry/<id> <package>`, the same way `install_claude_adapter` does it, under the same `INSTALL` lock, reinstalled when the pinned version changes. Then run the package's bin with its `args` and `env`.
  - `adapter_install` reports the same install for the confirm step. `log_path` gives `registry-<id>.log`.
- `sandbox.rs`: `own()` for a registry agent is its private home. The registry `env` names are passed through `foreign_secret`.
- Private home: set the variables above in `LaunchSpec::env`, in `resolve`. The homes live in `agent-homes/<id>`, outside `agents/`: the sandbox shows every agent the `agents/` folder read-only, so a home there would show one agent's sign-in to all of them. The sandbox shows only the agent's own home, writable.
- `src/model.rs`: store the default agent by id (a `Mutex<AgentKind>` or the id string), not an index into `ALL`.
- `offered_agents` and the server's agent list use `AgentKind::all()`. Registry agents go after the built-ins in the picker, as a plain list until U2 designs the picker.
- Sign-in: Arakun does not call `authenticate`. When `session/new` fails with auth required, show the agent's message and its `authMethods` names. A button that calls `authenticate` is U5.
- ADR `docs/adr/0009-registry-agents-are-an-agentkind-variant.md`. Docs: the agents section of the README / `docs/features.md`, and in `docs/privacy.md` the new request to `cdn.agentclientprotocol.com`.
- **Tests:** in `registry.rs`, parse a trimmed copy of the registry (fixture with an npx, a binary and a uvx entry); hide the built-ins' ids; pick a distribution per platform; refuse a binary without sha256. In `kind.rs`, `registry:<id>` round-trips through serde and `parse`, and built-in ids are unchanged. In `launch.rs`, the npx `LaunchSpec` has the private-home variables and the registry `args`/`env`.
- **Check:** `tools/rustfmt.sh --check`, clippy with `--features extras`, `cargo test --locked --no-default-features --features extras agent::` and `-p arakun-core agent paths`.

### U2. Picking a registry agent — #2550, needs U1

- `design-ui` first: 40-odd agents do not fit in the agent menu. The likely shape is that the menu keeps the built-ins plus registry agents the user has used, and a "More agents…" item opens a searchable list showing name, description, license and how it installs (npx / download / uvx, or "not available on this computer").
- Icons: fetch the registry `icon` SVG into `agents/registry/<id>/icon.svg` and draw it with `img`, monochrome like the other agent logos. Use the generic glyph until it's there.
- All words through `t!` and `locales/en.arb` (`ui-copy`). Screenshots with `arakun dev` (`ui-change`).
- Phone: `agentName` shows the registry `name`, which the server sends with its agent list.
- **Tests:** `design_lint`, `a11y_lint`, `words_lint`, `l10n_lint`. A unit test that the menu offers the built-ins first and then the used registry agents.

### U3. Binary distributions — #2551, needs U1

- Download the platform's `archive` into `agents/registry/<id>/<version>/`, check its sha256 before unpacking, then unpack `.tar.gz`, `.tar.bz2` and `.zip`, or keep a bare file or `.exe` as it is. Run `cmd` relative to that folder, `chmod +x` it on Unix, and delete older versions.
- Unpacking: `flate2` + `bzip2` + `tar` + `zip` (MIT / Apache-2.0) through the `deps` skill, rather than the system `tar`, because GNU tar on Linux cannot read zip. Refuse entries that would unpack outside the folder (`..`, absolute paths, symlinks out).
- Platform keys: map `std::env::consts` and the C library (musl) to the registry's keys, and fall back from `-musl` to glibc only when the entry has no musl build.
- **Tests:** sha256 mismatch fails and leaves nothing behind; path traversal in a tar and a zip is refused; platform-key mapping.

### U4. uvx distributions — #2552, needs U1

- Run `uvx <package> <args>` with `UV_TOOL_DIR`/`UV_CACHE_DIR` under `agents/registry/<id>`. Without `uv` on `PATH`, the agent is unavailable and says where to get uv, the way `AgentKind::missing` does for a CLI.
- **Tests:** the `LaunchSpec`; the missing-uv message.

### U5. Signing in through ACP `authenticate` — #2553, needs U1

- When a registry agent reports auth required, show a button for each `authMethods` entry. It calls `authenticate` with that `methodId`, then retries `session/new`. A method that asks for a terminal (the `terminal-auth` extension) opens one with the agent's private home. Check the current ACP spec for the method shapes before building it.
- **Tests:** the thread retries `session/new` after a successful `authenticate`, and shows the error after a failed one.

## Not in this plan

- Replacing the built-in agents with their registry entries. The built-ins have code the registry cannot express: Claude's model env, Droid's native protocol, plan limits.
- Registry agents on cloud machines (`cloud/`). Their image is fixed (ADR 0005).
