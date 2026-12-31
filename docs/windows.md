# Windows

Arakun builds for Windows 10/11 (x86_64, MSVC toolchain). Linux is still the main
platform and the only one used daily; this guide says what has been verified and what has
not.

**What was verified (from Linux):** `cargo check` and `cargo clippy --all-targets` for
`x86_64-pc-windows-gnu` with no errors, and the unit tests running as Windows `.exe` files
under Wine: 170 of 176 pass, two are ignored just as on Linux, and the other four need
`git`, which the Wine prefix did not have. The window could not be opened under Wine (gpui
uses DirectManipulation, which Wine does not implement), so **the interface has not been
tested on real Windows** beyond the check below. If something fails, the sections below
help diagnose it.

**What was verified on real Windows:** the GitHub tab, once, on Windows 11 with a release
build without the `browser` feature and `ARAKUN_GITHUB=readonly`. The queue, a pull
request's timeline, files, checks and commits, moving with J/K, and an approve refused as
read-only all worked, with no console windows. Real writes (comment, approve, merge,
close) and error states (no `gh`, signed out) were not tested, and neither were the rest
of `Ctrl+K`, the palettes and the notices.

Browser tabs were verified once on Windows 11 with a release build with the `browser`
feature: `arakun browse` opened a page, and `arakun page text` and `arakun page
screenshot` read and showed it. Typing, clicking, downloads and DevTools were not tested.

Release builds for Windows (from GitHub Releases) include the browser: `arakun.exe`,
`arakun-helper.exe`, `arakun.pdb` (function names for crash reports) and the CEF
runtime next to them. An update with a newer CEF puts it, with its `arakun-helper.exe`, in
`cef\<version>\` there. They link the C runtime in, so a new Windows needs no Visual C++
Redistributable. Links you click open in a browser
tab; Settings › General › Open links in Arakun sends them to your own browser instead.
To install the latest release, run this in PowerShell; it puts them in
`%LOCALAPPDATA%\Programs\Arakun` and adds that folder to your user `PATH`:

```powershell
irm https://arakun.ai/install.ps1 | iex
```

Windows has no built-in way to check the signature of the release's `SHA256SUMS`, so
the script checks it only when [minisign](https://jedisct1.github.io/minisign/) is on
your `PATH`. Without it, it checks only the checksum and says so. Arakun's own updater
always checks the signature.

## Requirements

- **Rust via rustup**, with the `x86_64-pc-windows-msvc` host. rustup installs the version
  in `rust-toolchain.toml` on the first `cargo` command in the checkout.
- **Visual Studio Build Tools 2022** with the *Desktop development with C++* workload
  (the MSVC compiler and a Windows SDK). `--release` needs `fxc.exe` from the Windows
  SDK: gpui compiles its HLSL shaders with it. If it is not found automatically, point
  `GPUI_FXC_PATH` at `C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64\fxc.exe`.
- **Git for Windows**: the Changes panel, worktrees and the CI graph use `git`.
- For the agents: **Node.js** (with `npm`) for the Claude Code and Codex adapters, Factory's
  `droid` CLI for Droid, the Devin CLI for Devin, the Grok Build CLI (`grok`, found in
  `~\.grok\bin` too) for Grok Build, and the Antigravity CLI (`agy`, found in
  `%LOCALAPPDATA%\agy\bin` too) for Antigravity. `gh` if you want the CI panel.
- For browser tabs: **CMake** and **Ninja**. They come with the *C++ CMake tools for
  Windows* component of Visual Studio Build Tools (selected by default in *Desktop
  development with C++*) and are on the `PATH` of the Developer PowerShell.

`tools\setup-dev.ps1` installs Git, the Build Tools and Rust with winget and rustup. Add
`-Relay` for Node, `-Browser` to check for CMake and Ninja, and `-CiTools` for
cargo-deny and zizmor. It cannot add a workload
to a Visual Studio you already have; it tells you what to add in the Visual Studio
Installer instead. It has not been run on real Windows yet; please report what fails.

```powershell
powershell -ExecutionPolicy Bypass -File tools\setup-dev.ps1          # -Check only reports
```

There is no need to install CEF by hand: the first build downloads the CEF 156.0.15
distribution for Windows (a few hundred MB) into `.cef-sdk\` and copies its runtime
(`libcef.dll`, the `.pak` files, `locales\`...) next to `arakun.exe` in
`target\<profile>\`. gpui renders with Direct3D 11. If that download fails with "the
response body is larger than request limit", fetch the archive with
`python tools\fetch-cef.py <archive> <sha1> <folder>` (the names and checksums are in
`.github\workflows\release.yml`) and set `CEF_PATH` to that folder.

## MSVC environment

rustc and the `cc` crate find the Build Tools by themselves, so a build without the
browser works from any terminal, Git Bash included, with no `vcvars64.bat`. The browser
build also needs CMake and Ninja on the `PATH`: use the **Developer PowerShell for VS
2022**, or run `vcvars64.bat` first.

## From Git Bash

- **`cargo` not found:** rustup puts `%USERPROFILE%\.cargo\bin` on your user `PATH`, which
  a terminal (or an Arakun) started before the install does not see. Open a new one, or
  add `export PATH="$HOME/.cargo/bin:$PATH"` to `~/.bashrc`.
- **`.bat` scripts:** run them as `./script.bat`. Git Bash turns the `/c` of
  `cmd /c script.bat` into a path, so cmd starts empty, runs nothing and exits 0; write
  `cmd //c '.\script.bat'` instead (without the `.\` cmd does not look in the current
  folder). A pipe (`./script.bat | tail`) gives the exit code of `tail`: read
  `${PIPESTATUS[0]}`.
- **Line endings:** with Git's default `core.autocrlf=true`, files are checked out with
  CRLF. A script that edits them and looks for `\n` finds nothing: read them in text
  mode, or use an editor.

## Build and run

```powershell
cargo build --release        # the first build takes several minutes
target\release\arakun.exe
```

Without the browser (no CMake, Ninja or CEF download needed):

```powershell
cargo build --release --no-default-features --features shipped
```

A debug `cargo build` does not need `fxc.exe` (gpui compiles the shaders at run time).

The linker may print messages in the system language (for example `Creating library ...`
in a localized form); Rust shows them as a `linker_messages` warning and they are harmless.

### The console

`arakun.exe` is a console application. If you open it with a double click (or from a
shortcut), Windows creates a console for it; Arakun detaches from it on startup and sends
its output to `%LOCALAPPDATA%\arakun\arakun.log`, so you see the console for an instant
and then only the window. If you start it from a terminal, the output stays in that
terminal. Only your account may open `arakun.log` and the agent logs, since they can
hold what an agent read, `ARAKUN_ACP_TRACE` included.

The browser's child processes (GPU, renderers, utilities) are started through
`arakun-helper.exe`, which is built next to `arakun.exe` when the `browser` feature is on
and is a windowed application, so they open no consoles. If it is missing, CEF starts
`arakun.exe` again and every process flashes a console. Ship both when distributing a
build with the browser.

## The server

`arakun server` (and `arakun-server`) run on Windows, but `service install`, `status`,
`logs` and `uninstall` do not: they print an error and exit. To keep the server running,
start `arakun-server serve --service` from Task Scheduler, with the trigger "At log on".
With `--service` a server that is not signed in yet stays up and waits for
`arakun-server login`; without it, started in a console, it says so and exits.

## Where things are stored

Arakun keeps its files in `%LOCALAPPDATA%\arakun\`. The tables below are
written from `core/src/paths.rs`, and a test fails when they differ from it.

<!-- paths: generated from core/src/paths.rs -->

### This Arakun's own

With `ARAKUN_STATE` set, these are in the folder of that file instead.

| What | Where |
|---|---|
| Sessions and their transcripts | `%LOCALAPPDATA%\arakun\sessions\` |
| Sessions written out as Markdown for another agent to read | `%LOCALAPPDATA%\arakun\linked\` |
| Images pasted into the composer, sent from the phone, or returned by a tool | `%LOCALAPPDATA%\arakun\pastes\` |
| Images picked as project icons | `%LOCALAPPDATA%\arakun\project-icons\` |
| Sessions that run without a window | `%LOCALAPPDATA%\arakun\headless\` |
| The Chats space: the folder its sessions work in, and what they write there | `%LOCALAPPDATA%\arakun\chats\` |
| Memory (or the folder `ARAKUN_MEMORY_DIR` names) | `%LOCALAPPDATA%\arakun\memory\` |
| Bots (experimental): each bot's settings, `SOUL.md`, `MEMORY.md`, skills, items and automations, with their images, groups, folders and your templates | `%LOCALAPPDATA%\arakun\bots\` |
| Your settings from Settings › General, Privacy and Branches, and each agent's default model | `%LOCALAPPDATA%\arakun\settings.json` |
| The sidebar's layout | `%LOCALAPPDATA%\arakun\sidebar.json` |
| The optional tabs turned on in Settings › Tabs | `%LOCALAPPDATA%\arakun\extensions.json` |
| Which of the GitHub, Linear and Artifacts tabs you had on, until the notice that says where they went is closed | `%LOCALAPPDATA%\arakun\retired-tabs.json` |
| Prompts sent from the composer, for ↑ and ↓ | `%LOCALAPPDATA%\arakun\history.json` |
| Saved prompts | `%LOCALAPPDATA%\arakun\prompts.json` |
| Notice history | `%LOCALAPPDATA%\arakun\notices.json` |
| Saved palettes | `%LOCALAPPDATA%\arakun\palettes.json` |
| Community widgets: each version's files under `<author>/<name>/<version>`, and `widgets.toml` with where each shows and what you allowed it (its tokens are in the keyring) | `%LOCALAPPDATA%\arakun\widgets\` |
| Automations: their triggers, steps and where they run | `%LOCALAPPDATA%\arakun\automations.json` |
| Each automation's last runs, and the runs that wait in line | `%LOCALAPPDATA%\arakun\automation-runs.json` |
| The automations made in the palette up to 0.51. The first start after it moves them to `automations.json` | `%LOCALAPPDATA%\arakun\rules.json` |
| Pins: rows of the palette (`Alt+P`), and links, commands and files from Arrange sidebar | `%LOCALAPPDATA%\arakun\pins.json` |
| Profiles: the groups of projects of the sidebar's Profiles layout | `%LOCALAPPDATA%\arakun\profiles.json` |
| Your to-dos, added from the palette | `%LOCALAPPDATA%\arakun\todos.json` |
| The tasks checked off in plans an agent drew in a session | `%LOCALAPPDATA%\arakun\plans.json` |
| What the palette ranks first | `%LOCALAPPDATA%\arakun\palette-frecency.json` |
| Voice settings | `%LOCALAPPDATA%\arakun\voice.json` |
| The Phone tab's settings and pairings (the private keys are in the keyring) | `%LOCALAPPDATA%\arakun\phone.json` |
| The last copy of your keychain, sealed, for when there is no connection (the keys to it are in the keyring) | `%LOCALAPPDATA%\arakun\keychain.json` |
| Servers the app is paired with or reaches through your account (Computers tab) | `%LOCALAPPDATA%\arakun\servers.json` |
| What each paired server listed last | `%LOCALAPPDATA%\arakun\servers-inbox.json` |
| The automations of each paired server and their runs, as it told them last | `%LOCALAPPDATA%\arakun\servers-automations.json` |
| Copies of the `artifacts/` folders of servers' environments, for the Artifacts tab | `%LOCALAPPDATA%\arakun\server-artifacts\` |
| GitHub tab settings | `%LOCALAPPDATA%\arakun\github.json` |
| Review drafts (GitHub tab) | `%LOCALAPPDATA%\arakun\github\drafts\` |
| The PR agent's cards you saw and dealt with (arakun-pilot) | `%LOCALAPPDATA%\arakun\pilot.json` |
| The merges archived | `%LOCALAPPDATA%\arakun\settled.json` |
| Your answer about crash reports and usage counts (Settings › Privacy) | `%LOCALAPPDATA%\arakun\telemetry.json` |
| What Arakun sent to its PostHog project, newest last (Settings › Privacy) | `%LOCALAPPDATA%\arakun\telemetry-sent.jsonl` |
| Feature use counted on the day, and the features whose first use was sent (Settings › Privacy) | `%LOCALAPPDATA%\arakun\telemetry-counts.json` |
| Held while the update channel switches | `%LOCALAPPDATA%\arakun\update-channel.lock` |
| Every panic, kept on this machine | `%LOCALAPPDATA%\arakun\crash.log` |
| That Arakun is running: one left behind means the last run crashed | `%LOCALAPPDATA%\arakun\running` |

### Shared by every Arakun on this computer

These stay in `%LOCALAPPDATA%\arakun\` whatever `ARAKUN_STATE` says.

| What | Where |
|---|---|
| The random install id for crash reports and usage counts | `%LOCALAPPDATA%\arakun\telemetry-id` |
| Surveys from the last fetch | `%LOCALAPPDATA%\arakun\surveys.json` |
| The surveys you saw | `%LOCALAPPDATA%\arakun\surveys-seen.json` |
| Agent adapters (npm), and each agent's log `<agent>.log` with one older copy `<agent>.old.log` | `%LOCALAPPDATA%\arakun\agents\` |
| The ACP registry from the last fetch, refreshed once a day | `%LOCALAPPDATA%\arakun\agents\registry.json` |
| The packages of agents from the ACP registry, one folder each | `%LOCALAPPDATA%\arakun\agents\registry\` |
| The home folder each agent from the ACP registry runs with, where it keeps its sign-in and settings | `%LOCALAPPDATA%\arakun\agent-homes\` |
| The usage log and its older copy `usage.old.jsonl` (or the file `ARAKUN_USAGE_LOG` names) | `%LOCALAPPDATA%\arakun\usage.jsonl` |
| Claude seats (`arakun seat add`), one empty file per seat; their tokens are in the keyring | `%LOCALAPPDATA%\arakun\seats\` |
| The Claude seats' last limits | `%LOCALAPPDATA%\arakun\claude-seats.json` |
| The settings that hand Claude Code its API key helper | `%LOCALAPPDATA%\arakun\claude-key-helper.json` |
| OpenCode's plan and limits | `%LOCALAPPDATA%\arakun\opencode-plan.json` |
| Devin's plan and limits | `%LOCALAPPDATA%\arakun\devin-plan.json` |
| The proxy the CLIProxyAPI management key is for (Usage tab); the key is in the keyring | `%LOCALAPPDATA%\arakun\cliproxy-management-key` |
| A typed CLIProxyAPI address (Usage tab) | `%LOCALAPPDATA%\arakun\cliproxy-address` |
| The proxy's accounts' last limits (Usage tab) | `%LOCALAPPDATA%\arakun\cliproxy-plan.json` |
| The skills.sh skills installed | `%LOCALAPPDATA%\arakun\skills-installed.json` |
| What the Usage tab turned off (plugins, MCP servers, skills) and how to turn each back on, with the config of a removed server | `%LOCALAPPDATA%\arakun\context-fixes.json` |
| Skills and servers installed from repositories | `%LOCALAPPDATA%\arakun\repo-installs.json` |
| On a server: which paired device copied each MCP sign-in there, so it goes when the device does | `%LOCALAPPDATA%\arakun\sign-ins-copied.json` |
| An index of the secrets in the keyring (hashes of their handles only) | `%LOCALAPPDATA%\arakun\secret-refs.json` |
| Secrets handed to agents as files, removed once unused | `%LOCALAPPDATA%\arakun\secret-files\` |
| Arakun's own secrets, when there is no keyring | `%LOCALAPPDATA%\arakun\secrets.json` |
| While a command of an automation runs: the file its exit code goes to, out of reach of sandboxed agents | `%LOCALAPPDATA%\arakun\exit-codes\` |
| Each sandboxed agent's folder while it runs | `%LOCALAPPDATA%\arakun\sandboxes\` |
| The socket sandboxed agents reach Arakun through | `%LOCALAPPDATA%\arakun\sandbox\control.sock` |
| Linear sign-ins (who signed in; the API keys are in the keyring) | `%LOCALAPPDATA%\arakun\linear\sessions.json` |
| Linear: the switch for starting sessions, its mappings, how many run at once on each machine and whether pull requests are marked as the agent's (no keys) | `%LOCALAPPDATA%\arakun\linear\delegation.json` |
| Linear: the servers that hold Linear settings | `%LOCALAPPDATA%\arakun\linear\servers.json` |
| Linear: the sessions started from Linear (deliveries handled, runs, reports not yet sent) | `%LOCALAPPDATA%\arakun\linear\runs.json` |
| Doop sign-ins (`sessions.json`; their keys and tokens are in the keyring) and canvases added by link (`pins.json`) | `%LOCALAPPDATA%\arakun\doop\` |
| PostHog sign-ins (`sessions.json`; the keys are in the keyring) and links (`links.json`) | `%LOCALAPPDATA%\arakun\posthog\` |
| Caches: Doop renders, PostHog answers, smaller copies of images, favicons, marketplaces, Marketplace items | `%LOCALAPPDATA%\arakun\cache\` |
| `arakun server`: its settings, sign-in, Linear settings and runs, automations and their runs, sessions and socket (or the folder `ARAKUN_SERVER_DIR` names) | `%LOCALAPPDATA%\arakun\server\` |
| Updates: the version waiting | `%LOCALAPPDATA%\arakun\update.json` |
| Held while an update downloads | `%LOCALAPPDATA%\arakun\update.lock` |
| The update being downloaded | `%LOCALAPPDATA%\arakun\update-download\` |
| Log, when started without a terminal | `%LOCALAPPDATA%\arakun\arakun.log` |

<!-- paths: end -->

Outside those folders, or named after the state file:

| What | Where |
|---|---|
| State | `%LOCALAPPDATA%\arakun\state.json`, or the file `ARAKUN_STATE` names |
| That the first-launch setup was done | `state.onboarding.json`, next to the state file |
| Sessions the daily clean-up has seen listed | `state.json.seen`, next to the state file |
| Lock held by the running Arakun (a second `arakun` hands off to it and exits) | `state.json.lock`, next to the state file |
| Control socket | `%LOCALAPPDATA%\arakun\control.sock`, next to the state file |
| `arakun.exe` for the command line | `%LOCALAPPDATA%\arakun\bin\arakun.exe`; with `ARAKUN_STATE` set, `bin\arakun.exe` in a folder next to that state file (`dev.runtime` for `dev.json`) |
| A downloaded update, until Arakun quits | `.arakun.exe.update` and `.arakun.exe.update.pdb` next to `arakun.exe` |
| The browser's runtime (CEF) that came with an update | `cef\<version>\` next to `arakun.exe` |
| arakun-pilot's Worker address | By default `%USERPROFILE%\.config\arakun-pilot\client.json` (`%XDG_CONFIG_HOME%\arakun-pilot\client.json` when set to an absolute path); with `ARAKUN_STATE` set, `arakun-pilot\client.json` in the folder of that state file |
| Teams keys and trusted devices, sealed | `%LOCALAPPDATA%\arakun\teams-<account>-<scope>.keys`, or next to the `ARAKUN_STATE` file. The old `teams.keys` and credential are preserved when a verified device migrates. |
| The token each server paired by link gave (Computers tab) | Credential Manager, as `arakun:server-token:<id>`; with `ARAKUN_STATE` set, `@<that file>` is added to the name |
| arakun-pilot's tokens | Credential Manager, as `arakun:arakun-pilot-token` and `arakun:arakun-pilot-admin-token`; with `ARAKUN_STATE` set, `@<the folder of that state file>` is added to each name |
| Factory sessions | Credential Manager, as `arakun:<account>` |
| Account session (the Profile dialog, the Phone tab's relay, the Computers tab) | Credential Manager, as `arakun:teams-session` |
| Teams device keys (Teams tab) | Credential Manager, as `arakun:teams-device-<account>-<scope>`; scope identifies the server and profile |
| CLIProxyAPI management key (Usage tab) | Credential Manager, as `arakun:cliproxy-management-key` |
| Claude seats' tokens (`arakun seat add`) | Credential Manager, as `arakun:seat:<name>` |

On Linux those sessions live in the keyring (the Secret Service); on Windows, in the Credential
Manager (Windows Credentials, Generic Credentials).

## Differences from Linux

- **Terminals:** ConPTY. The shell is `pwsh` (PowerShell 7) if it is on the `PATH`,
  otherwise Windows PowerShell.
- **Environment scripts and shell Automations** run in PowerShell (`-Command`), not in
  `sh`. A setup script written for `sh` has to be rewritten, or called with
  `bash -lc '...'` if you have Git Bash.
- **Project checks** run with `cmd.exe /C`, so `cargo test` or
  `npm run typecheck && npm test` work the same; anything that is `sh` syntax does not.
- **`arakun run` and project scripts** open their terminal in PowerShell, at
  *BelowNormal* priority, and print `[exit N]` when done, as on Linux.
- **Time limits on `git` and `gh`:** the same as on Linux. Calls that only read the
  repository may run for 60 s, calls to a remote for 2 min, and work you start that runs
  hooks (commit, push, pull, merge, clone, adding a worktree) for 30 min. On Linux and
  macOS a call past its limit gets 2 s to clean up before it is killed. Windows has no
  such request, so there it is killed at once, and git may leave a lock file behind.
- **Title bar:** Windows handles dragging and the minimize, maximize and close buttons as
  native system areas, not through Arakun's mouse events. The buttons look different too:
  on Windows each is 40 px wide, as tall as the title bar and square, after a thin line
  that separates them from the bar; on Linux and macOS they are 28 px squares with
  rounded corners (8 px at the default roundness). This comes from the code
  (`src/shell/titlebar.rs`) and has not been checked on real Windows.
- **Private files:** Arakun writes the files that hold chat text, sign-ins or keys
  owner-only: the sessions and their transcripts, `linked\`, `headless\`, `pastes\`,
  memory, the prompt history, saved prompts and the state, `notices.json` (it can hold
  agent replies), `phone.json`, `servers.json`, the `sessions.json` files in `linear\`,
  `doop\` and `posthog\`, the Claude seats' files in `seats\`, the CLIProxyAPI files
  (`cliproxy-management-key`, `cliproxy-plan.json`) and the agents' logs in `agents\`.
  On Linux and macOS such a file is mode 0600, and a folder Arakun creates for it is
  0700. On Windows the file, and a folder Arakun creates for it, get an access list
  with full access for your account and `SYSTEM` only, and inherit nothing from the
  folder above. The file has it from the moment it is created. A folder that was
  already there, such as `%LOCALAPPDATA%\arakun\` itself from an older version, keeps
  the rules it had, as on Linux. A seat's token is in the Credential Manager, not in
  `seats\`.
  `github.json`, `github\drafts\` and `palettes.json` are not written owner-only on any
  platform. By default `%LOCALAPPDATA%` is in your profile, and only your account,
  `SYSTEM` and the Administrators can read it. To check who can read the folder and the
  files in it, or to take away the access it inherits and give full access to your
  account and `SYSTEM`, run in PowerShell:

  ```powershell
  icacls "$env:LOCALAPPDATA\arakun" /T
  icacls "$env:LOCALAPPDATA\arakun" /inheritance:r /grant:r "${env:USERNAME}:(OI)(CI)F" "SYSTEM:(OI)(CI)F"
  ```

  The second command does not make the folder private by itself. `/inheritance:r`
  removes only inherited entries, and `/grant:r` changes only the accounts it names, so
  an entry set directly on the folder or a file for any other account (Administrators
  included) stays. Run the first command again: if it lists an account you don't want,
  remove what it grants with `icacls "<path>" /remove:g "<account>"`, on the folder and
  on each subfolder (such as `github\drafts`) and file that lists it. `/remove:g` keeps
  a `(DENY)` entry; a plain `/remove` would drop it too, and the account could then read
  through a group it is in. A subfolder or file that shows no `(I)` entry for your
  account does not inherit from the folder, so the second command gave you nothing
  there: before you take a group such as `Users` off it, give your account access, or
  you lose it too. On a subfolder use
  `icacls "<path>" /grant "${env:USERNAME}:(OI)(CI)F"`, so the files in it inherit it;
  on a file, `icacls "<path>" /grant "${env:USERNAME}:F"`. When only inherited
  entries gave it, the second command also drops the Administrators' access, which some
  backup tools need.
- **Command line (`arakun browse`, `arakun run`, ...):** the same as on Linux. Arakun's
  terminals and agents have `%LOCALAPPDATA%\arakun\bin` on their `PATH`, with a hard link
  to `arakun.exe` (or a copy if the disk does not support hard links). The socket is
  AF_UNIX, which Windows 10 1803+ supports.
- **Agents:** they run inside a Job Object, so closing a session (or Arakun) kills the
  agent's whole process tree, like the process group on Linux. Arakun looks for `droid`,
  `claude` and `npm` on the `PATH`, in `~\.local\bin`, `~\bin` and `%APPDATA%\npm`, with
  the extensions in `%PATHEXT%`.
- **Branch naming:** each naming run works in a new folder in the temporary folder
  (`%TMP%`, else `%TEMP%`). On Linux and macOS Arakun makes that folder owner-only (mode
  0700). On Windows it only keeps the access rules of the temporary folder: by default
  that is in your profile and private to you, but a `TMP` or `TEMP` set to a shared
  folder may let other users open it.
- **Notifications:** Windows toasts through PowerShell; they appear under the name
  "Windows PowerShell".
- **Opening external files and links:** with the Windows default program.
- **Updates:** a release build downloads a new release as `.arakun.exe.update` next to
  `arakun.exe`. Windows does not let a running `.exe` be replaced, so when Arakun quits
  it renames `arakun.exe` to `.arakun.exe.old` and puts the new one in its place. Then
  it restarts the Dynamic Island with the new version. A later start deletes the old
  file once nothing runs it; an old file still in use is moved aside, with a number
  after its name, and deleted the same way. The release's `arakun.pdb` waits as
  `.arakun.exe.update.pdb` and replaces `arakun.pdb` right after the new `.exe` is in
  place. If that move fails, the update still goes through, and crash reports lack
  function names until the next one. A release without a `.pdb` updates the same way.
  Settings has no **Restart now** button on Windows: quit Arakun and open it again. The
  dialog the `update-policy` feature flag opens (see [Updates](updates-and-verification.md#updates)) says
  **Quit and update** instead of **Restart now**: it quits Arakun, which installs the
  release, and you open it again. A forced one can't be closed: it offers that, **Quit
  Arakun**, and **Try again** after a failed download. Not tested on real Windows yet.
- **Dynamic Island:** an always-on-top window at the top center of the main display's
  work area, where Linux uses a layer-shell surface. Clicks around its shape reach the
  windows below, and clicking it never takes the focus from the window you type in.
  Drag it along the top or the bottom edge of any screen and it stays there; near
  the middle it snaps to it. At the bottom it sits over the taskbar and opens upwards. **Back to the top center**, in its menu and in Settings ›
  General, undoes that. While an app is full screen on its screen the island hides,
  and shows what came up meanwhile after (**Hide the island in full screen** turns
  that off). With **Shrink the island over maximized windows** on, it is a thin line
  there, in the color of what is most urgent, until the pointer rests on it.
  Sessions that finish almost together share one card, with a row to open each; what
  needs you comes before them, on its own card. With sessions of more than one project,
  the list groups them. The bell on a row of the list mutes that
  session (an hour, until it finishes, always) or its whole project: it stays in the list
  without cards, and the same bell brings them back. The square stops what the session
  does, once you confirm it in the row; the session stays open.
  Settings › General › **Island size** makes it 25% larger. Arakun starts
  `arakun island-host` when it opens, and the island closes a few
  seconds after Arakun does. Settings › General › **Keep the island after Arakun
  closes** leaves it up, for agents that run in other terminals. A right click on it
  opens a menu: open Arakun, see the latest notices in its Inbox, hide the island (until
  something needs you, for an hour or until tomorrow at 9:00) or always show it, the
  island's settings, and turn it off. The menu works with Arakun closed too, and the
  next start keeps what you picked. Hidden for a while, it shows no cards, not even for a
  request: the notices wait in the Inbox. Settings › General › Dynamic Island › **Show now**
  or the **Show the island** command bring it back. Its socket is `island.sock` in `%LOCALAPPDATA%\arakun`, next to
  `control.sock`, and `arakun island …` works as on Linux. It shows no headless agents,
  since they don't run on Windows, and no notifications from other apps. After a
  change of the display's scale in Settings, the island keeps its old size until it
  restarts: Windows doesn't tell it about the change.
- **Agents outside Arakun on the island (Windows only for now):** Claude Code running
  in another terminal or an editor can show on the island through its hooks.
  `arakun island hook` reads the JSON a hook gets on stdin. It lists the session while
  it works, and shows a card when it waits for you or finishes. It never fails the
  hook, even when the island is not running. Add this to `~\.claude\settings.json`,
  with your own path to `arakun.exe`:

  ```json
  {
    "hooks": {
      "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "\"C:/Users/<you>/AppData/Local/arakun/bin/arakun.exe\" island hook" }] }],
      "PostToolUse": [{ "hooks": [{ "type": "command", "command": "\"C:/Users/<you>/AppData/Local/arakun/bin/arakun.exe\" island hook" }] }],
      "Notification": [{ "hooks": [{ "type": "command", "command": "\"C:/Users/<you>/AppData/Local/arakun/bin/arakun.exe\" island hook" }] }],
      "Stop": [{ "hooks": [{ "type": "command", "command": "\"C:/Users/<you>/AppData/Local/arakun/bin/arakun.exe\" island hook" }] }],
      "SessionEnd": [{ "hooks": [{ "type": "command", "command": "\"C:/Users/<you>/AppData/Local/arakun/bin/arakun.exe\" island hook" }] }]
    }
  }
  ```

  `arakun island hook <name>` shows another name than "Claude Code". Any other agent
  can tell the island by hand:
  `arakun island session <id> <working|waiting|done|error|ended> [project] [doing]`.
  "Ver" on such a card only puts it away, since Arakun has nothing to open for it.

## Not available on Windows

- **Headless agents (`arakun agent start --headless`):** their sandbox is bubblewrap on Linux
  and Seatbelt on macOS; Windows has neither.
- The **Claude SEO** installer in the Marketplace tab is Linux-only; on Windows it prints
  a notice instead of running.

`arakun dev` runs the test Arakun in a window of its own, behind yours, that never takes
the focus; it keeps its data in `%LOCALAPPDATA%\arakun\dev\data`, apart from yours, and
starts without the island. `arakun dev text` and clicking by text need tesseract on the
`PATH` (`winget install UB-Mannheim.TesseractOCR`).

## Known issues

- **Browser tabs are barely tested on real Windows** (see the top of this page). They use
  the same off-screen CEF as on Linux. `libcef.dll` is delay-loaded (`/DELAYLOAD`, see `build.rs`) and only loaded when
  the first tab opens, so Arakun starts without it and the copy of `arakun.exe` in
  `%LOCALAPPDATA%\arakun\bin` does not need it. Before that it is read into memory in the
  background, which on a hard disk takes several seconds: when a page needs it, or shortly
  after launch if the Artifacts tab is on or a browser tab is open. If the tab says it cannot find the
  runtime, `libcef.dll` is missing next to `arakun.exe` and in its `cef\<version>\` folder
  (build or install again) or `ARAKUN_CEF_DIR`
  points at another folder. The browser profile lives in `%LOCALAPPDATA%\arakun\browser\`
  and the CEF log in `cef.log` inside it (`cef.previous.log` is the run before).
- **The terminal tab name does not follow the foreground program.** On Linux Arakun reads
  it from the PTY (`tcgetpgrp`); ConPTY does not expose it, so the tab keeps the shell's
  name.
- **Primary selection** (select to copy, middle click to paste) does not exist on Windows;
  in the terminal use `Ctrl+Shift+C`/`Ctrl+Shift+V`.
- **CI runs Clippy and the tests on Windows, but only Clippy is a required check.**
  Every pull request that changes Rust code runs both, without the browser. Tests that
  cannot pass on Windows yet are ignored there with their issue
  (`#[cfg_attr(windows, ignore = "... #N")]`). Only the release workflow makes a release
  build, which also compiles the shaders.

## If something fails

- **The window does not open or closes by itself:** start it from a terminal with
  `$env:RUST_BACKTRACE = 1; target\release\arakun.exe` and read the output, or check
  `%LOCALAPPDATA%\arakun\arakun.log`.
- **`could not open its window` with Direct3D in the error:** no graphics device could
  be used. Started from the Start menu or Explorer, this shows as a notification too, and
  the whole error is in `arakun.log`. Update the graphics driver, or turn on 3D acceleration in a VM. If the error
  names DirectComposition, set `GPUI_DISABLE_DIRECT_COMPOSITION=1`.
- **The build fails on a C dependency:** the Build Tools or their *Desktop development
  with C++* workload are missing (see Requirements).
- **`Failed to find fxc.exe`:** the Windows SDK is missing, or set `GPUI_FXC_PATH`.
- **The build fails in `cef-dll-sys`:** CMake or Ninja is missing (see above), or CEF
  could not be downloaded. Without the browser, build with
  `cargo build --release --no-default-features --features shipped`.
- **`LNK` errors about missing libraries:** the *Desktop development with C++* workload or
  the Windows SDK is not installed.
- **A git command fails with `Unable to create '...\.git\index.lock': File exists`:**
  a git call that ran past its time limit was killed before it could remove its lock
  file. If no other git is running in that repository, delete the file the error names
  (usually `.git\index.lock`, or a `.lock` file under `.git\refs\`) and try again.
- **"Access denied (os error 5)" when opening a file:** Windows does not allow opening a
  file that another process has locked. The running Arakun locks only
  `state.json.lock`, which nothing needs to read. If it happens with another file,
  note which file it was and open an issue, since this is exactly the kind of failure
  that only shows up on Windows.
