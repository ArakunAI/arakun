# Automations

An automation is work Arakun starts for you. It has a **trigger** (what starts it), one
or more **steps** (what it does, in order) and a place where they run. Every time it
starts, or is skipped, its **History** gets a run that says how it went.

An automation belongs to the computer it was made on, or to a paired
[server](server.md) you choose under **Runs on**. Only that computer runs it. Your own
computer does so while Arakun is open; a server runs it with the window closed. A run
starts within about 20 seconds of its time.

- [Make one](#make-one)
- [Triggers](#triggers)
- [Steps](#steps)
- [Where a run happens](#where-a-run-happens)
- [On a server](#on-a-server)
- [History](#history), and [why nothing happened](#why-did-nothing-happen)
- [Limits](#limits)
- [From a terminal or an agent](#from-a-terminal-or-an-agent)
- [On the phone](#on-the-phone)
- [What automations don't do](#what-automations-dont-do)
- [Moving from 0.51](#moving-from-051)
- [Files](#files), and [what GitHub is asked](#what-github-is-asked)

## Make one

**In the tab.** Turn on Automations in Settings › Tabs. The tab lists the automations of
every project. **New automation** starts from a sentence, a template or an empty editor,
and nothing is saved until you press **Save**. The tab's keys are in
[Shortcuts](shortcuts.md).

**With a sentence.** Type it in the palette (`Ctrl+K`), or in **Describe it** at the top
of the editor. In the palette you see what Arakun understood and confirm it. In the
editor the sentence fills in the fields. These are read on your computer:

```text
Every weekday at 9, review yesterday's commits
every 30 minutes, run npm test
every Monday and Thursday at 10, tidy the docs
on the 1st of every month at 9, write the changelog
when a pull request is opened, look it over
when checks fail on my pull requests, fix them
when main gets new commits, run npm test
every time CI fails on main, fix the build and let me know
merge #64 when the checks pass and tell me
remind me every weekday at 9 to plan the day
remind me in 20 min to review the PR
```

Put a comma between when and what. A schedule needs a time: "every day, review the
commits" is not read. Arakun doesn't guess at a sentence it can't read whole. It offers
to have Claude read it, and sends nothing before you press `Enter` on that offer
([what is sent](privacy.md#automations)).

The two places differ in where the automation runs. One from the palette runs in the
environment on screen. The editor picks a place from the trigger and the steps, and you
can change it.

A sentence about one pull request or one session waits 24 hours, unless it says for how
long ("for 2 hours"). One that repeats has no end.

**From a template.** There are eight:

| Template | Starts | Does |
| --- | --- | --- |
| Morning brief | weekdays at 09:00 | an agent lists the pull requests and issues that wait on you |
| Fix failing checks | checks fail on a pull request of yours | an agent finds the cause, fixes it and pushes |
| Look over new pull requests | a pull request is opened, yours too | an agent writes up what to check; it only reads. Skips [forks of strangers](#pull-requests-from-forks) |
| Find critical bugs | weekdays at 09:00 | an agent looks for serious bugs in yesterday's commits |
| Weekly changelog | Fridays at 16:00 | an agent writes up what changed this week |
| Audit dependencies | Mondays at 10:00 | an agent lists outdated and vulnerable packages |
| Keep up with main | the default branch gets new commits | runs the project's check command |
| Run the tests | by hand | runs the project's check command |

**From a terminal.** See [`arakun automation`](#from-a-terminal-or-an-agent).

## Triggers

| Trigger | Runs | Starts when |
| --- | --- | --- |
| By hand | when you say so | you press **Run now** or run `arakun automation run` |
| A schedule | every time | its time comes |
| Once, at a moment | once | that moment comes, such as a reminder's |
| A pull request is opened | every time | a pull request is opened in the project's repository, by anyone or only by someone else |
| Checks fail on a pull request of mine | every time | the checks of an open pull request you wrote go from running or passed to failed, once for each commit |
| Checks pass on a pull request | once | the checks of the pull request you name have passed; with a merge step, also nothing blocks the merge |
| A pull request is merged | once | the pull request you name is merged |
| CI fails on a branch | every time, or once | a workflow run on that branch fails |
| A branch gets new commits | every time | the default branch, or one you name, has a new newest commit on GitHub |
| A session finishes | once | the session's turn ends, after Arakun saw it work |

An automation that runs once turns itself off afterwards. **Run now** also works on one
that is off. On one that waits for any pull request it asks which, and on one that merges
it asks before it does.

The triggers about pull requests, CI and branches need the GitHub CLI signed in on the
computer that runs the automation. Without that it says **Needs GitHub** and waits.

**An event starts an automation once.** What happened before you made the automation, or
while it was off, doesn't count. Nor does what its own runs do: an agent that pushes to
`main` doesn't set off the automation that waits for new commits on `main`. That guard
[misses some cases](#what-the-limits-miss).

**A schedule** follows the clock of the computer it runs on:

- every so many minutes (5 at least) or hours
- every hour, at a minute you choose
- every day, or on chosen days of the week, at a time
- on a day of the month at a time; in a shorter month, the 31st is its last day

A time that a clock change skips runs at the next minute that exists, and a time that
comes twice runs once.

## Steps

An automation does one or more of these, in the order you put them:

- **An agent with a prompt.** It starts a new session. You can pick the agent and the
  model; otherwise it takes the environment's. The step is done when the agent's turn
  ends.
- **A command**, in a terminal of the environment. Exit code 0 is done; any other fails
  the run.
- **A notice** with your text.
- **A merge** of the pull request: squash, merge or rebase. Only with the trigger "Checks
  pass on a pull request". It merges the commit whose checks passed and no later one. A
  run that waited in line while Arakun was closed looks again first: if the pull request
  changed, the run is skipped.

A step that fails stops the run, and the steps after it don't start.

A command's exit code is kept in Arakun's own data folder, which
[sandboxed agents](headless.md#sandboxed-agents) can't read or write. An agent without a
sandbox, as all are on Windows, runs as you and could write it.

An agent starts with the permissions its environment remembers, as a session you start
there would. The editor shows that level, and warns when the agent never asks before it
acts, because nobody watches these runs. When an agent does ask, the run waits on you and
its session goes to Needs you.

### What a step knows about the event

When something on GitHub or a session started the run, its steps are told what happened.
**Run now** on such an automation tells them the same. A command gets environment
variables:

| Variable | Holds | Set for |
| --- | --- | --- |
| `ARAKUN_EVENT` | `opened`, `checks-fail`, `checks-pass`, `merged`, `ci-fails`, `branch-moves` or `session-done` | every event |
| `ARAKUN_PR_NUMBER` | the pull request's number | pull requests |
| `ARAKUN_PR_BRANCH` | the pull request's branch | pull requests |
| `ARAKUN_SHA` | the commit: the pull request's newest, the one CI failed on, or the branch's newest | pull requests, CI and branches |
| `ARAKUN_RUN_URL` | the address of the failed workflow run | CI |

In the editor, a command such as `gh pr checks "$ARAKUN_PR_NUMBER"` uses them. Keep the
quotes: someone else chose the branch's name. They are also in the list of
[variables Arakun sets](storage-and-env.md#set-by-arakun).

An agent gets the same facts, with the repository and the title and address of the pull
request, in a block after your prompt. The block is marked as data, not instructions.

Anyone who can open a pull request writes its title and names its branch. So Arakun never
puts such text into a command. The command you saved is the one that runs, and there are
no placeholders to fill in. An agent does read the title, and may read the code and the
comments too. Marking text as data makes it less likely that an agent follows it, not
impossible. For pull requests by other people, ask the agent to read and report, and
give its environment a permission level that asks.

## Where a run happens

- **The main checkout.** The usual place.
- **An environment you name.** When that environment is gone, the run fails and says so.
  It does not run in the main checkout instead. It can also be an environment on a paired
  server, while your own computer runs the automation. A command there gets the same
  `ARAKUN_*` variables, and the next step waits for its exit code. That needs a current
  `arakun-server`. If the server stops before it says the code, the step fails and no
  later step runs.
- **A new environment each time**, on a new branch from the project's base branch, named
  after the automation (`weekly-changelog`, then `weekly-changelog-2`). For agents that
  change code.
- **The pull request's environment**: the one on that pull request's branch, made if there
  is none. Only for triggers about a pull request. Arakun first moves it forward to the
  pull request's newest commit, unless it has uncommitted changes or commits of its own.

The project's setup script runs first in an environment that was just made. If it fails,
the run fails. On a server no setup script runs.

An automation that runs in a new environment each time keeps the environments of its last
5 runs. When a run ends, older ones are removed with their sessions, by the rules of every
cleanup: one goes when its pull request is merged or closed, or when it has no pull request
and every commit is in the default branch on GitHub or in a branch another environment has
checked out. One stays that has uncommitted or untracked files, local files such as .env,
an open pull request, a process that still runs, a session that is working or waiting for
you, or is on screen.

So in some projects they pile up: one whose setup script writes a file such as `.env`, or
one whose base branch is not the default branch. A server keeps one until its commits are
in the default branch on GitHub, and one with a session that opened a pull request. Delete
these yourself.

### Pull requests from forks

Anyone can open a pull request from a fork. An agent or a command that works on it can run
what the author wrote (hooks, tests, scripts), and an agent also reads it.

Work on a pull request from a fork is skipped wherever the automation runs, unless its
author can push to the repository or is you. Arakun asks GitHub, and skips it when GitHub
doesn't say. The History shows the run as skipped with [the reason](#why-did-nothing-happen); you get no
notice, and it doesn't count toward the [six an hour](#limits). The same holds for a failed
CI run of a fork, also when Arakun can't check whose it is. An automation that waits for one
CI failure then keeps waiting.

When GitHub can't be reached for the pull request itself, the run fails, with a notice
unless **Tell me** is Never.

**Run now** lets a pull request through, and so does `arakun automation run` in a terminal
of your own. Read the code first. A run that an agent starts from its session is skipped
too, but it does count toward the six.

An automation with only notices still tells you, and a merge you set up still merges.

## On a server

With a [server](server.md) paired, the editor has **Runs on**: this computer or one of
your servers. The project needs a folder on that server. The steps then work in the
server's folders, with its agents and its sign-in to GitHub.

A server can't watch CI, merge a pull request or see your computer's sessions. The editor
says so. The other triggers and steps work there.

- **In the tab** a server's automations stand under their project, with the server's name.
  When the server can't be reached they are greyed, as they were last, and can't be
  changed. **Try again** connects at once. An older server says it needs an update.
- **Moving one.** Pick another computer under **Runs on** and save. Both computers have to
  be reachable. Its history stays behind.
- **Commands.** A server keeps no output of a command, only its exit code.
- **Limits** and the rule on [forks](#pull-requests-from-forks) are the same there.
- **Notices** go to the app and to your phone. While no app is connected, the server keeps
  the last 20 for the next one.
- **Sessions at once.** The server counts its own, at most 3. The tab's ⋯ menu sets the
  number for your own computer only.
- **Forgetting a server** in the app doesn't stop its automations. Remove them first, or
  turn them off.
- **A cloud environment** runs no automations while it sleeps, and a schedule doesn't wake
  it.

## History

Pick an automation in the tab to see its runs, newest first: how each ended, when, what
started it, how long it took, and a button to the session or terminal it opened. **Stop
this run** ends one that is still going, with its agent or command. The last 50 runs are
kept, and none longer than 90 days.

| State | What it means |
| --- | --- |
| In line | It waits: for a free place, for its last run, or for room in the plan |
| Running | A step is at work |
| Waiting on you | Its agent needs a permission or an answer. **Open session** takes you there |
| Done | Every step is done |
| Failed | A step failed, or the run couldn't start. The line under it says why |
| Skipped | It didn't run. The reason is beside it |
| Stopped | You stopped it, closed its terminal, deleted its session, or turned the automation off while it was in line. Or Arakun closed during the run: it is not started again by itself |

A run that fails shows a notice, and **View** opens the automation. **Tell me** in the
editor changes that to a notice after every run, or none. A session that waits on you
always says so itself.

### Why did nothing happen?

A skipped run says why:

| Reason | What happened |
| --- | --- |
| Arakun was closed | A scheduled time passed while Arakun was closed (or the server was stopped) or the computer slept, and it was over an hour ago. A moment that comes once runs late instead, unless you chose to skip it |
| The last run was still going | The run before it hadn't ended. One that waits on you counts as going |
| The plan's limit is nearly used | The step's agent is Claude Code, and 90% or more of its 5-hour limit was used |
| #64 comes from a fork | Its author can't push to the repository, or GitHub didn't say. See [Pull requests from forks](#pull-requests-from-forks) |
| The failed run is of a pull request from a fork | The same, for a CI run |
| Arakun could not check whether the failed run is of a fork | GitHub couldn't be asked about the CI run. The reason follows when there is one |
| The pull request may have changed since its checks passed | The run waited in line while Arakun was closed, and the pull request has another commit or its checks ran again |

A skipped run sends no notice.

When History has no run at all, look at the top of the automation:

- **Its switch is off.** One that runs once turns itself off afterwards.
- **"Turned off: ran 6 times in an hour".** See [Limits](#limits).
- **"Needs GitHub".** Sign in to GitHub.
- **Now** says what it waits for, such as "Waiting for checks", "Needs an approval" or
  "Conflicts with the base branch".
- **"Not saved"** at the top of the tab. Arakun can't write its files, and runs nothing
  until it can. A server that can't save says so too.
- **"build-box can't be reached".** You see how it stood when the server was last heard.
  The server may have run it since.

**Checks that failed and commits that landed while Arakun was closed** are not noticed
later, and History says nothing about them. Press **Run now** for those. A pull request
opened meanwhile is noticed the next time Arakun opens. The same goes for a server that
was stopped.

## Limits

They keep a mistake small.

- **Sessions at once.** At most 3 agents of automations work at the same time on a
  computer. More runs wait in line, in the order they came. The tab's ⋯ menu sets it from
  1 to 20. A session that waits on you takes no place, and runs without an agent never
  wait for one.
- **Six runs an hour.** An automation that events or agents started 6 times within an hour
  turns itself off at the next one and tells you. Turning it on starts the count again. A
  run that an agent starts with `arakun automation run` counts. Schedules, **Run now** and
  your own terminal have no such limit.
- **No run of its own.** A session that an automation started can't run that automation
  again.
- **The plan's limit.** From 90% of Claude Code's 5-hour limit, a schedule or an event
  starts no Claude Code session, and the run is skipped. An automation that runs once
  waits in line for room instead. A run you start yourself goes ahead.

Under **More** in the editor:

- **If it is still running**: skip the new run (the usual choice), or let it wait. One run
  waits at most. For an event this counts for each pull request, branch or session: two
  pull requests opened together both get their run.
- **If it was missed**: skip it, or run once when Arakun opens, however many times were
  missed. A schedule skips unless you choose otherwise. A moment that comes once runs
  late unless you choose otherwise: a reminder, **Once** in the editor and `--at` alike. A
  time missed by less than an hour always runs.
- **Stops waiting after**: 1, 3, 7 or 30 days, or never.

### What the limits miss

- An automation doesn't start on [what its own runs do](#triggers), but Arakun can't
  always tell. It misses a second pull request from one run, and commits made outside the
  run's folder.
- Six runs an hour cap a slow loop. They don't stop it: an automation that sets itself off
  five times an hour goes on until you turn it off.
- More than six new pull requests found in one check of GitHub turn the automation off,
  forks too: they are counted before GitHub says whose they are.
- An agent without a sandbox can look like your own terminal. Then neither the limits nor
  the cards hold it. Give agents you don't watch a sandbox or a permission level that asks.

## From a terminal or an agent

`arakun automation` works with the automations of the project the current folder is in.

```sh
arakun automation add --name "Tests" --by-hand --run "npm test"
arakun automation add --name "Morning brief" --days mon,tue,wed,thu,fri --at 09:00 \
  --agent claude --prompt "List the pull requests that wait on me."
arakun automation add --name "Fix checks" --when checks-fail --in pull \
  --agent --prompt "Fix the failed checks and push."
arakun automation add --name "Main" --when branch-moves --run "npm test" --notice "main passes"
arakun automation list
arakun automation show Tests
arakun automation run Tests --wait
arakun automation run "Fix checks" --pr 64
arakun automation history Tests -n 5
arakun automation edit "Morning brief" --at 08:30
arakun automation off Main
arakun automation remove Main
```

With a paired server called `build-box`:

```sh
arakun automation add --name "Nightly" --daily 03:00 --run "npm test" --on build-box
arakun automation run build-box:7 --wait
arakun automation edit build-box:7 --on this-computer
```

`--on <server>` puts one on a server and `--on this-computer` brings it back. A server's
automations have ids like `build-box:7`. When two servers share a name,
`arakun automation list` prints the server's id in place of the name, as in
`3fa1b2c4d5e6:7`; every command, and `--on`, takes a server's id wherever it takes its
name. Changing or running one needs the server to be connected.

With `--wait`, `run` exits with how the run ended: 0 done, 1 failed or stopped, 2
skipped. Without it, 0 means that the run started or got in line. A wrong flag exits
with 2, and 3 means that you didn't allow what an agent asked.
[Command line](cli.md#automations) has every flag.

In a terminal of your own, `run` doesn't ask first. On an automation that merges, it
merges without waiting for the checks. The tab asks before it does that.

These are only in the editor: the model, how to merge, everything under More, the trigger
"A session finishes", and a pull request opened by anyone (`--when opened` leaves out
yours).

**An agent asks you first.** An agent in a session can use the same command. `add`,
`edit`, `remove`, `on` and `off` show a card in its session with every step in full, where
it runs, with which permissions and how often. Nothing changes before you press **Allow**.
The card takes no key in its first second, so a key meant for something else doesn't
answer it. An automation the agent adds says which session made it.

`run` shows no card, with one exception: an automation that merges. There the session
first asks "Merge #64 now?", because the run doesn't wait for the checks. Nothing runs
before you press **Allow**.

An agent's run is held to what holds for an event:

- It counts toward the [six an hour](#limits).
- It is refused while the automation is off, and when that automation started the agent's
  own session. The command says so and exits with 1. The History shows nothing.
- It skips a [pull request from a fork](#pull-requests-from-forks), as it isn't you who
  read the code.

On **Don't allow**, or with no answer in 10 minutes, the command exits with 3 and nothing
has changed or run. `list`, `show` and `history` never ask. A
[sandboxed agent](headless.md#sandboxed-agents) can use only those three.

## On the phone

**Automations**, under the account button (in a wide window, in the sidebar), lists the
automations of the computers in your account, a server's under the server. Each row has
what starts it, how its last run went and its switch; one that runs by hand has no
switch. A row also says why it can't start: "Off: it ran 6 times in an hour", "Needs
GitHub", or what is wrong with a schedule that never comes.

A row opens its History, with **Run now** and the sessions its runs started:

- One that waits for a branch runs on the branch as it is now.
- One that merges asks "Merge #64 now?" before it runs. Hold the button to merge. It
  doesn't wait for the checks.
- One that waits for any pull request runs only from the computer, where you choose the
  pull request.

You make and change automations on the computer. The list and the History don't show what
their steps say, and the reason a run failed never holds a command
([what the phone gets](privacy.md#automations-on-the-phone)).

**An agent's question.** When an agent asks you to allow something about an automation,
its session on the phone shows the whole card: every prompt and command in full, where it
runs and with which permissions. Answer it there, with **Hold to allow** or **Don't
allow**. The sessions list, notices and watches show only a line with who asks what and
the automation's name, without buttons.

**Notices.** A run that fails sends the phone a notice, unless its session already did or
**Tell me** is Never. A notice step of a server's automation sends its text to the phone.

## What automations don't do

- Wake a sleeping computer, or run while Arakun is closed, except on a server.
- Catch up on checks that failed or commits that landed while Arakun was closed.
- Take a cron expression. A cron job of your own can run `arakun automation run` while
  Arakun is open.
- React to a webhook, a changed file, Linear, Slack or Discord. Linear starts sessions
  through [its own tab](features.md).
- Branch or loop. Steps run in order and stop at the first that fails.
- Sync between computers, or be shared with a team.
- Have permissions of their own. The environment's are the ones that count.

## Moving from 0.51

Up to 0.51 there were two kinds: automations in a project's menu, and the ones the
palette made from a sentence, which waited once. The first start after 0.51 moves both
here:

- A project's automations keep their schedule, their switch and where they run. The last
  run of each is the first line of its History.
- What the palette made moves when it still waits, reminders too. What was done,
  cancelled or past its time does not.
- An automation whose environment was already gone moves to the main checkout, where 0.51
  ran it. From then on, a run whose environment is gone fails.
- What waited for a moment and isn't a reminder keeps skipping it when missed by over an
  hour. **If it was missed** in the editor changes that.

The old copies in `state.json` and `rules.json` stay as they were, so an older Arakun
still finds them. They are not read again: a change you make in one version doesn't show
in the other.

## Files

| File | Holds |
| --- | --- |
| `automations.json` | every automation of this computer, with its prompts and commands |
| `automation-runs.json` | the runs in History, and the ones that wait in line |
| `servers-automations.json` | the last list from each paired server, with its runs |

They are in Arakun's [data folder](storage-and-env.md#the-data-folder). A server has its
own `automations.json` and `automation-runs.json`, in its `server` folder there. While
Arakun or the server runs, change automations in the tab or with `arakun automation`: it
reads the files only when it starts, and writes over them.

## What GitHub is asked

Arakun reads GitHub through the GitHub CLI's sign-in, and only for automations that are
on:

- **A pull request is opened, checks fail on mine, a branch gets new commits**: one extra
  call each time Arakun reads the Inbox, for all such automations and repositories
  together. That is every minute while the window is active, about 60 an hour, and every
  5 minutes while it is not. With no such automation on, there is no extra call.
- **Checks pass, or a pull request is merged**: that pull request is read every 2 minutes.
- **CI fails on a branch**: nothing extra. The Runs tab already reads it.

A server asks by itself: one call about every 2 minutes for all its automations that wait
for GitHub, about 30 an hour, and none when it has no such automation on.

Before an agent or a command works on a pull request or a failed CI run by itself, Arakun
also reads whose it is. For a fork it asks who you are and whether the author can push.
