# Command line

While Arakun is running, `arakun <command>` acts on the environment of the current
directory, over a local control socket (`$XDG_RUNTIME_DIR/arakun/control.sock`, or
`%LOCALAPPDATA%\arakun\control.sock` on Windows). Terminals and agents started by Arakun
get `ARAKUN_SOCKET` and `arakun` on their `PATH`, and the agents get a note in their
system prompt about it (Settings › General › Agents › Notes to agents, or
`ARAKUN_AGENT_HINT=off`, removes it).

One Arakun runs per state. `arakun` started again brings the running window up and
exits (`arakun <dir>` adds the project there), since two windows on one state would
save over each other and run the same automations twice. The running one holds
`state.json.lock` next to `state.json`; an Arakun with its own `ARAKUN_STATE`, such as
`arakun dev`, has its own lock and runs beside it. It also has its own socket and
`arakun` command next to that state file (`dev.sock` and `dev.runtime/bin/arakun` for a
`dev.json`), so the command line of the daily Arakun keeps reaching the daily Arakun.

Only `arakun` alone and `arakun <dir>` start the app. A word or flag it doesn't know,
such as a typo, prints an error and exits with code 2 (`arakun --help` lists the
commands).

`-h` or `--help` after a command prints its usage and runs nothing. A flag the command
doesn't take prints an error and exits with code 2. Both count only before the
payload, the prompt, message or command line a command passes on, so
`arakun run make --help` runs `make --help`. A payload that starts with a dash needs
`--` before it: `arakun notify -- -1 test failed`.

In a script, use `--json` where a command has it: [JSON output](json-output.md) lists the
fields each one prints, which stay the same within a major version.

To open the palette from any app, bind `arakun palette` to a global key in your
desktop. On Hyprland, for example: `bind = SUPER, K, exec, arakun palette`.

`arakun run` takes `--ready <text>`, `--port <n>` and `--timeout <s>` before the
command, and `arakun logs` takes `-n <lines>` and `--until <text>`; both fail with the
tail of the output if the command exits or times out first.

Agents use it most. These are the commands an agent reaches for in a session:

```sh
arakun browse -s localhost:3000   # open a page in the side pane
arakun run --port 5173 npm run dev   # new terminal; wait until the port answers
arakun logs 2 --until compiled    # wait until terminal 2 prints "compiled"
arakun check                      # run the project check here
arakun page screenshot            # PNG of the environment's browser tab
arakun shrink -- cargo test       # run it and print a summary; the whole output goes to a file
arakun mem search <words>         # search what agents remember about this project
arakun agent start --agent claude fix the build   # a session in the window; prints its id
arakun github draft o/r#12 --verdict approve --head <sha> --body-file - < review.md
```

[actions.md](actions.md) lists every action in the window, what it takes and whether a
command needs a person's approval to run it.

`arakun agent start` is the one way to start an agent: in the window by default,
`--headless` in a process of its own (the same as `arakun agent run`), or `--server` on
the Arakun server running on this machine (the same as `arakun server new`). `--agent`
picks the agent (`claude`, `opencode` or `workers-ai`; on the server, any it runs).
`arakun agent new` is `agent start` in the window, with the agent picked by its model.
From a bot, a start that names neither runs on the bot's own agent, model and reasoning.
A session started this way from an agent's shell in the window remembers the session it
was started from (its `ARAKUN_SESSION`) as its opener. The sidebar folds it under that
session instead of listing it in Needs you, and the Chief tab reads it; see
[Sessions an agent starts](features.md#workspace). A sandboxed session runs
`arakun agent` only while it leads a swarm, and only for its own workers; see
[Sandboxed agents](headless.md#sandboxed-agents).

The [server](server.md) has its own commands under `arakun server` (`arakun server help`),
and arakun-pilot's are in [github-pilot.md](github-pilot.md).

`arakun bot` (experimental, in builds with the `bots` feature) keeps bots and their items:
`ls`, `show`, `create`, `set`, `on`, `off`, `delete`, and `item add`, `list`, `show`, `set`, `comment`, `answer`, `decided`, `link`,
`done`, `cancel` and `snooze` (`arakun bot help` prints the forms). A question can say what
each option does and quote what it is about: `item set 12 --ask "Which one?" --option
"The docs => I leave the code" --quote "docs/prices.md => Half a cent rounds up"`.
`automation create`,
`list`, `show`, `update`, `on`, `off`, `delete`, `run`, `runs` and `cancel` set up what it
does on a schedule, on a GitHub event or once by a deadline, and `watch-pr
<owner/repo#n>` wakes it on the next thing that happens to one pull request; they run
while Arakun is open, and `limit <n>` caps how many start on their own in a day (20).
`memory` lists what the bot wrote in its memory lately, and `memory undo <n>` takes one
of those back. It works on the files
in the `bots` folder ([Storage](storage-and-env.md)), so it needs no running Arakun. A
session a bot started has `ARAKUN_BOT` set and its changes count as the bot's; elsewhere
`--bot <name>` says which bot, and the changes count as yours. `arakun bot chat [--new]
[<prompt>]` is the one that needs the window: it opens the bot's Home Chat (`--new`
starts a fresh one) and sends `<prompt>` there. While Settings › Bots › **Use bots** is
off, every command but `help` is refused. The bot's folder shows as a space named
after the bot, and its sessions run there. Typing `/new` in one of them also starts a
fresh Home Chat.

`arakun bot group new <name> --leader <bot> --member <bot>…` makes a group: you talk only
with the leader, which gives the others work with `arakun bot give <member> "<what to do>"`
and gets what each one says at the end. `group` shows who does what, `group stop <n>`
stops a task, and `group set` and `group delete` change it or undo it; the bots stay. A
bot is in one group at most. Each keeps its own permissions, and what a member may not
do alone asks you in the leader's tasks. One request of yours takes at most 12 pieces of
work (`group set <name> --max-work <n>`). While Arakun is closed, nothing is sent.

`create` and `set` take `--for <what it's for>`, `--repo <owner/name>[=<folder>]` for the
repositories it works on, `--agent <id>` and `--autonomy`, what it may do alone: `tell`
(nothing), `ask` (the default: it works here and asks before anything leaves this
computer), `own` (asks only to merge or delete), or a level (`never`, `ask`, `alone`) for
each of `code`, `push`, `comment`, `open`, `merge` and `delete`, as in
`push=alone,comment=ask`. Only the person can create, change, turn off or delete a bot;
in a bot's own sessions these commands are refused.

Arakun holds a bot's sessions, and the sessions they start, to that choice: a `git push`
to a remote, a `gh` command that changes something on GitHub, and the `arakun` commands
that would do it for them pass, wait as a question in the bot's tasks, or are refused. On
a yes, Arakun runs exactly what was asked. This covers an agent that works the usual way;
it is not a sandbox. A program written to get around it can, and so can a push to an
address that a `pushInsteadOf` rule in your own Git configuration already rewrites.

A bot uses no service but GitHub until you connect it, here or in its settings ›
Connections. `arakun bot services` lists what there is, with the tools that only read and
the ones that ask:

- **Linear**, once Arakun has your key. It works with any agent.
- **Services you signed in to in Arakun.** `arakun bot services add notion` opens the
  service's page in your browser; it also takes the address of any MCP server reached over
  the network, and `--key-stdin` reads a key for one that has no such sign-in. You sign in
  once for all your bots. The sign-in stays in the system's keyring, Arakun makes the
  calls, and the agent never sees it. They work in bots on Claude Code, Codex, OpenCode
  and Droid. `services remove <name>` signs out and takes it from every bot.
- **Those of your Claude Code**: its MCP servers and your claude.ai connectors, only for
  bots on Claude Code.

`--connect <service>` lets the bot read there and ask you before anything else,
`--connect <service>=read` lets it only read, and `--disconnect <service>` takes it away.
A tool that doesn't say it only reads counts as one that asks. In a bot's sessions those
four agents start without the MCP servers and plugins you or the project gave them, so a
bot can't reach a service around Arakun; nothing in their own settings is changed. Other
agents keep the ones they have, and Arakun does not hold those back.

`arakun doctor` needs no running Arakun. It checks what Arakun and its agents need on
this computer: each agent and its sign-in, Node.js and `npm`, `git`, `gh` and its sign-in,
and on Linux `bwrap`, the desktop and a Vulkan driver, and whether browser tabs can start
(on Ubuntu 23.10 and later they need an [AppArmor profile](browser.md#browser-tabs-on-ubuntu)).
Each line says ok, warn, FAIL or `-` (an agent you have not installed), with the command
that fixes it below. It exits with 1 only when no agent can run a session. It reads no
secret, only whether a sign-in is there.

## Automations

`arakun automation` lists, runs, adds and changes the automations of the project the
current folder is in. [Automations](automations.md) says what they are, what starts them
and where they run.

```sh
arakun automation list
arakun automation add --name "Morning brief" --days mon,tue,wed,thu,fri --at 09:00 \
  --agent claude --prompt "List the pull requests that wait on me."
arakun automation add --name "Merge 418" --when checks-pass --pr 418 --merge
arakun automation edit "Morning brief" --at 08:30
arakun automation run Tests --wait   # exit code 0 done, 1 failed, 2 skipped
arakun automation run "Look over" --pr 418
```

- **Which one.** By its id or its whole name. When several have that name, the command
  lists them with their ids and projects and changes nothing.
- **Steps** (`--agent`, `--run`, `--notice`, `--merge`) run in the order given. In
  `edit`, the steps given replace all of its steps.
- **When.** `--at` alone is a moment: `09:00` (the next one), `"tomorrow 09:00"`,
  `"mon 09:00"` or `"2027-01-31 09:00"`. With `--days` or `--monthly` it is their time.
  In `edit`, `--at 08:30` alone gives a schedule another time. `--when checks-pass` and
  `merged` need `--pr`, and `ci-fails` needs `--branch`.
- **Where.** `--in` takes `main`, `new` (a new environment each time), `pull` (the pull
  request's environment) or the name of an environment; without it, the main checkout.
- **On which computer.** `--on <server>` puts it on a paired server, by the name the app
  gives it, and `--on this-computer` takes it back; with `edit` it moves. The server runs
  it with no window open. The project needs a folder there, and `--in` takes the server's
  environments then. `list` and `show` say where one runs: the id of one on a server has
  the server's name in front, as in `build-box:7`, and the other commands take it that
  way. They need the server to be connected; `list`, `show` and `history` print what it
  said last, and the first two say so when it can't be reached. When two paired servers
  share a name, `list` prints the server's id in its place, as in `3fa1b2c4d5e6:7`. The
  other commands and `--on` take a server's id wherever they take its name.
- **What `run` runs on.** An automation that starts when any pull request is opened, or
  when checks fail on yours, needs `--pr`. One about a branch takes the branch's newest
  commit, or its last failed CI run. Its steps get the same facts as when it starts by
  itself. When GitHub has no such pull request, commit or failed run, nothing runs and
  the exit code is 1.
- **Exit codes of `run`.** With `--wait` it returns when the run ended: 0 done, 1 failed
  or stopped, 2 skipped. A run in line is waited for too, and so is one that waits on
  you; stderr says which. Without `--wait` it is 0 once the run started or got in line,
  and 2 when it was skipped at once. 3 when you didn't allow a run that merges.
- **From a session**, `add`, `edit`, `remove`, `on` and `off` show a card there with
  everything the automation would do. The command waits up to 10 minutes for the
  answer, also after the agent's turn ends, and saves nothing before you allow it. Stop
  and a new message take the card away. It exits with 3 when it wasn't allowed. In your
  own terminal there is no card.
- **A run from a session** follows the rules of one that starts by itself: it skips a
  pull request from a fork, and counts toward the [six an hour](automations.md#limits). It
  is refused, with exit code 1, while the automation is off or when that automation
  started the session. An automation that merges first shows the card "Merge #64
  now?" there, as it doesn't wait for the checks, and exits with 3 when it wasn't
  allowed. `arakun action run run-automation` does the same. One on a server skips a
  fork's pull request too; it has no such card, as a server merges nothing.
- **A sandboxed agent** can only run `list`, `show` and `history`.

## Every command

This is what `arakun help` prints; `arakun <command> --help` prints the forms of one.

<!-- cli: begin; written from core/src/cli.rs -->

```text
arakun — command line for the running arakun window

Usage:
  arakun                       start arakun, or bring up the one running
  arakun --version             print the version (needs no running Arakun)
  arakun <dir> | add [dir]     add a project (or switch to it) and show it;
                               starts Arakun when it is not running
  arakun browse [-s | -b] <url>
                               open a browser tab (a path opens as file://); -b
                               adds it without switching to it
  arakun open [-s] <file[:N]>  open a file tab, at line N
  arakun palette               bring the window up with Ctrl+K open (bind it to
                               a global key, such as Super+K)
  arakun run [--ready <text>] [--port <n>] [--timeout <secs>] [--] <command…>
                               run a command in a new terminal of the dock; with
                               --ready, --port or both, wait until its output
                               shows the text (any case) and the port answers,
                               and fail with its output if it exits first or is
                               not up after --timeout seconds (default 60)
  arakun logs [-n N] [term]    print a dock terminal's last N lines (200), by
                               its number or a word of its title; lists them
                               when that is unclear
  arakun logs [term] --until <text> [--timeout <secs>]
                               wait until the terminal prints the text (any
                               case) after this call, and print what it printed;
                               fail if it is not there after --timeout (60 s)
  arakun check                 run the project's check command here, as arakun
                               does after agent turns that edit files
  arakun check --set <command…>
                               make it the project's check command
  arakun shrink [--] <command…>
                               run a command and print a summary of its output
                               (failures of a test run, a log's repeated lines
                               collapsed, JSON's outline); the whole output goes
                               to a file it names. Needs no running Arakun
  arakun rename <branch>       rename this environment's branch (not yet
                               pushed); its folder stays where it is
  arakun notify [--] <message…>
                               send a desktop notification
  arakun feedback --kind <bug|feature|ux|other> <text…|->
                               tell the Arakun team about a problem or a missing
                               feature in Arakun itself (up to 4000 characters;
                               - reads stdin; needs usage telemetry on)
  arakun notices [--unseen]    the notices Arakun has shown, newest first
  arakun clean [--yes] [--no-build-output] [--all] [--json] [<path or branch>…]
                               list the environments and leftover folders that
                               can go, why the others stay, and the space it
                               frees. --yes removes them and frees the build
                               output of environments unused for 3 days or named
                               here; --no-build-output leaves build output
                               alone; --all prints every kept one; a path,
                               folder name or branch limits it to those. Exits 1
                               when --yes could not remove something, or keeps
                               one named here
  arakun ls [--json]           list projects, environments and their sessions;
                               --json prints them as JSON, adding the ids of
                               each environment's tabs and panes
  arakun action ls [--json] [words…]
                               list what the window can do, as shortcuts, the
                               palette and buttons do it: each action's name,
                               what it does, its arguments and whether it needs
                               a person's approval; words pick the actions that
                               have them. Needs no running Arakun
  arakun action run <name> [--env <env>] [--<arg> <value>]… [--json]
                               run an action by its name with its arguments, in
                               the environment --env names (its folder or
                               project/env) or this one; exits 2 for an unknown
                               action or argument and 3 when it needs a person's
                               approval, which only the window gives for now
  arakun marketplace remove <plugin|skill|widget|server> <name>
                            [--scope user|project|local]
                               remove a Claude Code plugin, skill or MCP server,
                               or a widget, once a person allows it in the
                               window, which names the environment you ran it
                               in; --scope picks one when it is installed in
                               more than one; exits 3 when the person keeps it
                               or does not answer in 5 minutes
  arakun show                  bring the window up, also when it was closed with
                               Keep running in the background on
  arakun quit                  quit Arakun
  arakun restart [--now]       quit and start again, on the installed build,
                               once other sessions' running turns finish (10
                               minutes at most); the island starts again too;
                               agent turns it cuts off go on by themselves after
                               it; --now restarts at once
  arakun update [--check] [--channel [nightly|stable]]
                               download the latest release and install it (a
                               running Arakun installs it when it quits);
                               --check only says whether there is one; --channel
                               says which channel this install follows, or picks
                               nightly builds of main (they can break) or
                               releases
  arakun doctor [--json]       check what Arakun and its agents need on this
                               computer (agents and their sign-ins, Node.js,
                               git, gh, the browser, the sandbox, the graphics
                               driver), one line each with the command that
                               fixes it; exits 1 when Arakun cannot run a
                               session. Needs no running Arakun
  arakun fetch [--html | --links] <url>
                               a web page as Markdown (or HTML, or its links),
                               loaded in Cloudflare Browser Run: for sites that
                               turn curl away. --set-token <account-id> stores
                               the API token, read from stdin (arakun fetch
                               --help)
  arakun crawl [--limit N] [--depth N] [--render | --remote] [--include <glob>]
               [--exclude <glob>] <url>
                               a site's pages as Markdown, read on this machine
                               (same site, polite, no token); --render uses
                               Browser Run for JavaScript pages, --remote
                               Browser Run without rendering; honors robots.txt
                               and Content Signals
  arakun agent start [--agent <agent>] [--headless | --server] [--model <id>]
                     [--effort <level>] [--dir <dir>] [--worktree]
                     [--after <id>] [--report] [--lean] [--captain]
                     [--title <text>] [<flags of new or run>] <prompt…>
                               start an agent and print its id. Without
                               --headless or --server it starts in the window,
                               listed in the sidebar, and takes the flags of
                               agent new; --agent is claude, opencode or
                               workers-ai there, --worktree creates a fresh git
                               worktree for it, and --after <id> waits at zero
                               token cost until <id> finishes and then starts
                               with its final summary (cancelled if <id> fails;
                               a Claude one is held while its 5-hour limit is at
                               90%+); --report sends its last message to the
                               session that ran the command each time a turn of
                               it ends, so there is no need to wait; --lean
                               starts Claude Code without its tools for
                               subagents, workflows, wake-ups and question
                               cards, which saves about 9,500 tokens in each
                               request; --captain has it lead a swarm: it is
                               told to split the prompt's goal and start workers
                               of its own. A start that waits prints queued, a
                               ticket and why in place of an id: with --after,
                               and when an agent's session has as many workers
                               working as may at once (Settings › General ›
                               Agents); status, wait and stop take the ticket
                               like an id. --headless starts it in a process of
                               its own that goes on with arakun closed
                               (workers-ai only) and takes the flags of agent
                               run. --server starts it on the arakun server
                               running on this machine, with any agent the
                               server runs (arakun server new)
  arakun agent new [--model <provider/model>] [--effort <level>] [--mode <id>]
                   [--dir <dir>] [--worktree] [--after <id>] [--report] [--lean]
                   [--captain] [--title <text>] [--ask] <prompt…>
                               agent start in the window, the agent picked by
                               the model: OpenCode, arakun's own Workers AI
                               agent for a workers-ai/@cf/… model, or Claude
                               Code for a claude/<model> one; --effort sets the
                               reasoning (none, low, high, max: per model);
                               --worktree creates a fresh git worktree for the
                               session; --after <id> queues it to start after
                               <id> finishes (paused automatically if Claude's
                               5-hour limit is at 90%+); --report sends its last
                               message to the session that ran the command each
                               time a turn of it ends; --lean leaves out Claude
                               Code's tools for subagents, workflows, wake-ups
                               and question cards; --captain has it lead a
                               swarm, with workers it starts itself; it allows
                               its own tool calls unless --ask (Claude Code
                               always asks in the window). A captain's worker
                               asks whenever its captain does, and a Claude Code
                               worker of a Claude Code captain takes the
                               captain's --mode unless it names one
  arakun agent ls [--all] [--working] [-n N]
                               list the OpenCode, Workers AI and headless
                               sessions and their status; --all adds the Claude
                               Code and Droid ones, --working shows only working
                               sessions, and -n N keeps the N newest
  arakun agent status <id>     print a session's status (working, waiting, idle,
                               error) and live turn/context summary or last
                               message; for the ticket of a start that waits,
                               queued and what it waits for
  arakun agent log [-n N] <id>
                               print a session's status and last N entries (30)
  arakun agent wait [--any] [--timeout <secs>] <id>…
                               wait until one or more sessions stop working (at
                               most 3600 s) and print their status and last
                               message; --any returns as soon as the first
                               stops; fail on error. A ticket is waited for like
                               the session it becomes
  arakun agent send <id> <text…>
                               send it a follow-up
  arakun agent stop <id>       stop its running turn, or take the start a ticket
                               names out of the queue
  arakun agent run [--resume <id>] [--model <id>] [--dir <path>] [--title <t>]
                   [--effort <e>] [--policy readonly|workspace|full]
                   [--allow net,modal,mail-read] [--read <path>]…
                   [--no-sandbox [--yes]] [--append-system-prompt <file>]
                   [--wait [--timeout <secs>] [--result <file>]] [--] <prompt…>
                               agent start --headless: a headless agent (Workers
                               AI) in a process of its own that goes on with
                               arakun closed; prints its id. ls, log, wait, send
                               and stop work on it too. The policy (default
                               workspace) picks the tool calls it runs alone;
                               the rest wait for approve or deny, and mail, git
                               push, publishing and system changes always do. It
                               runs in a sandbox without network or credentials:
                               --allow grants those, --read lets it read a path
                               outside its folder, --no-sandbox --yes runs it
                               without one. --resume gives a session a new
                               prompt. --wait blocks until the turn ends and
                               prints its summary as JSON (what would ask is
                               declined)
  arakun agent pending [--json]
                               the tool calls headless and window agents wait on
                               you for
  arakun agent approve <id> [req_id]
                               allow a pending permission request (req_id is
                               optional for a window session)
  arakun agent deny <id> [req_id] [-m <reason>]
                               decline a pending permission request; the agent
                               reads the reason
  arakun agent rm <id>         delete a finished headless session
  arakun automation list [--project <dir>] [--json]
                               the automations of the project the folder is in:
                               id, name, what starts each, whether it is on, and
                               its last run; the id of one on a paired server
                               has its name in front, as in build-box:7, or the
                               server's id when two servers share a name
  arakun automation show <name or id> [--json]
                               one automation in full: its steps, where and on
                               which computer it runs, and who made it
  arakun automation history <name or id> [-n N] [--json]
                               its last runs, newest first (20 unless -n says
                               otherwise): when, what started each, how it ended
                               and why it was skipped
  arakun automation run <name or id> [--pr N] [--wait]
                               run it now, also when it is off; --pr says on
                               which pull request, for one that starts when any
                               is opened or its checks fail; --wait returns when
                               the run ends, also after its time in line, and
                               exits 0 done, 1 failed or stopped, 2 skipped.
                               From a session, one that merges shows the person
                               a card there first, and exits 3 when they don't
                               allow it
  arakun automation on|off <name or id>
                               turn it on or off; from a session a person allows
                               it first, as with add
  arakun automation add --name <name> (--by-hand | --every 30m | --daily 09:00 |
                        --days mon,thu --at 09:00 | --monthly 1 --at 09:00 |
                        --at "tomorrow 09:00" | --when
                        checks-pass|merged|opened|checks-fail|ci-fails|branch-moves
                        [--pr N] [--branch B]) (--agent [kind] --prompt <text> |
                        --run <command> | --notice <text> | --merge)…
                        [--in main|new|pull|<environment>]
                        [--on this-computer|<server>] [--once] [--off]
                        [--project <dir>]
                               add an automation to the project the folder is
                               in; the steps run in the order given. --on puts
                               it on a paired server, which runs it with no
                               window open. From a session it shows the person a
                               card there and waits up to 10 minutes: nothing is
                               saved before they allow it, and it exits 3 when
                               they don't
  arakun automation edit <name or id> <the flags of add>
                               change what the flags give and leave the rest;
                               steps replace all of its steps, and --on moves it
                               to another computer. A person allows it as with
                               add
  arakun automation remove <name or id>
                               delete it with its history; a person allows it as
                               with add
  arakun island alert <title> [subtitle]
                               show a card on the Dynamic Island
  arakun island view | later | approve | deny
                               press the card's button (approve and deny answer
                               a headless agent's request)
  arakun usage tools [--days N] [--json]
                               where the tokens of Workers AI sessions' tool
                               results go: each tool's calls and tokens, bash by
                               the program it runs (cargo, git…), largest first
  arakun usage where [--days N] [--json]
                               where the tokens of Claude Code sessions go, from
                               their transcripts: unused skills, plugins and MCP
                               servers, long CLAUDE.md files, noisy tools and
                               full sessions, what to fix first (estimates)
  arakun seat add <name>       save a Claude seat: a token from `claude
                               setup-token`, read from stdin and checked with
                               one small call; each new Claude Code session then
                               runs on the seat with the most room in its 5-hour
                               window, for life
  arakun seat ls               the seats and their 5-hour and weekly usage
  arakun seat rm <name>        forget a seat
  arakun mem …                 memory agents keep across sessions: save, search,
                               get, context, list, forget (arakun mem help)
  arakun vcs …                 the history of an environment's files and
                               branches: log, show, diff, checkpoint, restore,
                               undo, who wrote each line (blame, stats, share),
                               what would conflict (conflicts), onto the base
                               branch (sync) and others' branches in (land)
                               (arakun vcs help)
  arakun artifact …            artifacts (HTML pages in artifacts/): list,
                               check, url, export, share, shares, unshare, docs,
                               example (arakun artifact help)
  arakun peer-review <goal>    use one review paired in Teams for this
                               environment and print the team's recommendation
  arakun github draft <owner/repo>#<n> --verdict <v> --body-file <file|->
                      [--head <sha>] [--agent <name>]
                               save a review as a draft for the pull request's
                               sheet (v: approve, request-changes or comment; -
                               reads stdin; --head is the commit read, which an
                               approval needs); nothing is sent to GitHub until
                               you post it there
  arakun github pilot connect <url> --token -
                               connect arakun-pilot, the pull request agent:
                               checks the Worker, then saves its settings (also
                               status, disconnect; arakun github pilot help)
  arakun linear show <ID>… [--json]
                               one line per Linear issue: id, state, assignee
                               and title, then its open children and attachments
                               (ID like ARAKUN-32)
  arakun linear list [--state <name>] [--assignee me|<name>] [--team <KEY>]
                     [-n N] [--json]
                               Linear issues, newest updated first (30 by
                               default)
  arakun linear state <ID> <state name…>
                               move an issue to a state of its team's workflow
                               (any case); an unknown name lists the valid ones
  arakun linear assign <ID> <me|none|name>
                               assign an issue to you, to a user by name, or to
                               nobody
  arakun linear comment <ID> <text…|->
                               comment on an issue; - reads the text from stdin
  arakun server …              arakun without a window, for a machine nobody
                               sits at: it runs agent sessions there, and paired
                               devices follow and answer them (arakun server
                               help)
  arakun page [-t N]           list the environment's browser tabs (-t N picks
                               one for a command)
  arakun page screenshot [file]
                               save a PNG of the page and print where
  arakun page console          what the page logged since it loaded
  arakun page text             the page's title, address and visible text
  arakun page open <url> | reload
                               load a page in the tab and wait for it
  arakun page click <selector|text>
                               click an element like a user would
  arakun page type <field> <text>
                               type into a field (CSS selector, label or
                               placeholder)
  arakun page press <key>      press Enter, Tab, Escape, Backspace, an arrow…
  arakun page eval <js>        run JavaScript in the page and print the result.
                               click, type, press and eval only act on pages
                               served from this machine: localhost, 127.0.0.1,
                               file://

Commands act on the environment the current directory belongs to.
-s, --side shows the tab in the pane beside the active one.
-h, --help after a command prints its usage. A prompt, message or command line
that starts with a dash needs -- before it (arakun notify -- -1 test failed).
arakun help --all also lists the commands Arakun runs itself.
```

<!-- cli: end -->
