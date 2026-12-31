# Storage and environment variables

Where Arakun keeps its files, and every environment variable it reads. On Windows, the
data folder is `%LOCALAPPDATA%\arakun`; [docs/windows.md](windows.md) has the same
tables with Windows paths.

## The data folder

Arakun keeps its files in `~/.local/share/arakun` (`$XDG_DATA_HOME/arakun` when
`XDG_DATA_HOME` is an absolute path), on Linux and macOS alike.

The window's state is `state.json` there. Next to it are `state.json.lock` (held while
an Arakun runs on it), `state.json.seen` (the sessions it has seen listed, so it only
deletes the files of sessions it knew) and `state.onboarding.json` (that the first-run
setup was done). `ARAKUN_STATE` names another state file: a second Arakun, such as the
test one `arakun dev` starts, then keeps its own files in that folder.

If Arakun can't read one of its files, it renames it to `<name>.corrupt-<time>` and
starts that part fresh. See [First launch](features.md#first-launch) for how to restore it.

Each file has the number of its format at the top, as `version`; plain lists, such as
`prompts.json`, have none. What a newer Arakun added within the same format stays in the
file when an older one saves it, except in the sidebar layout and inside an automation.
A file of a newer format is left as it is: the older
Arakun goes on without it, says so, and does not save over it.

What you pick in Settings › General, Privacy and Branches, and each agent's default
model, is kept in one file, `settings.json` in the same folder, with one section per page. You can back it up, copy
it to another computer or edit it by hand; a setting it leaves out keeps its default.
A running Arakun reads it again when it changes, except for the two Privacy switches
and the language, which a hand edit changes at the next start. Older versions kept each of these
settings in a file of its own (`redacted`, `show-secrets`, `drive-any-page`, `no-auto-update`,
`open-links`, `update-channel`, `settle-after-merge`, `env-cleanup` and
`branch-namer.json`); the first start moves them into `settings.json` and removes them.

A session's transcript (`sessions/`), its linked note (`linked/`) and the images pasted
into it (`pastes/`) stay until you remove the session. If Settings › Branches › Remove
archived sessions after is set (`branches.remove_archived_sessions` in `settings.json`,
in days), an archived session goes with its files once that long has passed since it
was archived or last used. When an environment or project goes, its sessions' files
go with it. The files of a session no state lists any more are deleted a week later.
An image pasted into the composer, or sent from the phone, that no session's transcript or
linked note and no saved draft mentions is deleted once it is a week old, such as one you
took out of a draft. Arakun looks when it starts and then once a day.

At the same times Arakun tidies what removed environments left behind, in each project
on this computer. It runs `git worktree prune`, and it forgets the checkpoints and
history of environments that no longer exist. A folder in
`~/arakun-workspaces/<project>` that git does not list as a worktree is a leftover
folder. Arakun removes it when it holds only build output (`target/`, `node_modules/`
and the like) and nothing in it changed for a day, and an alert says how much space that
freed. A leftover folder with any other file in it stays.

If Settings › Branches › Free build output is set (`branches.free_build_output` in
`settings.json`, in days), Arakun also deletes the build output of environments unused
that long. See [Build output freed](features.md#workspace).

<!-- paths: generated from core/src/paths.rs -->

### This Arakun's own

With `ARAKUN_STATE` set, these are in the folder of that file instead.

| What | Where |
|---|---|
| Sessions and their transcripts | `~/.local/share/arakun/sessions/` |
| Sessions written out as Markdown for another agent to read | `~/.local/share/arakun/linked/` |
| Images pasted into the composer, sent from the phone, or returned by a tool | `~/.local/share/arakun/pastes/` |
| Images picked as project icons | `~/.local/share/arakun/project-icons/` |
| Sessions that run without a window | `~/.local/share/arakun/headless/` |
| The Chats space: the folder its sessions work in, and what they write there | `~/.local/share/arakun/chats/` |
| Memory (or the folder `ARAKUN_MEMORY_DIR` names) | `~/.local/share/arakun/memory/` |
| Bots (experimental): each bot's settings, `SOUL.md`, `MEMORY.md`, skills, items and automations, with their images, groups, folders and your templates | `~/.local/share/arakun/bots/` |
| Your settings from Settings › General, Privacy and Branches, and each agent's default model | `~/.local/share/arakun/settings.json` |
| The sidebar's layout | `~/.local/share/arakun/sidebar.json` |
| The optional tabs turned on in Settings › Tabs | `~/.local/share/arakun/extensions.json` |
| Which of the GitHub, Linear and Artifacts tabs you had on, until the notice that says where they went is closed | `~/.local/share/arakun/retired-tabs.json` |
| Prompts sent from the composer, for ↑ and ↓ | `~/.local/share/arakun/history.json` |
| Saved prompts | `~/.local/share/arakun/prompts.json` |
| Notice history | `~/.local/share/arakun/notices.json` |
| Saved palettes | `~/.local/share/arakun/palettes.json` |
| Community widgets: each version's files under `<author>/<name>/<version>`, and `widgets.toml` with where each shows and what you allowed it (its tokens are in the keyring) | `~/.local/share/arakun/widgets/` |
| Automations: their triggers, steps and where they run | `~/.local/share/arakun/automations.json` |
| Each automation's last runs, and the runs that wait in line | `~/.local/share/arakun/automation-runs.json` |
| The automations made in the palette up to 0.51. The first start after it moves them to `automations.json` | `~/.local/share/arakun/rules.json` |
| Pins: rows of the palette (`Alt+P`), and links, commands and files from Arrange sidebar | `~/.local/share/arakun/pins.json` |
| Profiles: the groups of projects of the sidebar's Profiles layout | `~/.local/share/arakun/profiles.json` |
| Your to-dos, added from the palette | `~/.local/share/arakun/todos.json` |
| The tasks checked off in plans an agent drew in a session | `~/.local/share/arakun/plans.json` |
| What the palette ranks first | `~/.local/share/arakun/palette-frecency.json` |
| Voice settings | `~/.local/share/arakun/voice.json` |
| The Phone tab's settings and pairings (the private keys are in the keyring) | `~/.local/share/arakun/phone.json` |
| The last copy of your keychain, sealed, for when there is no connection (the keys to it are in the keyring) | `~/.local/share/arakun/keychain.json` |
| Servers the app is paired with or reaches through your account (Computers tab) | `~/.local/share/arakun/servers.json` |
| What each paired server listed last | `~/.local/share/arakun/servers-inbox.json` |
| The automations of each paired server and their runs, as it told them last | `~/.local/share/arakun/servers-automations.json` |
| Copies of the `artifacts/` folders of servers' environments, for the Artifacts tab | `~/.local/share/arakun/server-artifacts/` |
| GitHub tab settings | `~/.local/share/arakun/github.json` |
| Review drafts (GitHub tab) | `~/.local/share/arakun/github/drafts/` |
| The PR agent's cards you saw and dealt with (arakun-pilot) | `~/.local/share/arakun/pilot.json` |
| The merges archived | `~/.local/share/arakun/settled.json` |
| Your answer about crash reports and usage counts (Settings › Privacy) | `~/.local/share/arakun/telemetry.json` |
| What Arakun sent to its PostHog project, newest last (Settings › Privacy) | `~/.local/share/arakun/telemetry-sent.jsonl` |
| Feature use counted on the day, and the features whose first use was sent (Settings › Privacy) | `~/.local/share/arakun/telemetry-counts.json` |
| Held while the update channel switches | `~/.local/share/arakun/update-channel.lock` |
| Every panic, kept on this machine | `~/.local/share/arakun/crash.log` |
| That Arakun is running: one left behind means the last run crashed | `~/.local/share/arakun/running` |

### Shared by every Arakun on this computer

These stay in `~/.local/share/arakun/` whatever `ARAKUN_STATE` says.

| What | Where |
|---|---|
| The random install id for crash reports and usage counts | `~/.local/share/arakun/telemetry-id` |
| Surveys from the last fetch | `~/.local/share/arakun/surveys.json` |
| The surveys you saw | `~/.local/share/arakun/surveys-seen.json` |
| Agent adapters (npm), and each agent's log `<agent>.log` with one older copy `<agent>.old.log` | `~/.local/share/arakun/agents/` |
| The ACP registry from the last fetch, refreshed once a day | `~/.local/share/arakun/agents/registry.json` |
| The packages of agents from the ACP registry, one folder each | `~/.local/share/arakun/agents/registry/` |
| The home folder each agent from the ACP registry runs with, where it keeps its sign-in and settings | `~/.local/share/arakun/agent-homes/` |
| The usage log and its older copy `usage.old.jsonl` (or the file `ARAKUN_USAGE_LOG` names) | `~/.local/share/arakun/usage.jsonl` |
| Claude seats (`arakun seat add`), one empty file per seat; their tokens are in the keyring | `~/.local/share/arakun/seats/` |
| The Claude seats' last limits | `~/.local/share/arakun/claude-seats.json` |
| The settings that hand Claude Code its API key helper | `~/.local/share/arakun/claude-key-helper.json` |
| OpenCode's plan and limits | `~/.local/share/arakun/opencode-plan.json` |
| Devin's plan and limits | `~/.local/share/arakun/devin-plan.json` |
| The proxy the CLIProxyAPI management key is for (Usage tab); the key is in the keyring | `~/.local/share/arakun/cliproxy-management-key` |
| A typed CLIProxyAPI address (Usage tab) | `~/.local/share/arakun/cliproxy-address` |
| The proxy's accounts' last limits (Usage tab) | `~/.local/share/arakun/cliproxy-plan.json` |
| The skills.sh skills installed | `~/.local/share/arakun/skills-installed.json` |
| What the Usage tab turned off (plugins, MCP servers, skills) and how to turn each back on, with the config of a removed server | `~/.local/share/arakun/context-fixes.json` |
| Skills and servers installed from repositories | `~/.local/share/arakun/repo-installs.json` |
| On a server: which paired device copied each MCP sign-in there, so it goes when the device does | `~/.local/share/arakun/sign-ins-copied.json` |
| An index of the secrets in the keyring (hashes of their handles only) | `~/.local/share/arakun/secret-refs.json` |
| Secrets handed to agents as files, removed once unused | `~/.local/share/arakun/secret-files/` |
| Arakun's own secrets, when there is no keyring | `~/.local/share/arakun/secrets.json` |
| While a command of an automation runs: the file its exit code goes to, out of reach of sandboxed agents | `~/.local/share/arakun/exit-codes/` |
| Each sandboxed agent's folder while it runs | `~/.local/share/arakun/sandboxes/` |
| The socket sandboxed agents reach Arakun through | `~/.local/share/arakun/sandbox/control.sock` |
| Linear sign-ins (who signed in; the API keys are in the keyring) | `~/.local/share/arakun/linear/sessions.json` |
| Linear: the switch for starting sessions, its mappings, how many run at once on each machine and whether pull requests are marked as the agent's (no keys) | `~/.local/share/arakun/linear/delegation.json` |
| Linear: the servers that hold Linear settings | `~/.local/share/arakun/linear/servers.json` |
| Linear: the sessions started from Linear (deliveries handled, runs, reports not yet sent) | `~/.local/share/arakun/linear/runs.json` |
| Doop sign-ins (`sessions.json`; their keys and tokens are in the keyring) and canvases added by link (`pins.json`) | `~/.local/share/arakun/doop/` |
| PostHog sign-ins (`sessions.json`; the keys are in the keyring) and links (`links.json`) | `~/.local/share/arakun/posthog/` |
| Caches: Doop renders, PostHog answers, smaller copies of images, favicons, marketplaces, Marketplace items | `~/.local/share/arakun/cache/` |
| `arakun server`: its settings, sign-in, Linear settings and runs, automations and their runs, sessions and socket (or the folder `ARAKUN_SERVER_DIR` names) | `~/.local/share/arakun/server/` |
| Updates: the version waiting | `~/.local/share/arakun/update.json` |
| Held while an update downloads | `~/.local/share/arakun/update.lock` |
| The update being downloaded | `~/.local/share/arakun/update-download/` |
| The login shell's `PATH`, so a start from the Dock finds tools (macOS only) | `~/.local/share/arakun/login-path.txt` |

<!-- paths: end -->

Outside the data folder:

| What | Where |
|---|---|
| The control socket of the running Arakun | `$XDG_RUNTIME_DIR/arakun/control.sock` |
| The browser's runtime (CEF) | `~/.local/share/arakun/cef`, or a `cef` folder next to the binary; one that came with an update is in a folder of its version in there |
| arakun-pilot's address | `~/.config/arakun-pilot/client.json` (see [arakun-pilot](github-pilot.md)) |
| The `arakun server` service | `~/.config/systemd/user/arakun-server.service` on Linux (see [Server](server.md#keep-it-running)) |
| Sandboxed Claude Code's settings (Linux) | `~/.claude/.claude.json` |

Keys and tokens go in the system keyring. Without one, Arakun keeps them in
`secrets.json` in the data folder, which only you can read, and tells you so once.

## Logs

What each agent prints to stderr goes to `<agent>.log` in the `agents` folder, and
what each turn used goes to `usage.jsonl` in the data folder (or the file
`ARAKUN_USAGE_LOG` names). Once a log passes its limit (8 MB for an agent log, 16 MB for
the usage log), it moves to `<agent>.old.log` or `usage.old.jsonl` (`<name>.old.<ext>`
next to an `ARAKUN_USAGE_LOG` file) and a new one starts. Arakun keeps only that one
older copy: each move replaces the previous one.
Only your user can read these logs (0600 on Linux and macOS; on Windows only your
account and `SYSTEM` are allowed, and the same goes for `arakun.log`): an agent
prints whatever it reads, and that can include keys and tokens.

`ARAKUN_ACP_TRACE=1` prints every message between Arakun and its agents to stderr (on
Windows, `arakun.log` when Arakun was not started from a terminal): your prompts, the
agent's replies and what its tools read and run. Arakun takes out the keys and tokens it
recognizes, as it does in crash reports, but the trace can still hold sensitive data, so
treat it like the files the agent worked on before you share it.

`crash.log` in the data folder keeps the latest panics. See [Privacy](privacy.md).

## Environment variables

A variable that turns something on or off takes `1`, `on`, `true` or `yes` for on and
`0`, `off`, `false` or `no` for off, in any case. Any other value is the same as not
setting it. The tables below say `1` and `0` (or `off` where that reads better).
`ARAKUN_NOTIFY`, `ARAKUN_AGENT_HINT`, `ARAKUN_UPDATES`, `ARAKUN_CI`, `ARAKUN_GITHUB`,
`ARAKUN_NOTICES` and `ARAKUN_KEEP_WARM` only turn something off: an on word does
nothing, and Settings or the default decides.
A test fails when the code reads an `ARAKUN_` variable these tables leave out.

### Settings

| Variable | What it does |
|---|---|
| `ARAKUN_STATE` | Another state file. That Arakun keeps its own files, socket and sign-ins next to it. `arakun dev` sets it. |
| `ARAKUN_LANGUAGE` | The interface language when Settings › General › Language is Same as the system: a tag this build ships, such as `en` or `es`. `.cargo/config.toml` sets it to `en` for tests and `cargo run`. |
| `ARAKUN_MEMORY` | `off` keeps memory out of prompts and stops recording sessions in it, whatever Settings › General › Agents › Memory says. `on` keeps it in prompts even with Notes to agents off. |
| `ARAKUN_MEMORY_DIR` | Another folder for memory. Default: `memory` in the data folder. |
| `ARAKUN_USAGE_LOG` | Another file for the usage log. Default: `usage.jsonl` in the data folder. |
| `ARAKUN_SERVER_DIR` | Another folder for `arakun server` (an absolute path), to run a second server. Default: `server` in the data folder. |
| `ARAKUN_SERVER_TERMINAL` | A program `arakun server` starts its terminals through, with the terminal's command as its arguments. A cloud machine sets it to run them as its agents' user. |
| `ARAKUN_AGENT_HOME` | The home folder of the agents' user (an absolute path), when Claude Code and Codex run as another user than `arakun server`. The server looks there for their sign-ins, plugins and skills, and reads or writes the files it may not open itself through `ARAKUN_SERVER_TERMINAL`. A sandboxed agent gets that home's folders, and the files the sandbox keeps read-only there are made as that user. A cloud machine sets it to `/home/agent`. |
| `ARAKUN_SERVER_SANDBOX` | On (`1`, `true`, `on` or `yes`) makes `arakun server` run each folder's agents sandboxed unless the folder's choice says otherwise. A cloud machine sets it. |
| `ARAKUN_SANDBOXES` | The folder each sandboxed agent's folder and `/tmp` go in (an absolute path), when the agents' user can't enter Arakun's own data folder. Default: `sandboxes` in Arakun's data folder. A cloud machine sets it to `/var/lib/arakun-sandboxes`. |
| `ARAKUN_WORKSPACES` | Another folder for the worktrees Arakun and `arakun server` make (an absolute path). Default: `~/arakun-workspaces`. A cloud machine sets it to `/work/arakun-workspaces`, a folder its agents' user can enter. |
| `ARAKUN_TEAMS_URL` | Another Arakun cloud server for the relay and sign-in. Default: `https://app.arakun.ai`. It must be `https://`, except for localhost. |
| `ARAKUN_CANVAS_URL` | Another canvas server for the Canvas tab and `arakun canvas`. Default: `https://canvas.arakun.ai`. |
| `ARAKUN_CANVAS_SESSION_FILE` | A file that holds the Arakun session for the Canvas tab and `arakun canvas`, read instead of the keyring. |
| `ARAKUN_TELEMETRY` | `0` turns crash reports, usage counts and feedback off and skips the question. `1` turns crash reports and usage counts on. `DO_NOT_TRACK=1` wins over it. |
| `ARAKUN_UPDATES` | `0` turns update checks off for one run. Settings › General › Updates says so and doesn't change. |
| `ARAKUN_REDACTED` | `1` turns redacted mode on for one run. |
| `ARAKUN_NOTIFY` | `off` stops Arakun's desktop notifications, whatever Settings › General › Notices says. |
| `ARAKUN_NOTICES` | Linux: the apps whose desktop notifications show on the island, comma-separated. Default: `discord`. `0` turns it off. |
| `ARAKUN_ISLAND_EDGE` | The screen's cutout, when the island reads it wrong: `flat`, `notch:<width>x<height>` or `pill:<width>x<height>+<gap to the top>`, in points. |
| `ARAKUN_GITHUB` | `readonly` reads GitHub but sends nothing and marks nothing read. `off` doesn't read GitHub. `arakun dev` sets `readonly`. |
| `ARAKUN_CI` | `off` stops reading GitHub Actions runs. `arakun dev` sets it. |
| `ARAKUN_PILOT_TOKEN` | The arakun-pilot token for `arakun github pilot connect`, so it stays out of the command line. |
| `ARAKUN_PILOT_ADMIN_TOKEN` | The arakun-pilot admin token, the same way. |

### Agents

| Variable | What it does |
|---|---|
| `ARAKUN_AGENT_HINT` | `off` leaves out the note about the `arakun` command in agents' system prompts, as Settings › General › Agents › Notes to agents does. `arakun server` sets `off` for itself. |
| `ARAKUN_CLAUDE_ACP` | A command that starts another Claude Code adapter instead of the one installed with npm. |
| `ARAKUN_CODEX_ACP` | A command that starts another Codex adapter instead of the one installed with npm. |
| `ARAKUN_DROID_BIN` | Another `droid` binary. |
| `ARAKUN_DROID_ACP` | `1` runs Droid over ACP instead of its own protocol. |
| `ARAKUN_DROID` | With `ARAKUN_DROID_ACP`, a command that starts Droid instead. |
| `ARAKUN_OPENCODE_BIN` | Another `opencode` binary. |
| `ARAKUN_OPENCODE_ACP` | A command that starts OpenCode instead. |
| `ARAKUN_OPENCODE_ALL_MODELS` | `1` lists every OpenCode provider and model, not only the pinned few. |
| `ARAKUN_OPENCODE_AUTH` | OpenCode's credentials file (an absolute path), when it is not in the usual place. |
| `ARAKUN_DEVIN_BIN` | Another `devin` binary. |
| `ARAKUN_DEVIN_ACP` | A command that starts Devin instead of `devin acp`. |
| `ARAKUN_GROK_BIN` | Another `grok` binary. |
| `ARAKUN_GROK_ACP` | A command that starts Grok Build instead of `grok agent stdio`. |
| `ARAKUN_AGY_BIN` | Another `agy` binary (Antigravity). |
| `ARAKUN_ANTIGRAVITY_ACP` | A command that starts Antigravity instead of `agy acp`. |
| `ARAKUN_ANTHROPIC_KEY` | An Anthropic API key for Claude models in Arakun's own agent loop. Default: the key in `~/.config/arakun/anthropic-key`. |
| `ARAKUN_ANTHROPIC_URL` | Another Anthropic API address, such as a proxy that holds the key. |
| `ARAKUN_WORKERS_AI_RPM` | Requests per minute the Workers AI agent may make. Default: 20. |
| `ARAKUN_KEEP_WARM` | `0` stops idle Claude sessions in Arakun's own agent loop from keeping the prompt cache warm. |
| `ARAKUN_BWRAP` | The `bwrap` the sandbox uses. Default: `bwrap` on the `PATH`, then `/usr/bin/bwrap`. |

Other variables agents use: `CLAUDE_CODE_EXECUTABLE` picks the Claude Code binary the
adapter runs, and `CLOUDFLARE_API_TOKEN` with `CLOUDFLARE_ACCOUNT_ID` sign in Workers AI.

### Browser tabs

These need the default `browser` cargo feature.

| Variable | What it does |
|---|---|
| `ARAKUN_CDP_PORT` | Opens Chromium's remote debugging port on 127.0.0.1, for tools such as Playwright. Off by default. See [Browser tabs](browser.md) before you use it. |
| `ARAKUN_CEF_DIR` | The folder of the browser's runtime. |
| `ARAKUN_BROWSER_PROFILE` | Another folder for the browser profile. |
| `ARAKUN_BROWSER_FPS` | Frames per second for pages, 1 to 360. Default: the display's refresh rate. |
| `ARAKUN_BROWSER_GPU` | Linux: `1` hands page frames over on the GPU (DMA-BUF). |
| `ARAKUN_BROWSER_IDLE_MS` | How often a visible page is polled, in milliseconds. Default: 33. |
| `ARAKUN_BROWSER_DEBUG` | `1` logs CEF's message pump to stderr. |

### Install scripts

| Variable | What it does |
|---|---|
| `ARAKUN_VERSION` | The release to install, like `--version v0.2.1`. `nightly` is the same as `--nightly`. |

### For finding problems

| Variable | What it does |
|---|---|
| `ARAKUN_ACP_TRACE` | `1` prints every message between Arakun and its agents to stderr (see [Logs](#logs)). |
| `ARAKUN_TIMING` | `1` prints startup and browser timings to stderr. |
| `ARAKUN_CANVAS_TRACE` | `1` prints every Canvas scroll event and the zoom it made to stderr. |
| `ARAKUN_CRASH_MARKER` | `1` lets a debug build leave the crash marker, to try the crash notice. |
| `ARAKUN_SURVEY_NOW` | Debug builds: `1` shows the survey card at once. |
| `ARAKUN_ISLAND_SOCKET` | Another island socket, for a test island. |
| `ARAKUN_ISLAND_PASSTHROUGH` | `1` lets clicks pass through a test island. |
| `ARAKUN_ISLAND_SHOW` | Set by Arakun on the island it starts: `always`, `attention` or `off`, from Settings › General › Dynamic Island, so a hiding island opens tucked away. |
| `ARAKUN_DEMO_EVENTS` | `1` prints browser events in the `browser_demo` example. |
| `ARAKUN_TERM_CMD` | The command the `terminal_demo` example runs instead of the shell. |
| `ARAKUN_TERM_DOCK` | `1` shows the `terminal_demo` example as a dock. |

### Set when Arakun is built

| Variable | What it does |
|---|---|
| `ARAKUN_VERSION` | The version Arakun says it is. Default: the crate's version. Nightly builds set it. |
| `ARAKUN_RELEASE_BUILD` | `1` marks a release build, the only kind that updates itself. The release workflow sets it. |
| `ARAKUN_POSTHOG_KEY` | The PostHog project key. Empty sends nothing at all. |
| `ARAKUN_POSTHOG_HOST` | The PostHog host. Default: `https://us.i.posthog.com`. |
| `ARAKUN_SURVEY_USER`, `ARAKUN_SURVEY_ERROR`, `ARAKUN_SURVEY_AGENT` | The PostHog surveys for feedback from a person, after an error, and from an agent. |

### Set by Arakun

Arakun sets these for what it starts. You don't set them yourself.

| Variable | What it is |
|---|---|
| `ARAKUN_BOT` | The bot a session belongs to, so `arakun bot` there works on that bot and counts its changes as the bot's (builds with the `bots` feature). |
| `ARAKUN_BOT_SERVICES` | Set for Arakun's MCP server in a bot's session: it offers the services the bot is connected to as well, or nothing else when it is `only` (builds with the `bots` feature). |
| `ARAKUN_HELD_BOT` | The bot whose choice of what it may do alone holds this process: set in a bot's sessions and in those they start (builds with the `bots` feature). |
| `ARAKUN_SOCKET` | The control socket, for `arakun` in terminals and agents. |
| `ARAKUN_AGENT` | The agent a process belongs to, so `arakun feedback` can name it. |
| `ARAKUN_SESSION` | The session an agent runs in, so a session it starts with `arakun agent start` or `new` remembers it as its opener. |
| `ARAKUN_EVENT` | For a command an automation runs: what started the run, such as `opened`, `checks-fail` or `branch-moves`. Not set when its trigger is By hand or a schedule. |
| `ARAKUN_PR_NUMBER`, `ARAKUN_PR_BRANCH` | For a command an automation runs: the pull request the run is about, and its branch. |
| `ARAKUN_SHA` | For a command an automation runs: the commit the run is about. |
| `ARAKUN_RUN_URL` | For a command an automation runs: the address of the failed workflow run on GitHub. |
| `ARAKUN_KEYCHAIN` | In a cloud environment, the secrets of your keychain that agents have there, as JSON: each one's name, variable and hosts, never a value. |
| `ARAKUN_SANDBOX` | `1` inside an agent's sandbox. |
| `ARAKUN_CALLER` | Tells Arakun which session a sandboxed agent's `arakun agent` comes from. A new one each time the agent starts. |
| `ARAKUN_SECRET_TOKEN` | Tells Arakun's MCP server which session a secret request comes from. |
| `ARAKUN_SERVER_SOCKET` | The socket of the `arakun server` that started Arakun's MCP server. |
| `ARAKUN_SYSTEM_APPEND` | A file whose text goes at the end of a headless agent's system prompt (`--append-system-prompt`). |
| `ARAKUN_DEV` | The window size of the test Arakun `arakun dev` starts. It also turns off notifications and update checks there. |
| `ARAKUN_DEV_HIDDEN` | `1` keeps that test Arakun out of sight on macOS. `arakun dev start` sets it, unless you pass `--window`. |
| `ARAKUN_TOAST_TITLE`, `ARAKUN_TOAST_BODY`, `ARAKUN_SOUND`, `ARAKUN_IMAGE` | Hand a notification, a sound or an image to the system's own tools on Windows and macOS. |
| `ARAKUN_KNOBS`, `ARAKUN_WEB_URL`, `ARAKUN_WEB_BLOCK`, `ARAKUN_WORKERS_AI_URL`, `ARAKUN_WORKERS_AI_KEY`, `ARAKUN_LAB_ALLOW_ALL`, `ARAKUN_CLEF_URL` | Set by the team's agent test bench to tune and watch Arakun's own agent loop. |

### Tests

| Variable | What it does |
|---|---|
| `ARAKUN_CLAUDE_STATE` | A file read instead of `~/.claude.json` for the services a bot can copy, in a development build. |
| `ARAKUN_BLESS` | `1` makes tests write the generated tables in the docs (files, shortcuts, commands, `--json` fields) and the accessibility baseline instead of failing. |
| `ARAKUN_LINEAR_FIXTURE`, `ARAKUN_POSTHOG_FIXTURE`, `ARAKUN_DOOP_FIXTURE` | A JSON file of made-up answers for that tab, read only by a test Arakun. |
| `ARAKUN_USAGE_FIXTURE` | A JSON file that stands in for Factory's usage API. |
| `ARAKUN_PILOT_BOARD` | A board file to read instead of the arakun-pilot Worker. |
| `ARAKUN_TEAMS_FIXTURE` | A stand-in Teams account, to see the Teams views offline. |
| `ARAKUN_TEAMS_FIXTURE_SIGN_IN` | With the fixture, starts signed out and plays the sign-in to `ok`, `expired` or `denied`. |
| `ARAKUN_KEYCHAIN_FIXTURE` | With `ARAKUN_TEAMS_FIXTURE`, how the made-up keychain starts: `open` (the default), `none`, `new` (another device has one), `offline`, or `ask` (its cloud environments were not made on this computer). |
| `ARAKUN_TEAMS_E2E` | The account and sessions for the Teams end-to-end test. |
| `ARAKUN_CANVAS_E2E` | The canvas the `arakun canvas` end-to-end test uses against the real canvas server. |
| `ARAKUN_CANVAS_TAB_E2E` | `1` runs the Canvas tab's end-to-end test against the real canvas server. |
| `ARAKUN_ISLAND_TEST_CHILD` | Marks a test's child process, which gets its own data folder. |
| `ARAKUN_EQ_OUT` | Where an ignored agent-loop test writes its request, for the bench. |
