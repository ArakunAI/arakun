# Privacy

What Arakun hides on screen, what it sends, and what its cloud keeps for a cloud environment.

## Secrets in sessions

Keys, tokens, passwords and private keys an agent prints show as stars in a session: in
replies, your prompts, tool rows and command output, diffs, permission cards and
questions. A key keeps its first four characters (`sk-a****`), which say what it is.
Click a hidden secret to show it in that session's view until the view closes. Copying
text that holds one asks first: the copy button asks "Copy the secret too?" and copies
on a second click, and the selection menu offers "Copy as shown" or "Copy with secret".

Settings › Privacy › Hide secrets in sessions turns this off. The choice is kept in
[`settings.json`](storage-and-env.md#the-data-folder). Redacted mode hides more
(see below), and a click there shows nothing.

## Redacted mode

For streams, demos and screen sharing. `Ctrl+Shift+H`, the palette or Settings › Privacy
turns it on; a "Redacted" pill in the title bar shows it is on, and a click on it turns it
off. While it is on, Arakun hides:

- account emails and names: the Cloudflare, PostHog and Doop accounts, the Linear sign-ins, the claude.ai accounts
  behind CLIProxyAPI, your git name and email in the sidebar, Cloudflare's audit log;
- the phone's pairing QR code and code, its addresses and the names of paired phones
  ("Copy link" still copies the real link);
- the host Claude Code runs on, a server's pairing link, and IP addresses;
- in terminals, agent replies, tool output, tab titles, notifications and the Inbox:
  emails, values shaped like keys or tokens (`sk-…`, `ghp_…` and long random words keep
  their first four characters), the value after a name such as `API_KEY=` or `token:`,
  the word after `Bearer`, IPv4 addresses other than `127.0.0.1`, and your user name
  and the computer's name, as a shell prompt shows them (`you@laptop`).

It works on what it can recognize, so check a view before you share it: a secret that
looks like a plain word still shows. The choice is kept in
[`settings.json`](storage-and-env.md#the-data-folder), so it is still on after a restart.
`ARAKUN_REDACTED=1` turns it on for one run without changing that file.

## Recaps when you come back

When you come back to a session with unread turns, Arakun can ask an agent to recap
them (see [Recap when you come back](features.md#stay-in-the-loop)). It sends that
agent's CLI the last 12,000 characters of those turns: your prompts, the agent's
replies, the plan, errors and the titles of the tools it ran, never thoughts or tool
output. Secrets are replaced with `[secret]` first. The CLI runs once, in an empty
folder, with its tools turned off.

Which agent reads them follows Settings › Branches: the agent picked there to name
branches, for every session; with naming off or following the session, only the
session's own agent, and only when that is Claude Code or Droid, so the turns reach no
other service. Other agents' sessions get no recap. Settings › General › Recap when you
come back turns it off; the choice is kept in
[`settings.json`](storage-and-env.md#the-data-folder).

## Agents in browser tabs

Agents drive pages on localhost and only read the others. Settings › Privacy › Agents
drive any web page lets them click, type and run scripts in any browser tab too, with the
accounts you are signed in to there. It is off by default and kept in
[`settings.json`](storage-and-env.md#the-data-folder).

## Models that name and sum up

Three features ask a model one question on their own: naming a new environment's
branch after its first prompt (Settings › Branches), Write with AI in the Create pull
request and Commit dialogs, and the headline under each session's row (Settings ›
Appearance › Session headlines). Each runs the agent's CLI once, in an empty folder,
with as few tools as the CLI allows, or asks Workers AI with no tools, and takes
secrets out of the text first.

- **Branch names** send the first prompt (up to 4,000 characters) to the agent picked
  in Settings, or by default to the session's own agent when it is Claude Code or
  Droid.
- **Write with AI** sends the branch's commits and diff to the session's own agent,
  only when you press it.
- **Headlines** send the last prompt and reply of a turn (up to 1,500 and 3,000
  characters) to the session's own agent, only for Claude Code (with `haiku`) and
  Workers AI, and only when the reply is longer than a line. The other agents' rows
  show the reply's first line, and nothing is sent. Turning headlines off stops these
  calls.

## The ACP registry

Once a day Arakun fetches the list of agents in the ACP registry from
`cdn.agentclientprotocol.com`, and once the icon of each agent in it. These are plain
downloads that send nothing about you beyond what any download does (your IP address
and Arakun's version in the user agent). When you start a session with a registry agent, npm downloads that
agent's package from the npm registry.

A key you type to sign in to a registry agent is kept in your system keyring (or,
with no keyring, the private file Arakun keeps its secrets in), under an entry for
that agent. Arakun sets it only in that agent's environment when it starts, never in
another agent's or its own.

## GitHub

Arakun reads GitHub through the GitHub CLI's own sign-in and keeps no token for it.
To tell you when the GitHub CLI and your Arakun account are signed in as different
GitHub users, Arakun asks `gh api user` for your login when it checks the GitHub CLI.
The call goes to GitHub through `gh` only, and the login stays on your computer.

## Automations

What an [automation](automations.md) does, with its prompts and commands, and the runs in
its History are in two files on the computer it was made on, `automations.json` and
`automation-runs.json`. A run started by an event keeps one line about it, such as
"#412 opened".

An agent step sends its prompt to that agent's service, as any session does. When
something on GitHub or a session started the run, the repository, number, title, branch,
address and commit it is about go with the prompt.

A sentence for an automation is read on your computer. When Arakun can't read it, it
offers to ask Claude. Only when you press `Enter` on that offer does it send the sentence,
the titles of up to 40 sessions, with secrets taken out of the titles, and your local time
to Anthropic through Claude Code.

Automations that wait for something on GitHub read it through the GitHub CLI, only while
they are on ([what GitHub is asked](automations.md#what-github-is-asked)).

## Linear

With "Let Linear start sessions on this computer" on, Arakun's server keeps, for each
of your computers, the Linear teams and projects it takes and the GitHub repositories
of its projects (`owner/name` only, never a folder). It offers those names in Linear
when no computer takes an issue, so you can pick where it runs. They are kept with
the routes, never logged, and go when you turn the switch off or unlink the
workspace. See the Linear section of [features](features.md) for all that is sent.

## Usage and crash reports

Arakun sends nothing until you say so. On first launch it asks whether to send crash
reports and anonymous usage counts to Arakun's PostHog project, so we can see what
breaks and what gets used: as a step of the setup, or in a dialog when you skip the
setup or already have a project. Settings › Privacy has a switch for crash reports and
one for usage counts, and a button for feedback:

- **Crash reports:** a panic's message and stack trace. When an agent stops with an
  error: the agent's name and version number, a fixed category such as "rate
  limited" or "not signed in", the step that failed (such as starting the agent or
  a turn), the agent's error code or exit code, and whether the session's folder
  still exists. Never the error's text. With usage counts off, a crash report goes
  under an id that lasts for one launch, not the install's random id, so reports
  can't be linked to each other or to your install. With usage counts on, it also
  carries the install's id, an id for this launch that its usage counts share, how
  long Arakun had been open, the OS version, Arakun's language and the names of the
  last ten usage events before it (such as "session started"), never their details.
- **Usage counts:** app launched, app quit (with the minutes it was open), setup
  finished (whether you added a project or skipped, and the step you were on),
  session started (with the agent), agent turn finished (with the agent, how it
  stopped and how many seconds it took), project added, environment created, a
  built-in view opened (with its name) and a browser tab opened.
- **Daily usage:** one event per day with how often features were used that day,
  counted on your computer. It has the day (a date, no time) and a number for each
  of these that was used:
  - `palette_command:<action>` and `shortcut:<action>`: an action run from the
    palette or by its keys, by Arakun's name for the action (such as
    `new-terminal`), never what it ran on;
  - `setting_changed:<setting>`: a switch in Settings turned on or off, by the
    setting's name (such as `set-island`), never whether it went on or off;
  - `terminal_opened`, `worktree_created`, `linear_session_started`,
    `cloud_environment_woken`, `phone_connected`, `artifact_opened`,
    `canvas_opened`, `session_resumed` and `subagent_started`.

  A day has at most 200 of these; past that, or for a name that isn't a plain
  one, uses count as `other`. A day's counts go on the first launch or date change
  (UTC) after it, never one action or its time.
- **Feature first used:** once per install, the first time you use Linear, a cloud
  environment, a phone, a server, the PostHog tab or the Cloudflare tab, one event
  with that feature's name (`linear`, `cloud_environment`, `phone`, `server`,
  `posthog`, `cloudflare`).
- **Where the install came from**, once, on the first launch: the site of the page
  you downloaded Arakun from (such as `t.co`) and the `utm_source`, `utm_medium` and
  `utm_campaign` of its link, never the rest of the link. Arakun reads them from the
  note your OS keeps on a download: the quarantine record on macOS, the Mark of the
  Web on Windows, and on Linux the tags your browser put on the file you run or on
  the newest `arakun-…-linux-….tar.gz` in `~/Downloads`. When the note doesn't say,
  the setup asks where you heard about Arakun; the answer you pick, if any, is sent.
- **Feedback:** what you write when you press Send on a feedback form or after an
  agent error or a crash. Help in the sidebar opens the form, set to a bug or a
  feature request if you pick one, and links to the [docs](https://arakun.ai/docs). It is sent even with crash reports and usage counts off,
  because pressing Send is your yes. An agent can also send feedback with
  `arakun feedback`, but only with usage counts on, and you get a notice with the
  full text in the Inbox. Surveys made in PostHog show up only with usage counts on,
  at most once per launch. Arakun fetches them from PostHog only with usage counts
  on, in an anonymous request with the project token and no id. With usage counts
  off, the feedback forms use the questions built into Arakun. Feedback other than
  a support question (a bug, feature request, UX note or anything else) also goes
  to the team's Linear, through
  Arakun's cloud, as a customer request. Its issue has the text without paths,
  links, keys or emails, and may become a public GitHub issue. Your text as you
  wrote it and your email stay in Linear. If that fails, the answer still
  arrives in PostHog.

Each event carries Arakun's version, the OS and the CPU architecture. On first launch,
what happens before you answer the question waits in memory: it is sent if you turn
usage counts on, and dropped if you don't. Arakun never
sends prompts, replies or file contents. A panic's message is the one text that is
sent: before it leaves your machine, Arakun replaces your home folder with `~` and
removes paths, links, emails and anything shaped like a key or token. Its other words
are sent as they are, so a crash message can still name something it was working on. Usage counts, and crash reports sent while they are on, carry a random id kept in
`telemetry-id` in Arakun's data folder (`~/.local/share/arakun` on Linux and macOS,
`%LOCALAPPDATA%\arakun` on Windows); it is not tied to any account, PostHog makes no
person profile from it and no location from your IP, and deleting the file starts a
new one. Your answer is kept in `telemetry.json` in the same folder. The day's
counts and the features whose first use was sent are kept in
`telemetry-counts.json` there, only while usage counts are on: turning them off
deletes it.

Settings › Privacy › What Arakun sent lists the newest 200 events this computer
sent, crash reports included, each as it was sent: its name, its time and every
property. Arakun keeps them in `telemetry-sent.jsonl` in the same folder, only for
you to read; Open File opens it. It keeps about the last 256 KB, and an event goes
in only once PostHog has taken it.

Whatever you answer, Arakun writes each panic to `crash.log` in the same folder: when it
happened, the version, the thread, the message (cleaned the same way) and the stack
trace. That file stays on your machine; attach it when you report a crash. It keeps the
most recent panics, up to about 256 KB. A panic in background work no longer closes
Arakun: what was running shows an error, and the log says "Arakun carried on".

The iOS and Android app asks once, after you sign in, whether to send crash reports to
the same PostHog project; Settings in the app changes the answer, which stays on the
phone. A report has the crash's type, its message without links, paths, emails or
tokens, the stack trace, the app's version, the system and its version, and the device
model. The app sends no usage counts, screens, taps or sessions, and never a prompt,
a message or code. PostHog makes no person profile and no location from it. Development builds
send nothing.

`DO_NOT_TRACK=1` or `ARAKUN_TELEMETRY=0` turn both off, block all feedback and skip the question;
`ARAKUN_TELEMETRY=1` turns both on. Debug builds send nothing unless
`ARAKUN_TELEMETRY=1` is set, and the test Arakun of `arakun dev` never does. A build
made with `ARAKUN_POSTHOG_KEY=` (empty) sends nothing at all.

## Automations on the phone

Your phone and the app in a browser can show each computer's automations. The computer
sends them only while such a device has them open, sealed end to end like sessions: an
automation's name, what starts it, its project, the computer's name, whether it is on,
whether it waits for GitHub or why it never runs, the number of the pull request it
would merge, and its runs: how each went, why one failed or was skipped, when, what
started it (with a pull request's number, or a branch) and the session it started. What
the steps say, the prompts, commands and notice texts, is not in these lists, and is
taken out of a reason that quotes it. The app keeps the lists in memory only. It sends
back that you turned an automation on or off, or ran it.

The one exception is the card that asks whether an agent may add, change or remove an
automation, or run one that merges. In the open session it holds the prompts and commands
in full, so you can read what you allow. The sessions list, notices, widgets and watches
get one line: who asks, and the automation's name.

When a run fails, the computer sends a notice with the automation's name and the reason.
It goes the way a session's notice does: through Arakun's push service and Apple or
Google, or your browser's push service, sealed so only your device can read it.

## Automations on a server

An automation you put on a server is sent to that server, which is yours: its name, what
starts it, its prompts, commands and notice texts, and the folder it works in. It goes
over the connection the app has with the server, sealed end to end as sessions are, and
the server keeps it in its own data folder. The server sends back its list and how the
runs went. The app keeps the last copy in `servers-automations.json` in its data folder,
which only your user can read, so it can show them while the server is away. The copy
goes when you remove the server from the app. What is on this computer is not sent to a
server.

The server's notices about them go to the app over the same connection, and to your
phone the way described above. When a step of such an automation shows a notice, the text
you wrote for it goes with it: that is what the notice says.

## Watches

The Apple Watch and Wear OS apps get everything from the iOS or Android app on the
phone they are paired with, never from the relay or the computer. The phone sends the
watch what it shows: the computer's name, the sessions' titles, projects, states and
questions, an open session's last 30 entries as plain text, the projects a session
can start in, and, once you open the list of computers there, your computers' names
and whether each is online. They go over the link Apple or Google keeps between the
phone and the watch, which those systems encrypt.

The watch keeps only the last list and the session it has open, and forgets both when
the phone signs out. No secret a session asks for, push key or sign-in reaches the
watch: a secret is named there and answered on the phone. Prompts and answers you give
on the watch, a session you start there and a computer you pick there go back through
the phone, as if you had done it there.

## Widgets

The iPhone's Home and Lock Screen widgets and Android's home screen widget show the
sessions that need you. The app keeps what they show on the phone, where the widgets
can read it (on Android, in the app's own storage): the computer's name
and the sessions' titles, projects, states and what they ask. A notice updates it when
it arrives. Nothing is sent anywhere for a widget, and the list is erased when you
sign out. A widget on the Lock Screen shows a session's title and what it asks there;
iOS hides both while the phone is locked if you have turned that on for the Lock Screen.

## Live Activity

On an iPhone, sessions at work show in a Live Activity on the Lock Screen and in the
Dynamic Island. It starts when you have the app open while a session works, for the
computer you opened last. That computer then sends each change: one session's title,
its state, when its turn started, what it asks, and how many more work or wait.

It goes the way a notification does, through Arakun's push service and Apple, sealed so
only your phone can read it. Those two learn that an update came, when, how urgent it
is, and whether it was the last one. The keys that open an update are made for the
Live Activity only. They are kept where the app's widgets can read them, not in the
Keychain, because iOS keeps the Keychain closed while it draws one.

The title and what a session asks show on the Lock Screen; iOS hides both while the
phone is locked if you have turned that on for the Lock Screen. Turn the Live Activity
off under Notifications in the app's Settings. Signing out ends it and erases its keys.

## Checkpoints

When a turn starts and ends, Arakun keeps the files of the environment in the
repository's `.git` folder on the computer the agent runs on
([Checkpoints](features.md#checkpoints)). A checkpoint holds every file git does not
ignore, so a secret in a file you did not ignore is in it. Checkpoints are never
pushed and never leave that computer. They are deleted after 14 days, or right away
with `git update-ref -d <ref>`; `"checkpoints": false` under `general` in
`settings.json` stops new ones.

## Authorship

For a commit made in an environment, Arakun writes a git note under `refs/notes/ai`
in the repository that says who wrote each added line
([Authorship](features.md#authorship)). The note holds line numbers, the agent's
name, its model, the id of the session and your git name and email as your commits
have them. It holds no messages. Notes are not pushed: they stay in the repository
on the computer the agent runs on, until you run `arakun vcs share on` in a
repository. From then on a push from Arakun sends that repository's notes to the
remote you push to, where everyone who can read the repository can read them, and
`arakun vcs share off` stops it (notes already sent stay on the remote). `git update-ref -d refs/notes/ai` deletes them
all; `"checkpoints": false` stops new ones.

## Keychain

Settings › Keychain keeps secrets for your account. Your device encrypts them before
they leave it, with a key that only your approved devices and your recovery code can
open. Arakun's cloud keeps the result and cannot read it: not the values, and not the
names, hosts or variables of the secrets.

What Arakun's cloud can read is each device's name, its public keys, when it asked to
join and whether it is approved, and when the keychain last changed. All of it is kept
until you delete the keychain or your account. Your computer keeps its own keys in the
keyring, and the last encrypted copy in a file. Your phone keeps only its keys, in the
Keychain on iOS or the Keystore on Android, where no backup takes them.

A cloud environment is different, because its requests are sent while your devices are
off. When you make one in Arakun, or unlock it, your device gives it the secrets you
chose for it. Arakun's
cloud can read those until you take them back or remove the environment. It keeps the
values encrypted under a key of its own, and their names, variables and hosts as they
are. It puts a value in a request on its way to one of the secret's hosts. The agents
and the disk have only a stand-in.

When an environment loses its secrets with its disk and none of your devices gives them
back, the cloud can tell your phone, if notifications are on there. For that it keeps
your phone's address at Apple or Google, and a public key it seals the notice with, until
you turn notifications off or sign out. Apple and Google learn that a notice came, not
which environment it names.

## Shared artifacts

An artifact you share by link is on Arakun's servers until you stop sharing it. Anyone
with the link can open it. Our admin panel does not list what people share: it shows an
artifact, with its title, link and account, only after someone reports it.

**Report** above a shared artifact sends the reason and the note you type, if any. It needs
no account, and Arakun does not keep who sent it. Reports are deleted with the artifact.

## Phone app betas

When you sign up for the iOS or Android beta, Arakun keeps the email you give and what
GitHub's public profile says about your account, for the person who decides. If you are
admitted to the iOS beta, your email goes to Apple, which adds you to the app's testers
in TestFlight and sends you the invite. If you are taken off the beta later, you are
removed from those testers. Deleting your Arakun account deletes the sign-up here but
does not take you out of TestFlight: choose **Stop Testing** in the TestFlight app for that.

## Cloud environments

<!--
DRAFT. A person approves this section before it ships (#2129). Its version is
the one of the terms (docs/cloud-terms.md): change both together.
-->

What Arakun's cloud keeps when you use a cloud environment, and for how long. The
[terms for cloud environments](cloud-terms.md) say what you may use one for. You
agree to both when you ask for access. Cloudflare runs the service and the
machines; GitHub signs you in.

- **Your account:** your GitHub login and ID, the email your GitHub account gives
  as its main one (or the one you sign in with), when you were last seen, your
  plan, and the names of your cloud environments. A block or a stop of your cloud
  environments is kept with the reason the people who run the service gave. Kept
  until the account is deleted.
- **Your request for access:** what you wrote about what you would use it for,
  when you asked, what GitHub's public profile said then (your login, when the
  GitHub account was made, and how many public repositories, followers and
  following it had), the version of the terms you agreed to, and the decision.
  A new request writes over the old one. Kept until the account is deleted. The
  people who run the service hear of a new request in a Discord channel: your
  login, account number, GitHub account age, public repositories and followers.
  Never your email or what you wrote.
- **The disk:** everything you and your agents put on it, such as clones,
  sessions and files. It lives at Cloudflare. When a cloud environment sleeps,
  Cloudflare saves its disk as a snapshot, and keeps it for 30 days. A disk that
  sleeps for 30 days is gone. Arakun's cloud has no route that reads your files.
- **A copy of your files:** each time a cloud environment sleeps, its work folder and
  the agents' home folder are copied to Arakun's storage at Cloudflare (R2), so a new
  system or a lost disk does not lose your work. The copy before is deleted. Left out
  are the folders a tool makes again, such as `node_modules`, and the places where
  tools keep sign-ins and keys in the home folder. A secret in a file of your project,
  such as `.env`, is in the copy. Kept until you remove the cloud environment.
- **Checkpoints:** a copy of the same files that you keep under a name, and the one
  Arakun keeps of the files from before your last restore. Kept until you remove the
  checkpoint or the cloud environment. A cloud environment made from a checkpoint has a
  copy of its own.
- **Model credentials:** an API key you give is kept encrypted, and no route gives
  it back. An Anthropic or OpenAI key stays out of the cloud environment: Arakun's
  server adds it to requests on their way to that provider. Bedrock and Vertex
  credentials do go in, and so does every key until the environment runs Arakun
  0.49 or later. A sign-in to your plan stays on the disk, and a snapshot holds it only
  encrypted, under a key kept apart from the snapshot. A GitHub token for one of
  your repositories is made for a push or a fetch, lasts an hour, and is kept
  only in memory.
- **GitHub:** the number GitHub gave your install of the Arakun Cloud app, when you
  connected it on an organization from the setup of a cloud environment. Kept until
  Arakun finds it removed on GitHub, or the account is deleted.
- **Hours used:** how long your cloud environments were awake each month, counted
  at the size they ran at. Kept until the account is deleted.
- **What the people who run the service did:** a grant, a decline, a stop or a
  block, with who did it and when. This record is kept, also after the account is
  deleted.
- **Hosts reached:** the names of the hosts each cloud environment reached on the
  web, by day, kept 30 days. Not the addresses of pages, and nothing of what was
  sent or received.
- **Previews:** when you open a web server that runs in a cloud environment, its
  pages pass through Arakun's cloud, which does not keep them. A cookie in your
  browser opens that preview for 12 hours. Arakun keeps a hash of it, the port and
  which sign-in asked. These go when you next open a preview after they end, or when
  you remove the cloud environment.

**Removing a cloud environment** stops it and deletes its record, its keys, its
model credentials and the copy of its files at once. Its last snapshot stays at Cloudflare for up to
30 days, because Cloudflare gives no way to delete one. Nothing in Arakun points
to it after the removal, and the plan sign-in in it stays encrypted under a key
that is gone.

**Deleting your account** removes it at once, with no way back: its sign-in
methods, sessions, devices, computers, cloud environments, shared artifacts, every
team where you are the only member, and every record about it. A snapshot of a cloud
environment stays at Cloudflare for up to 30 days, as above. A team with other
members stays, so you leave it, hand it over or delete it first. Our record of what
we changed on the account stays. **A copy of your data** is everything above that
Arakun keeps about the account, as one file; a shared artifact is in it as its link,
and team messages are not in it, because Arakun cannot read them. Until the app has both (#897), write to
<support@arakun.ai> and we do it for you.
