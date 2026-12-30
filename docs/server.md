# Server

To run sessions on another machine, start a server there and reach it from a device.
The app's Computers tab lists this computer first, then your servers, each with its
status as a dot and a word, and what its sessions are doing. Pick one to see how it is
reached, its environments and their sessions (a session opens in its project), its
agents and their plan limits, and its settings. A server signed in to your account
(`arakun server login`) joins the list by itself: no link is needed, and the connection
goes through the relay, end to end encrypted, checked against the key your account
lists for that server. Signed out, the list says your account's servers show up once
you sign in. A server reached directly (`--reach lan` or `--reach tailscale`) is paired
with a link instead: **Add a computer** shows both ways. **Remove**, in a server's
settings or its ⋯ menu, asks once, then has the server forget the app and, for a
server on your account, takes it off the account too. Under the servers, **Cloud**
offers cloud environments: servers Arakun runs for you, so sessions keep working with
your computer off. Access is given by hand: ask for it there, with what you would use it
for. With access, **New cloud environment** makes one. The first start takes a few
minutes, and its card shows the steps: start the environment, install Arakun and the
agents, connect to it, connect GitHub, and sign an agent in. The step under way shows how
long it has run, and says so when it takes longer than usual; a step that fails says why, with **Try
again** or **Connect again**. **Connect GitHub** opens GitHub in your browser, where you
choose the repositories that git and `gh` can use there. The step ends by itself once
the Arakun Cloud GitHub App is installed, is done already when it was before, and has a
**Skip**. For an organization you do not own, GitHub asks an owner to approve the app
first. No GitHub token is kept in the environment. The last step offers **Sign in to
Claude** and **Sign in to Codex**, which open a terminal in the environment's `/work` with `claude /login` or
`codex login`, and **Skip**. The sign-in stays on the environment's own disk: nothing is
copied from this computer. The card says when an agent is signed in there, and its button
goes. The step ends by itself when one already is, as after making the environment from a
checkpoint, or when your keychain gave the environment an API key for one. Skipped, a
session there offers the sign-in when it needs one. The button for the other agent stays
on the card until the app restarts. After an app restart the card shows one line again. The free plan gives 3,
named Cloud, Cloud 2 and Cloud 3. The section lists
each by name, whether it is awake and why it stopped, with **Wake**, **Stop** and
**Remove**, and the hours left this month: 20 hours a month, which your cloud
environments share, and 2 hours for one task unless you choose another limit under
**Sleep after**. **Size** gives an environment more to run on, from its next wake: **Standard**
has 1 vCPU and 6 GiB of memory, **Large** 2 and 12 GiB, **Extra large** 4 and 24 GiB. Large
uses the month's hours 2 times as fast and Extra large 4 times. The disk is 20 GB at every
size. The phone's Computers screen has the same. Pick one in the app's list
of computers for its page, which adds three cards:

- **Preview** opens a web server that runs there, by its port, in the browser. The
  environment has to be awake and the server has to listen on `0.0.0.0`. Only you can
  open it.
- **Checkpoints** keeps its files as they are now, under a name. **Restore** gives the
  environment those files and first keeps the ones it has, as **Before the last
  restore**. **Fork** makes another environment with them. Neither brings back installed
  packages, Arakun's list of sessions there or the sign-in to your plan. You cannot save
  or restore while an agent works.
- **Network** limits its agents to the hosts you list with **Only these hosts**.
  `*.example.com` is every name under example.com. GitHub, npm and the agents' own
  services always work.

Each time one wakes, it
updates its server and the agents' CLIs (Claude Code, Codex) to the latest Arakun
release, and keeps your files. If the update fails, it starts with the versions it had.
Rarely, a change to the environment's system starts it with empty files; you get a notice
at least a week before. Its agents run in a sandbox: they can change the folder a session
works in, their own settings and caches, and nothing else on the environment's disk.
They reach GitHub through the Arakun Cloud GitHub App, on the repositories you install it
on and only as far as your own GitHub account may: git clones and pushes, and `gh` reads
issues, pull requests, checks and Actions runs, and opens and comments on pull requests
and issues. It cannot merge, rerun a workflow or upload a release asset. Where the app
may not use pull requests yet, `gh` says so with a link to accept that; without another
permission, such as Issues, only what needs it fails. One
goes to sleep 2 minutes after its sessions stop working and
you last used it, and keeps your files. Starting a session or sending a message wakes it,
and the message goes once it is back. In the app, typing in its composer or opening one
of its sessions or terminals wakes it too; an open app alone neither wakes it nor keeps
it awake. If the wake is refused, say at the month's hours, the message goes back in the
composer with the reason. A sleeping one keeps its disk for 30 days:
that is how long Cloudflare keeps it. Any wake, by you, a device or Linear, starts the 30
days again. A week before the disk goes, and again on the day, you get a notice that names
the environment. After that the disk is removed and the environment's next wake starts
clean. A session waiting on you keeps it awake 15 minutes. An agent with
no progress for 20 minutes looks stuck; if no device is connected and no other session is
working, the environment sleeps at once. For these two you get a notice. In the Linear tab you can map a team or project to a project in your cloud
environment, as to any server. An issue delegated there wakes the environment, so it runs
with your computer off. The hours come from your allowance, also when a Linear automation
delegated the issue for you. Linear never wakes an environment past the month's hours or
one that stopped at the cap for one task: wake that one yourself. The issue says why when
it cannot start, and the work waits up to 7 days.

On the phone, tap a cloud environment under **Cloud** in Computers for a screen of its
own, with **Wake**, **Stop**, **Remove** and **Sleep after**. **Open a preview** opens a
web server that runs there in the phone's browser, by its port. **Checkpoints** saves the
files as they are now, and restores, forks or removes a saved one. **Network** limits its
agents to the hosts you list.

The commands here are `arakun server …`. On a machine without a display, the same
commands are `arakun-server …` (see [Install on a machine without a display](#install-on-a-machine-without-a-display)).

```sh
arakun server login          # once: sign in with GitHub, for the relay
arakun server serve          # runs until Ctrl+C, a signal or `arakun server quit`
arakun server pair           # in another terminal: where a device signs in, or a link
arakun server machines       # the account's machines, this one marked
arakun server forget <label> # remove one of them from the account
```

`login` prints a code and `https://github.com/login/device`. Open that address on any
device, enter the code and approve, and the terminal says "Signed in as <login>." The
server keeps the sign-in in `account.json` in its folder and tells a running server,
which reaches the relay as your account from then on. Ctrl+C gives up, and so does a
code that runs out; when GitHub cannot be reached for a while, `login` says so and
keeps trying. `login` again asks the service whether the sign-in still works:
if it does, `login` says who is signed in and tells a running server, which connects
to the relay again if the relay had turned it away; if it was ended, `login` signs in
again. `login --force` signs in again in any case and ends the old sign-in. A sign-in
for another service is replaced, and `login` says so first. `logout` ends the sign-in
and removes the file; a running server stays up, leaves the relay, and devices on the
network or Tailscale stay. When the service cannot be reached, `logout` still removes
the file, but exits with code 1 and names the session, which is good until you sign it
out from another signed-in device.

`serve` through the relay needs a sign-in. Started in a terminal without one, it stops
and says to run `login`, or to serve with `--reach lan` or `--reach tailscale`, which
need no account. Started with `--service` (as `service install` starts it), or with no
terminal to print to, it stays up signed out instead, logs one line that says to run
`arakun server login`, and connects as soon as `login` tells it: a service that exited
would only be started again every few seconds. A server the relay signs out later (the
sign-in was ended from another device, say) keeps running, keeps the file, and logs a
line that says to run `login`. Once the account itself answers that the server's
sign-in is over, the server forgets every device the relay let in, with its
notifications, and asks nothing more until you run `login`: it can no longer learn
which of them were signed out. They are let in again when they connect after `login`.
A sign-in lasts at most 180 days (90 without use), so a server nobody touches is signed
out that way within half a year: run `arakun server login` on it again. `status` shows
"Signed in as <login>", "Not signed in", or that the sign-in ended.

`machines` lists the account's machines with their label, kind and whether they are
online, and `forget <label>` removes one from the account. The relay hangs up on a
removed machine that is running, and it stays out until someone acts: a server comes
back with `arakun server login` (plain `login` is enough) or a restart, and its log and
`status` say so; `logout` keeps it out. A machine that was off is listed again when it
next connects signed in. At start, after `login` or `logout`, and every 15 minutes
while a device the relay let in gets notifications, the server asks the account for its
signed-in devices and drops the ones it no longer lists, with their notifications. An
ask that gets no answer drops nothing.

A sign-in is good only at the service it came from: `https://app.arakun.ai`, or
`ARAKUN_TEAMS_URL` when set. When `--relay` names another relay, the server starts
signed out there and says so; sign in to that one with
`ARAKUN_TEAMS_URL=<relay> arakun server login`. While the relay has the server signed
out, `pair` says so instead of where to sign in.

Through the relay, `pair` prints no link: it says to open `https://app.arakun.ai` on
the device and sign in as the same GitHub account, and the device is let in. The iOS
and Android app is let in the same way once it is signed in. On
Tailscale and the local network, `pair` prints a link and its QR code. The link is good
for two minutes and pairs one device. It names the server's key, and the device checks
every connection against it: pairing, and everything after, goes end-to-end encrypted,
as through the relay. The app and the server must both be this version or newer to
reach each other this way. There are two ways to use it:

- **In the app.** Open the Computers tab, press **Add a computer**, pick **By link** and paste the link (a link of the old relay
  says to sign in on the server with `arakun server login` instead). From then on the app
  connects to the server when it starts, and works there as if you were at that
  machine: each folder the server offers is an environment in the sidebar, marked with
  the machine's name. A folder whose repository you also have here (the same `origin`)
  joins that project; the others make projects of their own. Its sessions open in the
  same tabs, with the same composer, as sessions here: send, stop, approve and answer
  go to the server. "New environment" makes a worktree on a server too: Alt+click the
  + and pick the machine, or right-click a server's environment. A plain + makes it on
  the open environment's machine. To spread them instead, turn on **Spread new
  environments** at the foot of the Computers tab's list: a new environment then goes to a connected machine
  that has the project, This computer included, picking the least busy one (the fewest
  sessions at work). Set each machine to Prefer, Normal, Avoid or Off in its settings there: a preferred
  machine takes new environments before the others, an avoided one only when no other
  can, and one that is off never does (you can still pick it in the dialog). When every
  machine is off, a new environment goes to the open environment's machine. The New environment dialog starts on that machine too, and a first prompt stays
  on the machine it was written on. This is kept in `servers-balance.json`. A new environment on a server goes in
  `~/arakun-workspaces/<project>/<branch>` there (on a cloud machine,
  `/work/arakun-workspaces/<project>/<branch>`). Unless naming is off in Settings ›
  Branches, Arakun names its branch after the first prompt, as here. Right-click a
  server's environment to archive it there (the sessions that ask for attention
  go idle, and their agents stop; a running turn is left alone) or to delete it: the
  server removes the worktree, everything in it and its sessions, and the branch too if
  you ask. A repository's main folder is never deleted. An environment whose folder you
  remove on the server yourself leaves the list with its sessions within a few seconds,
  unless a session there is still working or waiting for an answer. A phone paired with this app sees and works in the
  servers' sessions too. A terminal in a server's environment is a shell in that folder
  on the server, and the project commands from Settings run there too. It keeps running
  while the connection is down and picks up where it was once it is back; one no app
  follows for an hour is hung up. The Changes panel of a server's environment shows
  that folder's changes and diffs, and stage, discard, commit, pull, push and the pull
  request button run there, with the server's `git` and `gh` logins
  (`ARAKUN_GITHUB=readonly` on the server keeps it from pushing or opening pull requests;
  set it before `service install`). On a server reached over plain http, the diffs,
  commit messages and pull request text cross the network unencrypted, like the rest of
  that link: reach it over https or the relay. The Explorer lists a server's environment, its files
  open in file tabs (text only, read from the server), and `@` in the composer completes
  its paths. A file you attach from this computer, such as an image, a log or a PDF,
  is sent to the server with the prompt, up to 5 MB each and 15 MB for one prompt; a
  relative path still names a file in the server's folder. An older arakun-server
  takes images only. Merging into the main checkout and GitHub's form stay with this machine's
  folders. Fork, compact, rewind and `/stage` in a server's session run on the server, with its
  agent and its git: a fork opens as a new session there, and so does a rewind unless
  the agent takes the same session back (Claude Code does). "Continue with"
  hands a server's session to another of the agents on that server, in the same tab.
  In a server's environment, the model menu lists the models and reasoning levels that
  server offers. A new session starts with what you pick there, and picking in a running
  session changes it on the server. The permission mode and fast mode are the server's
  own. In the Marketplace, "Install on" picks a paired server: Browse then lists
  the plugins its marketplaces offer, and Install adds a plugin, an MCP server or a
  skill from skills.sh for Claude Code there, for every project. The server
  downloads a skill from GitHub itself, into its user's `~/.claude/skills`. An MCP server that wants a sign-in is signed
  in to on that machine (`claude mcp login <name>`), since that opens a browser.
  Every paired server also mirrors this computer: when it connects, and after each
  install here, it adds the plugins (and their marketplaces), the user MCP servers
  and the skills from skills.sh it lacks. What you installed in a repo
  just for you is added to the server's folders that have the same `origin`; what you
  shared with the repo goes with git. It never removes anything you installed.
  Over plain http only plugins and skills go.
  Your MCP sign-ins (Claude Code's tokens for the MCP servers you signed in to) go
  only to a server you let have them: pairing by link asks, and the answer is no
  unless you change it. **Copy MCP sign-ins** in the server's Settings in the
  Computers tab changes it later, and the server's card says when it holds a copy.
  Turning it off takes the copy off the server when it next connects, and so does
  removing the server, or unpairing this app on it. A server paired before pairing
  asked keeps getting them until you turn it off. The server keeps a sign-in of its
  own that lasts longer, and lists which device copied each sign-in in
  `sign-ins-copied.json` in arakun's folder. A server on macOS does not take
  sign-ins, which Claude keeps in the Keychain there. The skills installed from
  skills.sh are listed in `skills-installed.json` in arakun's folder, and what was
  installed in a repo in `repo-installs.json`.
  To add a folder on a server, press **Add a folder** on it in the Computers tab,
  or right-click one of its environments. Clone runs that machine's git, with its
  logins, and puts the repository in the folder that holds most of the server's
  folders. A folder right under the root, such as a cloud machine's `/work`, holds
  the clones itself (`/work/<repo>`). Folders right in the home folder do not count;
  with none elsewhere, the clone goes into `~/code`. Clone takes https and ssh addresses, not plain http, and
  gives up after 20 minutes. Add offers a folder the server already has, as
  `arakun server add` does. The app keeps what pairing gave it in `servers.json`
  next to its state, which only your user can read: a server's address, with the token
  pairing gave in the system keyring (one kept in the file by an older version moves
  there the next time the server is dialed), or, for one reached through the account,
  only its label on the relay (the sign-in stays in the system keyring). A server paired through the relay before accounts
  stays in the file as it was and says it was paired by link, which the relay no longer
  takes: sign in here and run `arakun server login` on the server with the same GitHub
  account, or pair it again over Tailscale. Once your account lists it, it is kept as
  one of the account's; its old ticket is never sent again.
  While the app cannot reach your account, a server of the account says "Could not reach
  your account. Trying again." and connects once the account answers. A server whose
  user removed the app from its devices is marked in the file and is not connected
  again until you remove it and run `arakun server login` on it again. What each server listed last is
  kept in `servers-inbox.json` beside it, so its environments show at start before it
  answers, or while it cannot be reached. A server over plain http that was paired
  before its socket was sealed shows them only once the Computers tab connects it: that
  first connection keeps the server's key, and every later one is checked against it. **Remove** on a server removes it
  here and has the server forget the app. A server that cannot be reached at that
  moment keeps the app in its list: remove it there with
  `arakun server unpair <device>`.
- **On a phone, or in any browser.** Open the link. It is the page the Phone tab pairs
  phones with: it lists the sessions, reads them live, and notifies you when one
  finishes or needs you.

```sh
arakun server add ~/code/app      # a folder sessions can start in; the page lists them
arakun server new --agent claude "fix the failing test"   # start one here; prints its id
arakun agent start --server --agent claude "fix the failing test"   # the same
arakun server ls                  # folders and sessions
arakun server log <id>            # a session's status and last entries
arakun server wait <id>           # until it stops working; prints its answer or what it asks
arakun server send <id> <text>    # a follow-up
arakun server approve <id>        # or deny: answer the permission it asks for
arakun server stop <id>           # stop its turn; follow-ups waiting behind it are dropped
arakun server devices             # paired devices; `unpair <device>` forgets one
arakun server status              # `--json`: open turns as times and CPU use (json-output.md)
arakun server service install   # keep it running; see Keep it running
```

`arakun server help` lists them all.

- **Agents.** Claude Code, Droid, OpenCode, Codex, Devin, Grok Build, Antigravity and Workers AI, as in the app. Sign in to
  each one on that machine first: the server uses its logins and its permission
  settings. An agent set to allow everything there asks for nothing here either.
  Claude Code and Codex also need their ACP adapter. The server installs a missing one
  with npm the first time a session needs it, into `~/.local/share/arakun/agents`
  (`%LOCALAPPDATA%\arakun\agents` on Windows), so Node 22 or newer must be on the
  server's `PATH`; the server install script puts one there. The service keeps the `PATH` it was installed
  with: if Node comes from mise or nvm, run `arakun server service install` from a shell
  where `node` works.
- **Secrets.** When an agent there needs a login, token or password, it asks with a
  private card (`request_secret`), as in the app; the app and the phone page show it, and
  what you type stays out of the session. It goes only over an encrypted connection: the
  relay, Tailscale or https. Over `--reach lan`, which is plain http, the card offers
  only Decline. A sandboxed agent there doesn't get the card yet.
- **Sandbox.** With `ARAKUN_SERVER_SANDBOX=1` in its environment, the server runs each
  folder's agents in the sandbox of Settings › Project › Sandbox agents (bubblewrap,
  Linux only): they can change the folder they work in, the repository's Git folder
  but not its config or hooks, their own sign-in and settings folders, caches and
  their own `/tmp`, and nothing else. Without it, agents run as before. The choice
  for each folder is kept in the server's `state.json` (`"sandbox": true` or `false`);
  a folder without one follows the other folders of its repository, so a new
  environment follows its project, and then the variable. Uploaded files and a
  continued session's conversation stay readable. A cloud environment sets it. In the app,
  Settings › Project shows **Sandbox agents on** the server for a project with folders
  there, and changes it for all of them. It shows on only when it is on for all of
  them, and can be changed only while the server is connected.
- **How devices reach it.** `serve --reach relay` (the default) dials out to the relay,
  so it works behind a firewall, and everything between the device and the server is
  end to end encrypted; `--relay <url>` names a relay of your own. It needs `login`
  (before or after it starts as a service), and lets in the devices signed in to the
  same account, with nothing to pair. `--reach tailscale`
  serves it at the machine's tailnet name over HTTPS; that takes the machine's HTTPS
  port on the tailnet, as the app's Phone tab on Tailscale does, so only one of the two
  can use it on a machine. `--reach lan` listens on every
  interface over plain HTTP (`--port`, 7474 unless told): nothing is encrypted, and
  whoever can watch that network can read what a device is let in with. Use it only on a
  network you trust, and Tailscale or the relay across networks. What `serve` is started
  with is kept for the next run.
- **What it keeps.** `~/.local/share/arakun/server/`, which only your user can read:
  `phone.json` (how it is reached, its relay identity, the paired devices, and the
  devices that came in through the relay, with no token), `account.json` (the account
  it is signed in to and the sign-in that lets it in to the relay; `logout` removes it),
  `state.json` (folders and sessions), `sessions/` (transcripts, saved as the agents
  work), `linked/` (the conversation of a session handed to another agent, as
  markdown that the new agent reads), `uploads/` (photos and files sent with prompts),
  `linear.json` (the Linear settings the app sent it: the switch, the mappings to its
  projects, the Linear key of each mapped workspace, and how many of its sessions
  work at once) and `linear-runs.json` (the
  issues from Linear it runs). `ARAKUN_SERVER_DIR` names another
  folder, for a second server on the machine. The app's own files are not touched: the
  app and a server can run side by side.
- **How long sessions stay.** A session stays until you remove it,
  unless `branches.remove_archived_sessions` in the data folder's `settings.json` is a
  number of days: 30, 90 or 365 in Settings › Branches › Remove archived sessions after,
  or any number when you edit the file by hand. Once a day the server then removes
  each session it lists that last ran that many days ago, with its transcript. A
  session stays when it is working, waiting for an answer, or open on a device.
  Linked notes stay, since a session that took over from one still reads it. Off by
  default.
- **The local socket.** The commands above reach the server over `server.sock` in
  that folder, which only your user can open. It is also what keeps a second server
  off the same folder.
- **Issues delegated in Linear.** A server takes the Linear teams and projects that
  the app's Linear tab maps to its projects (see the Linear section). It also offers the
  GitHub repositories of its projects for an issue nobody maps, and starts one picked
  in Linear for that issue only. It runs them as
  the app does: it reads the issue with the workspace's Linear key the app gave it,
  checks the mapping, makes a worktree on the issue's branch under
  `~/arakun-workspaces/` (or the folder `ARAKUN_WORKSPACES` names), and starts a session there with the project's agent that
  ends in a draft pull request. When the issue has an open pull request in the
  project's repository, the worktree is on its branch and the session pushes to it
  instead; this needs `gh` signed in on the server. A mention or a reply that starts
  with `fix comments`, `fix checks` or `update branch` works on that pull request
  instead of the issue, as in the app, and a reply of `ready` waits for its required
  checks and marks it ready for review, without a session. Reviews run in the app, not
  on a server yet: a `review` mention or reply, and a reply of `post` or `discard`, gets
  a line that says so. In a mention, `post` and `discard` are ordinary text. At most
  three run at once; the rest wait, and a reply to one that waits is kept for when it starts. Replies
  and stops from Linear reach the session (a reply that starts with `!` interrupts
  the turn), and the issue hears what it does. It needs the
  sign-in (`login`) and the relay. `linear-runs.json` in its folder holds the
  deliveries handled, each run, and the reports Linear has not taken yet (dropped
  after a day). A server that stops mid-session tells the issue when it starts again;
  a reply in Linear continues the session. Once a session is done, the server watches
  its pull request with `gh` and tells the issue when its required checks fail or a
  reviewer asks for changes, as the app does.
- **Automations.** A server runs the automations you put on it, with no app connected:
  choose it under **Runs on** in the editor of the app's Automations tab, or use
  `arakun automation add --on <server>`. The project needs a folder on that server.
  Schedules, moments, **Run now** and what happens on a pull request or a branch start
  one, and its steps are agents, commands and notices. A server can't watch CI, merge a
  pull request or see the sessions of your computer: an automation with one of those
  stays on your computer, and the editor says why. Schedules follow the server's clock
  and time zone. What waits for GitHub is asked about every two minutes and needs `gh`
  signed in on the server; with `ARAKUN_GITHUB=readonly` or `off` nothing is asked and
  the app says so. A command runs in the project's folder with the `ARAKUN_*` variables
  of its event; its exit code decides the step, and what it prints is not kept. A new
  environment is made under `~/arakun-workspaces/` without the project's setup script.
  The server keeps the environments of an automation's last five runs, and removes an
  older one only when nothing in it would be lost. Notices go to the connected app and
  to paired phones; with no app connected the last 20 wait for it. `automations.json`
  and `automation-runs.json` in the server's folder hold the automations and how their
  runs went.
  - **In the app** they are under their project, with the server's name. While the server
    can't be reached they stay there greyed, as they were last, and can't be changed.
    **Try again** connects at once. A server from before this version says that it needs
    an update.
  - **Moving one** to another computer saves it there before it goes from the first. Its
    history stays behind.
  - **Removing the server from the app** does not stop its automations: remove those, or
    turn them off, first.
  - **A cloud environment** runs none while it sleeps, and a schedule does not wake it.
- **A turn that is running when the server stops** is cut off. Its session is still
  there after a restart, and the next message picks it up. Follow-ups that were
  waiting behind that turn run first, then the new message.

## Keep it running

`service install` runs `serve --service` as a service: systemd on Linux, launchd on
macOS. It starts the server now, again after a crash, and at boot (Linux) or login
(macOS). On Linux it keeps running while nobody is logged in, so on a VPS you can
install it over SSH and log out. `quit` stops it until the next boot or login. A
binary you built yourself goes somewhere that stays first, not in `target/`
(`install -Dm755 target/release/arakun-server ~/.local/bin/arakun-server`).

```sh
arakun server login               # through the relay: sign in, before or after install
arakun server service install     # takes serve's flags: --reach, --port, --relay
arakun server pair                # where a device signs in (or a link), then log out if you like
arakun server service status      # installed, running, lingering, and how it is reached
arakun server service logs -f     # what it prints (journalctl, or server.log on macOS)
arakun server service uninstall   # stop it and remove the service; the data stays
```

- **What it writes.** `~/.config/systemd/user/arakun-server.service` on Linux,
  `/etc/systemd/system/arakun-server.service` when you run it as root, and
  `~/Library/LaunchAgents/dev.arakun.server.plist` on macOS. `service install --print`
  shows the file and installs nothing. Running `install` again rewrites the file and
  restarts the server.
- **Not signed in.** Through the relay, a service with no sign-in does not fail: it
  runs signed out, `install` ends by saying to run `arakun server login`, and the
  running server takes the sign-in with no restart. The same holds after `logout`, and
  for a service installed before servers signed in (its file has no `--service`, and a
  server with no terminal waits just the same): after updating, run
  `arakun server login` once, and nothing else.
- **Agents.** The service gets the `PATH` of the shell you install it from, so it finds
  the same agents. If you install an agent somewhere else later, run `install` again.
  It also keeps `ARAKUN_GITHUB=readonly` when that is set in that shell.
  It also keeps `XDG_DATA_HOME` and `ARAKUN_SERVER_DIR` when they are set, so it uses
  the folder the other commands look in.
- **Logged out (Linux).** As a normal user it turns on lingering
  (`loginctl enable-linger`) before it starts the unit: systemd then starts your
  services at boot and keeps them running after you log out. If that needs root, it
  prints the `sudo` command to run. It also works after `su - user` or `sudo -u user`,
  where `systemctl --user` usually cannot find the user's systemd.
- **As root.** Many VPSs only have root. There it installs a system unit that runs as
  root and starts once the network is up. Because it runs as root at every boot, the
  binary must be owned by root in folders only root can write to (`/usr/local/bin`,
  not a home folder), and only such folders are kept on its `PATH`. To run the agents
  as another user, log in as that user and install from there.
- **Logged out (macOS).** A user's launchd agent runs from login to logout, so a Mac
  that nobody sits at needs automatic login.
- **A second server.** With `ARAKUN_SERVER_DIR` set, the service is named after that
  folder (`arakun-server-<folder>`) and keeps the variable.
- **Windows** has no `service` command yet: start `arakun server serve --service` from
  Task Scheduler at logon.

Tried on Linux and macOS.

## Install on a machine without a display

**The server alone (Linux x86_64 and arm64):** for a machine with no display, such as a VPS, install
only `arakun-server`, the same server without the window:

```sh
curl -fsSL https://arakun.ai/install-server | sh
curl -fsSL https://arakun.ai/install | sh -s -- --server    # the same
```

It is the install script with `--server`: it checks the release the same way and installs
`~/.local/bin/arakun-server` (uninstall: `rm ~/.local/bin/arakun-server`). It also
installs what the server runs agents with, if it is missing: git and gh with the system's
package manager (as root, or with `sudo` that needs no password; otherwise it prints the
command to run), and Node.js 22 from nodejs.org in `~/.local/share/arakun/node`, linked
as `node`, `npm` and `npx` in `~/.local/bin`. Without Node, a new session fails as it
starts. When no `claude` is on the `PATH`, it installs Claude Code with
[its own installer](https://docs.anthropic.com/en/docs/claude-code/setup) in
`~/.local/bin/claude`; run `claude` once to sign in. `--no-tools` leaves all four to you. It takes `--version` too. Releases after v0.4.0 carry it. It does not update itself: run the line
again for a new release, then restart the service if it runs as one:
`systemctl --user restart arakun-server`. A server in another folder
(`ARAKUN_SERVER_DIR`) is the unit `arakun-server-<folder>`, and a service installed as
root needs `systemctl` without `--user`.

## Build it from source

`arakun-server` is the server built without the window. It needs none of the
system libraries above, only a C compiler, and the binary runs on a machine that has
no desktop installed:

```sh
cargo build --release --locked -p arakun-server
./target/release/arakun-server help
```

Build it on its own, as above. Built in the same command as the app, Cargo gives both
the same GPUI, with the display code in it. `arakun server login` needs no browser on
that machine either: you enter its code on another device. On Linux x86_64 and arm64 you can also install
the release build instead: `curl -fsSL https://arakun.ai/install-server | sh` (see
[above](#install-on-a-machine-without-a-display)).
