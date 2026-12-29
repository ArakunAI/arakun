# Testing a release by hand

Steps for a person to try a release on a real computer, before a platform is called
supported. CI builds and tests the code, but it does not use the app the way a person
does: typing, dragging, looking at the screen, waking a laptop.

Run [Every platform](#every-platform) first, then the part for yours:
[Windows](#windows) or [Linux on arm64](#linux-on-arm64). For a server without a display,
run only [The server](#the-server).

## Before you start

- **Use a real computer**, or a virtual machine with 3D acceleration. Test Windows 10 and
  Windows 11 each on their own.
- **Use a release or a nightly**, not a build of your own: the installer and the updater
  are part of the test.
- **Start clean**, with a user account that never ran Arakun. If you have only your own,
  quit Arakun and rename its [data folder](storage-and-env.md). Sign-ins in the keyring
  stay, so say so in the result.
- **Have ready**: `git`, Node.js, `gh` signed in, one agent signed in (Claude Code if you
  can), and an Arakun account.
- **Make a repository to break.** The steps commit, push and merge:

  ```sh
  gh repo create arakun-hand-test --private --add-readme --clone
  ```

## Writing down the result

Copy this into a comment on the issue of the test run, one for each computer:

```text
Arakun:    0.52.0 (arakun --version)
System:    Windows 11 25H2, build number
Computer:  model, processor, graphics card and its driver
Screens:   3840x2160 at 150 %, 1920x1080 at 100 %
Clean:     new account | renamed data folder
Failed:    E4 #1234, W7 #1235
Skipped:   I3 (no phone)
Passed:    everything else
```

A step **fails** when anything in "What should happen" does not, also when a second try
works. Open one issue for each failure, with the step's number in it, and go on with the
next step. A step you can't do is **skipped**, with the reason; never count it as passed.

**Issues are public.** `arakun.log` and the agents' logs can hold what an agent read. Copy
only the lines about the failure, and read them before you post. A screenshot in redacted
mode (`Ctrl+Shift+H`) hides emails, keys and codes.

**A platform passes** when each of its steps was done on at least one computer, and no
failure is left that is Urgent or High. The other failures go in the platform's known issues, for Windows
[here](windows.md#known-issues).

Steps keep their number. Add a new one at the end of its table, and leave a gap when you
take one out, so old results stay readable.

## Every platform

### A. Install and start

| | Do | What should happen |
|---|---|---|
| A1 | Install with the command in the [README](../README.md#install) | It ends by saying where it installed Arakun. It may say the signature was not checked because minisign is missing |
| A2 | Open a new terminal and run `arakun --version` | It prints the version you installed |
| A3 | Run `arakun doctor` | One line for each check. What is installed says ok; what is missing says how to fix it |
| A4 | Open Arakun from the Start menu or the app launcher | The window opens with its icon in the task bar, and the setup starts |
| A5 | Open it a second time | The same window comes to the front. No second one opens |

### B. A first session

The steps of the README's [first session](../README.md#a-first-session).

| | Do | What should happen |
|---|---|---|
| B1 | Go through the setup: pick your agent, add the test repository, pick a color scheme | The small window beside the steps follows your choices. The setup ends on the project's start screen |
| B2 | Press `Ctrl+T`, write "Add a file hello.txt with one line of text, and commit it", and send it | The session gets its own branch and folder. The reply comes in as it is written |
| B3 | Watch the sidebar while it works | A ring while it works, `!` if it asks something, and another mark when it is done |
| B4 | Open the Changes tab of the Workspace panel. Then add a line to `hello.txt` in an editor of your own | The new line shows as an uncommitted change, with the right counts |
| B5 | Commit it with **Commit all** | The change leaves the list, and `git log` in that folder has the commit |
| B6 | Use the pull request chip to create a pull request | The branch is pushed and the pull request opens in the GitHub tab |
| B7 | Press `Ctrl+K`, type part of the session's title, press `Enter` | The palette finds the session and opens it |
| B8 | From the palette, run **New terminal**, **Color scheme** and **Show onboarding**, and close each with `Esc` where it can be closed | Each one opens. `Esc` always leads back, and the keys keep working after it |

### C. Agents

| | Do | What should happen |
|---|---|---|
| C1 | Press `Shift+Tab` in the composer until the session asks for permission, and ask for a command that needs it | A card shows the command. Denied, it does not run; allowed, it does |
| C2 | Ask for something long, and press **Stop** | The agent stops within a few seconds, and the session takes a new message |
| C3 | Start two sessions at once, each changing `README.md` | Each changes only its own folder |
| C4 | Paste a screenshot in the composer and ask what is on it | The picture shows above the text, and the agent describes it |
| C5 | Type `@` and part of a file's name, then `Enter` | The file's path is in the draft, and the agent can read it |
| C6 | Ask the agent to run `arakun ls` and `arakun notify "hello"` | Both work from the agent's shell, and the notice shows |
| C7 | Quit Arakun during a turn. Look for the agent's processes, then open Arakun again | No process of the agent is left. The session is there with its transcript, and goes on when you write to it |
| C8 | Run `arakun vcs undo` in the folder of a session whose last turn changed a file | The file is as it was before that turn |
| C9 | Repeat B2 with each other agent you can sign in to | Each one answers. Name the ones you tried in the result |

### D. Terminals

| | Do | What should happen |
|---|---|---|
| D1 | Press `Ctrl+Shift+T` and run a few commands | The shell starts in the environment's folder. Typing keeps up |
| D2 | Print a long log, scroll back, and find a word with `Ctrl+Shift+F` | Scrolling is smooth, and the search finds the word |
| D3 | Copy with `Ctrl+Shift+C`, and paste several lines with `Ctrl+Shift+V` | The text arrives whole, accents and emoji included |
| D4 | Run a full-screen program (`vim`, `less` or the agent's own CLI) and resize the window | It draws right before and after |
| D5 | Run `arakun run --port 8000 npx --yes http-server -p 8000` in that terminal | A new terminal opens, and the command returns once the port answers. The status bar counts the server |
| D6 | Stop that server from the status bar's list | It is gone from the list, and the port is free |

### E. Browser tabs

| | Do | What should happen |
|---|---|---|
| E1 | Press `Ctrl+Shift+B` and open a site with pictures and video | The page loads, scrolls smoothly and plays |
| E2 | Type in a form: letters with accents, `Backspace`, `Tab`, `Ctrl+A`, `Ctrl+C`, `Ctrl+V` | Every key does what it does in your own browser |
| E3 | Click links, a drop-down list and a checkbox. Middle-click a link | Each click lands where the pointer is. The middle click opens a new tab |
| E4 | Download a file twice | The toolbar shows the download. Both files are in `Downloads` in your user folder, the second with "(1)" in its name |
| E5 | Upload a file on a page with a file field | The system's file picker opens, and the page gets the file |
| E6 | Press `F12` | DevTools opens in a window of its own and can inspect the page |
| E7 | Right-click a link, a picture and a text field | A menu opens at the pointer, and what you pick in it works |
| E8 | Open a page that calls `alert`, `confirm` and `prompt` | Arakun shows each one, and the page gets your answer |
| E9 | Sign in to a site, quit Arakun, open the site again | You are still signed in |
| E10 | With the server of D5 running, ask the agent to open it, click a link on it and take a screenshot | The tab opens and the agent describes the page |
| E11 | Turn off Settings › General › **Open links in Arakun** and click a link in a session | It opens in your own browser |

### F. Git and GitHub

| | Do | What should happen |
|---|---|---|
| F1 | Open the GitHub tab, and move through the queue with `J` and `K` | The queue loads, with the pull request of B6, and the keys move the selection |
| F2 | Open that pull request. Look at its conversation, checks and files | All three load |
| F3 | Write a comment in the box at the bottom | It shows here and on github.com |
| F4 | Have someone else open a pull request in the test repository, and approve it | It asks a second time, then the approval shows on github.com |
| F5 | Merge your pull request | It asks a second time, then the pull request is merged |
| F6 | Close another pull request or an issue | It is closed on github.com |
| F7 | Run `gh auth logout`, then open the GitHub tab | It says you are signed out and how to sign in. It does not hang or stay empty |
| F8 | Sign in again with `gh auth login`, and go back to the tab | The queue loads |
| F9 | Archive the environment of B2 | It leaves the sidebar without an error |
| F10 | Start Arakun from a terminal where `gh` is not on the `PATH`, and open the GitHub tab | It says `gh` is missing and how to get it |

### G. The window

| | Do | What should happen |
|---|---|---|
| G1 | Drag the window by its title bar. Minimize, maximize, restore and close it with its buttons | Each one works, and the window comes back at the size and place it had |
| G2 | Resize it from every edge, down to its smallest | Nothing flickers, overlaps or is cut off |
| G3 | Move it between two screens with different scales | Text is sharp on both, and the window keeps its size |
| G4 | Press `Ctrl+=` and `Ctrl+-` a few times, then `Ctrl+0` | Everything grows and shrinks together, then goes back to 100 % |
| G5 | Press each shortcut in [Tabs and panes](shortcuts.md) | Each one does what the page says |
| G6 | Type with a keyboard that has dead keys (é, ñ), and with an input method if you use one (Japanese, Chinese) | The right characters appear in the composer, a terminal and a browser tab |
| G7 | Drag a file from the file manager onto the composer | It is attached |
| G8 | Turn on the system's screen reader. Go through the sidebar and the composer with `Tab` | It says the name and the kind of everything you reach |
| G9 | Put the computer to sleep during a session, and wake it | The window draws, and the session goes on or says why it stopped |
| G10 | Leave Arakun open for an hour with a long session at work, then idle | It stays quick. Write down its processor use and memory, at work and idle |

### H. Notices and the Dynamic Island

On Linux the island needs Wayland and a compositor with wlr-layer-shell. Skip H1 to H3
without it.

| | Do | What should happen |
|---|---|---|
| H1 | Start a session and go to another app | The island shows a dot while it works, and a card when it is done |
| H2 | Let a session ask for permission, and answer on the card | The session goes on without you opening Arakun |
| H3 | Click beside the island, on the window below it | The click reaches that window |
| H4 | Turn the island off in Settings › General, and let a session finish while you are in another app | A desktop notification shows |
| H5 | Open the Inbox | It lists the notices of H1 to H4. A click opens what one is about |

### I. Account and phone

| | Do | What should happen |
|---|---|---|
| I1 | Sign in to your Arakun account, quit, and open Arakun again | You are still signed in |
| I2 | Settings › Keychain: save a secret, quit, open Arakun again | The secret is still listed |
| I3 | Open the phone app, or `app.arakun.ai`, with the same account | This computer is listed. A session opens, takes a message and answers |
| I4 | Sign out | The phone no longer reaches this computer |

### J. Updates and removal

| | Do | What should happen |
|---|---|---|
| J1 | Quit Arakun and install the release before this one: set `ARAKUN_VERSION` to its tag and run the installer. Start it, and press **Check now** in Settings › General › Updates | It downloads the new release and says it is installed when Arakun quits |
| J2 | Quit Arakun and open it again | It runs the new version, with your projects, sessions and settings |
| J3 | Open a browser tab after the update | Pages still load |
| J4 | At the very end, uninstall as the [README](../README.md#install) says | Arakun is gone from the Start menu or the app launcher, and `arakun` is no longer found in a new terminal |

## Windows

| | Do | What should happen |
|---|---|---|
| W1 | Download the release's zip from GitHub in a browser, unpack it and open `arakun.exe` | Write down what SmartScreen says. Until the build is signed (#3576) a warning is expected |
| W2 | Open Arakun from the Start menu | A console may show for an instant, then only the window |
| W3 | Use Arakun for a while: sessions, checks, the GitHub tab, browser tabs | No console window flashes up |
| W4 | In a new PowerShell, set `$env:LOCALAPPDATA` to an empty folder, clear `ARAKUN_SOCKET` and `ARAKUN_STATE`, and run `arakun <the test repository>` | Arakun starts with that project (#3202) |
| W5 | Hover over the maximize button, snap the window with `Win+Left` and `Win+Up`, and double-click the title bar | The snap layouts show on Windows 11. The window snaps and maximizes as other windows do |
| W6 | Compare the title bar's buttons with the [guide](windows.md#differences-from-linux) | They are 40 px wide and square, after a thin line |
| W7 | Open a terminal with PowerShell 7 installed, and once without it | `pwsh` first, then Windows PowerShell |
| W8 | Give the project a setup script in PowerShell and a check (`npm test`), and start a new environment | The script runs in the new folder, and the check runs after a turn that edits files |
| W9 | Have the agent start `npx --yes http-server` in the background, then close the session | The server's `node.exe` is gone from Task Manager |
| W10 | Remove an environment while a terminal is open in it | It is removed, or Arakun says what keeps the folder open |
| W11 | Work in a repository with `core.autocrlf` on, and look at the Changes tab after a turn | Only the lines the agent changed show, not whole files |
| W12 | Right-click the island and use each entry of its menu. Drag it to the bottom of the screen and back | Each one works. At the bottom it opens upwards, over the task bar |
| W13 | Point at the island, leave it, and come back and leave again at once | It closes (#3249) |
| W14 | Play a video in full screen on the island's screen | The island hides, and comes back after |
| W15 | Turn on **Keep the island after Arakun closes** and quit Arakun. Then turn it off and quit again | It stays the first time, and closes a few seconds after Arakun the second time |
| W16 | Turn on a Windows high contrast theme while Arakun runs | Arakun takes over its colors, and all text can be read |
| W17 | After J2, look in `%LOCALAPPDATA%\Programs\Arakun` | `.arakun.exe.old` is gone after one more start |
| W18 | With a maintainer: test the dialog that asks for an update (below) | It says **Quit and update**. That quits Arakun, and the next start runs the new version. A forced one can't be closed with `Esc` |
| W19 | On a computer without Rust or the Build Tools, run `tools\setup-dev.ps1 -Yes` in a checkout, then the build without the browser from the [guide](windows.md#build-and-run) | The script installs what is missing or says what to do, and the build works |
| W20 | Run `icacls "$env:LOCALAPPDATA\arakun\sessions"` | Only your account and `SYSTEM` are listed |

**W18.** The dialog follows the `update-policy` flag in Arakun's PostHog project, which
everyone's Arakun reads. Install an old release (J1), and turn **Update automatically**
off. A maintainer then adds a condition for exactly that version (`$app_version` equals
it), first with the variant `request`, then `force`. Start Arakun; the dialog comes a few
seconds later. Everyone still on that version sees it too, so pick an old one, and
**remove the condition right after**.

**Not on Windows.** `arakun agent start --headless`, `arakun server service …` and the
**Restart now** button are not there. Try each command once: it should say so in a
sentence, not crash or hang.

## Linux on arm64

| | Do | What should happen |
|---|---|---|
| L1 | Run `arakun doctor`, then `vulkaninfo --summary` (package `vulkan-tools`) | The Vulkan check says ok, and the summary names your graphics card, not only `llvmpipe`, the software driver |
| L2 | Scroll a long session and a web page | Both are smooth |
| L3 | On Ubuntu 23.10 or later, open a browser tab | It says what blocks it. After the [AppArmor steps](browser.md#browser-tabs-on-ubuntu), it works |
| L4 | Run `arakun agent start --headless` with a small task | The agent works in its sandbox and finishes |
| L5 | Start and use each agent you can sign in to | Each one runs. Write down any that has no arm64 build |

### The server

For a computer without a display, such as a Graviton or Ampere machine.

| | Do | What should happen |
|---|---|---|
| S1 | Install with the command for [the server alone](server.md#install-on-a-machine-without-a-display) | It installs `arakun-server` and the tools it needs, or prints the command to run |
| S2 | Run `arakun-server login`, then `arakun-server service install` | `arakun-server service status` says it is running and how it is reached |
| S3 | Open the Computers tab in Arakun on another computer, with the same account | The server is listed. A session on it works, and so does a terminal |
| S4 | Restart the machine and don't log in | The server comes back, and the sessions are there |
| S5 | Let a session work for an hour | It finishes, and `arakun-server service logs` shows no errors |
