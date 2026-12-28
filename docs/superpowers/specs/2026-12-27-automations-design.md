# Automations: one model, with triggers, steps and a history

Status: scope ("the full design, in phases"), approach A of three ("one engine in
core"), the screens and the choices marked *My call* below were approved on
2026-12-27, with the outcomes under "Decided with the mockups". Mockups: `artifacts/automations.html`. Plan:
`docs/superpowers/plans/2026-12-27-automations.md`. Decision record:
`docs/adr/0015-automations-are-one-engine-in-core.md`. Design issue: ARAKUN-1598, in the
Linear project "Automations".

## The job

A person wants work to start without them: every morning, when a pull request's checks
fail, when `main` moves. They set it up once, and later want to know three things at a
glance: is it still on, did it happen, and how did it go. An agent wants the same: to
leave something behind that keeps happening after its session ends.

## Today

Two separate things share the name.

- **A saved automation** (`src/model.rs` `Automation`, `src/shell/automations.rs`,
  `src/automations_view.rs`) is a shell command or an agent prompt of one project. It
  runs by hand, or hourly, daily, on weekdays or weekly. It is kept in `state.json`
  under its project. It keeps the time and the session of its last run, and nothing
  about how that went.
- **A palette rule** (`src/palette/rules.rs`, `src/shell/palette.rs`) is made from a
  sentence in the palette. It waits once for a pull request's checks to pass, a merge,
  a CI failure, a session to finish or a moment, runs its steps (merge, notice,
  command, agent) and expires after a day. It is kept in `rules.json`.

What that leaves out:

- **No event repeats.** "Every time checks fail on a pull request of mine" can't be
  said: schedules repeat, events fire once.
- **No history.** A run that failed, was skipped because Arakun was closed, or never
  started looks the same as one that worked.
- **Only the window runs them.** Both live in the app crate. `arakun server` has
  neither, so nothing runs with the window closed.
- **Only the dialog and the palette make them.** There is no `arakun` command, so an
  agent can't make, run or read one. The phone shows none.
- **One project at a time.** The dialog lists the project on screen. Nothing shows
  every automation that is on.
- **Few schedules.** No "every 30 minutes", no "the 1st of the month", no "Monday and
  Thursday".
- **One place to run.** The main checkout or a named environment. An agent that edits
  code on a schedule does it in the checkout the person works in.
- **No words for it.** No glossary entry, no decision record, one line in
  `docs/features.md`.

## What it does not do

- Run with the window closed on a computer that has no `arakun server`. Arakun does
  not install a background service for this. A server, or a cloud machine, is the
  place for an automation that must not depend on a laptop being open.
- Wake a sleeping computer.
- Take a cron expression. *My call:* the schedules below cover what people set up,
  each reads as a sentence, and `arakun automation run` lets a real cron start one.
- Receive webhooks from the internet, watch files, or react to Linear, Slack or
  Discord. Linear already starts work through the Linear tab.
- Branch or loop inside an automation. Steps run in order and stop at the first that
  fails. An agent step is where judgment goes.
- Share an automation with a team or sync it between computers. One computer owns it.
- Edit an automation on the phone. The phone shows them, turns them on and off, and
  runs them.
- Bots (ARAKUN-1434). A bot would own automations; the model leaves room for an owner
  and nothing more.

## Words

New entries in `GLOSSARY.md` and rows in the table under "Words in the interface" in
`CONTRIBUTING.md`, added with part 1:

| Say | For | Not |
| --- | --- | --- |
| **automation** | work Arakun starts for you: a trigger, steps, and where they run | rule, workflow, job, routine, cron |
| **trigger** | what starts an automation: a schedule, something that happens, or you | condition, event (an agent event is something else) |
| **step** | one thing an automation does: an agent with a prompt, a command, a notice or a merge | action (an action is what the window can do), task |
| **run** (of an automation) | one time an automation's steps ran, or were skipped, and how it went | execution, job. The Runs tab keeps its name: those are GitHub's workflow runs. |

"Run" needs a decision: the glossary's **Turn** entry says to avoid "run" for a turn.
That stays true. An automation's run is a different thing, the interface already says
"Run now" and "Last run", and the section that lists them is titled **History**, so
the word never stands as a title beside the Runs tab. *My call.*

"Rule" goes away as a word in the interface (three texts in the palette say it).

## Design

### The model

One type, in `core/src/automation/`:

```
Automation
  id            a number that never changes; the name can
  name
  trigger       what starts it (below)
  repeat        once | every time
  steps         one or more, in order
  project       the project's folder, or none for a notice-only automation
  runs_in       main checkout | a named environment | a new environment each time
                | the pull request's environment
  place         this computer | a server, by name
  on            the switch
  if_running    skip | wait for it (one in line)
  if_missed     skip | run once when Arakun is open again
  tell_me       always | only when it fails or waits on you | never
  ends          a moment after which it stops waiting, or never
  made_by       you | a session, by id
  made          when
```

Both of today's kinds fit it. A saved automation is a schedule (or "by hand") with one
agent or command step, every time, never ending. A palette rule is an event trigger
with steps, once, ending after a day.

**Triggers.** The first five exist today; the rest are new.

| Trigger | Repeats | Fires when |
| --- | --- | --- |
| By hand | – | you press Run now, or `arakun automation run` |
| A schedule | every time | see "Schedules" |
| A moment | once | that time comes (a reminder) |
| A pull request's checks pass | once | checks of that pull request pass; with a merge step, also nothing blocks the merge |
| A pull request is merged | once | that pull request merges |
| A session finishes | once | that session's turn ends after it was seen working |
| CI fails on a branch | once or every time | a workflow run on that branch of that project fails |
| **A pull request is opened** | every time | a pull request appears in the project's repository; "by someone else" by default |
| **Checks fail on a pull request of yours** | every time | checks go from running or passed to failed on an open pull request you wrote |
| **A branch moves** | every time | the project's default branch, or a named one, gets new commits on GitHub |

**Schedules** (`core/src/schedule.rs`, which keeps its saved form readable):

- every N minutes or hours (5 minutes at least)
- hourly at a minute, daily at a time
- on chosen days of the week at a time (weekdays is Monday to Friday chosen)
- on a day of the month at a time (a 31st runs on the last day of a shorter month)

All in the computer's local time, as today. A time that a clock change skips runs at
the next valid minute; a time it repeats runs once.

**Steps.** The four the rules have, unchanged in meaning:

- **Agent**: a new session with a prompt. It may name the agent and the model;
  otherwise the environment's own.
- **Command**: a shell command in a dock terminal of the environment.
- **Notice**: a notice with a text.
- **Merge**: merge the trigger's pull request (squash unless said). Only offered when
  the trigger is about one pull request.

Steps run in order. A step is done when the command exits, the agent's first turn
ends, the notice is shown, or GitHub answers the merge. A step that fails stops the
rest, as a rule does today.

**What a step knows about the event.** An event trigger gives its steps facts: the
pull request's number, title, branch and address; the commit; the failed run's
address. Other people write some of these (a pull request's title), so they never
become part of a command line or an instruction:

- A command step gets them as environment variables (`ARAKUN_EVENT`,
  `ARAKUN_PR_NUMBER`, `ARAKUN_PR_BRANCH`, `ARAKUN_SHA`, `ARAKUN_RUN_URL`). The command
  text is never changed.
- An agent step gets them in a block after the prompt, marked as data, the way the
  Linear tab passes an issue's text.

### When it fires

The checks are plain functions in core, as `rules::check` is today: an automation,
what is known right now, and the time go in; fire, wait (with a line that says what it
waits for), skip (with why) or ended comes out. The host gathers what is known where
the data already arrives: the GitHub poll, the CI poll, the sessions. Nothing new is
polled for a trigger nobody uses.

**An event fires once.** Each event has a key (`pull:owner/repo#64:opened`,
`run:9123`, `head:<sha>`). An automation remembers the last 200 keys it fired on, and
ignores anything from before it was made or last turned on. So turning one on never
replays the past, and a restart never fires twice.

**A step can't trigger its own automation.** A session, pull request or commit that a
run made carries that run's id. An event caused by it does not fire the same
automation. Without this, "when a branch moves, have an agent update the changelog and
push" runs forever.

**Limits**, so a mistake stays small:

- **At once.** At most three agent sessions started by automations work at a time on
  a computer (1 to 20, in the tab's ⋯ menu; each server has its own). A session
  waiting on you does not count. More wait in a saved line, in the order they came.
  This is the Linear tab's "Sessions at once", with the same rules
  (`core/src/linear/runs.rs`), counted separately.
- **Per hour.** An automation that fires more than six times in an hour is turned off
  with a notice: `{name} ran 6 times in an hour and was turned off.`
- **Usage.** A scheduled or event run does not start an agent while the plan's limit
  is nearly used, the guard `arakun agent start --after` has today. It is skipped
  with that reason.

**If it is still running.** Skip (the usual choice) or wait for it. One run waits at
most; a second is skipped.

**If it was missed** (Arakun closed, the computer asleep). Skip, or run once when
Arakun is open again. Today's one hour of grace stays for "skip": a run missed by
less than an hour still happens. Either way the History says so.

### History

Every time an automation fires, is skipped or is run by hand, a run is recorded:

```
Run
  id, automation, started, ended
  cause      schedule | by hand | a command (which session) | an event (key and one line)
  state      waiting in line | running | waiting on you | done | failed (why)
             | skipped (why) | stopped
  steps      for each: state, and what it started (the session, the terminal),
             a command's exit code
```

- A command step that exits with 0 is done; anything else fails the run.
- An agent step is done when its turn ends, failed when the turn ends in an error,
  and **waiting on you** while it waits for a permission or an answer. The run shows
  in Needs you through its session, as any session does.
- Skipped runs are recorded with their reason: `Arakun was closed`, `the last run was
  still going`, `the plan's limit is nearly used`, `its environment is gone`. This is
  the answer to "why did nothing happen".
- A run cut short by a restart is `stopped`, never run again by itself.

The last 50 runs of each automation are kept, and none older than 90 days.

### Where it runs

- **Main checkout** or **a named environment**: as today. A named environment that is
  gone fails the run with that reason. Today it falls back to the main checkout
  without a word; a command meant for one branch should not run on another.
- **A new environment each time**: a fresh environment from the default branch for
  each run, named after the automation. For agents that change code. The cleanup
  settings in Settings › Branches remove them as they do any environment, and an
  automation that is on no longer protects more than the environments it names.
- **The pull request's environment** (only with a pull request trigger): the
  environment on that pull request's branch, made if there is none. For "fix the
  failing checks".

**Permissions.** An agent step starts with the permissions the environment
remembers, as today, and a question waits in Needs you. The editor shows that level
beside the agent, with a warning mark when it never asks, since nobody is watching a
scheduled session. *My call:* no separate permission setting per automation in the
first version; the environment's level is the one place to look.

**This computer or a server.** One computer owns an automation and only it runs it.
The choice is in the editor's "Runs on" row when a server is paired, as a Linear
routing names a server. An automation on a server lives in the server's own file; the
app reads and changes it over the connection it already has. With the server
unreachable the tab shows its last known list, greyed, and says so.

A server runs schedules, moments, by-hand runs and the pull request triggers, with
agent, command and notice steps. It has no CI poll and no merge yet, so an automation
with those can't be put on a server; the editor says why.

### Storage

Two new files, registered in `core/src/paths.rs`:

- `automations.json`: every automation of this computer. It holds prompts and
  commands, so it joins `CHAT_FILES`.
- `automation-runs.json`: the history, and the line of runs that wait.

Saving follows the rules `rules.json` has today: "running" is on disk before a step
starts, and a save that fails means nothing runs.

**Moving over.** The first start with no `automations.json` reads the projects'
`automations` from `state.json` and the rules from `rules.json`, and writes them as
automations, with their last run as one history entry. Finished, expired and cancelled
rules are not moved. *My call:* `state.json` keeps carrying the old list untouched and
`rules.json` stays where it is for two releases, so an older Arakun still finds them;
a marker in `automations.json` keeps a newer one from moving them twice.

### The command line

```
arakun automation list [--project <dir>] [--json]
arakun automation show <name or id> [--json]
arakun automation history <name or id> [-n N] [--json]
arakun automation run <name or id> [--wait]
arakun automation on|off <name or id>
arakun automation add --name <name>
        (--by-hand | --every 30m | --daily 09:00 | --days mon,thu --at 09:00
         | --monthly 1 --at 09:00 | --at "tomorrow 09:00"
         | --when checks-pass|merged|opened|checks-fail|ci-fails|branch-moves
           [--pr N] [--branch B])
        (--agent [kind] --prompt <text> | --run <command> | --notice <text> | --merge)…
        [--in main|new|pull|<environment>] [--once] [--off]
arakun automation edit <name or id> <the same flags>
arakun automation remove <name or id>
```

`--wait` returns when the run ends, with its state as the exit code (0 done, 1
failed, 2 skipped). The agents' note gets one line about `arakun automation`.

**An agent that makes an automation asks first.** An automation is a standing
permission to run commands and start agents later, with nobody watching. `add`,
`edit` and `remove` from a session show a card: what it would do, when, where. Allow
or Don't allow, and nothing is saved before. `list`, `show`, `history` and `run` of
an existing automation need no card. A sandboxed agent's socket refuses all but the
reading commands. These are the action list's approval classes: plain for reading and
running, guarded for adding and changing.

### The palette

A sentence in the palette still makes a draft and still asks before anything waits.
The draft is saved as an automation, so it gets a history and can be edited
afterwards. The parser and the model's JSON schema move to core unchanged. The
palette's Automations results list every automation, not only today's rules.

## Screens

Mockups: `artifacts/automations.html`, dark and light.

### The Automations tab

Opened from the rail (a click opens the tab; today it opens a menu), the palette,
and "View" on a notice. It follows the Computers tab: a list 300 wide, a detail pane
beside it, one tab for every project.

**The list.** A header with the title, a filter (All, On, Failed) and **New
automation**. Rows grouped under their project's name. Each row: a state mark, the
name, the trigger as a sentence (`Weekdays at 09:00`, `When checks fail on a pull
request of yours`), and at the end `next today 09:00`, `running`, or `off`. A row
whose last run failed carries the failure mark and the word, never color alone.

**The detail.** The name with its switch, **Run now**, and a ⋯ menu (Edit,
Duplicate, Delete). Under it:

- the WHEN / DO / THEN box the palette draws today (`ui::kit::rule_well`), one line
  per step;
- facts as label and value: Runs in (`arakun · a new environment each time`), Runs on
  (only with a server paired), Next, Made by (when a session made it);
- **History**: one row per run, newest first: the state (mark and word), when, the
  cause (`schedule`, `by hand`, `#412 opened`), how long it took, and a link to what
  it started (the session, the terminal). A skipped run is a quiet row with its
  reason. A failed one shows why on a second line.

**The editor** takes the detail pane's place (not a dialog on top), so the list stays
visible.

- **Describe it** at the top: one line, `Every weekday at 9, review yesterday's
  commits`. Enter fills the fields below from the sentence with the palette's parser,
  and with Claude only after the same offer the palette shows. The fields stay the
  source: what is saved is what they say.
- **Name.**
- **When**: By hand, On a schedule, When something happens. A schedule shows its
  fields; an event shows a list of the events, then the fields it needs (which pull
  request, which branch) and **Once** or **Every time** where both make sense.
- **Do**: the steps, in order, each with its kind and its text. **Add a step** under
  them. The last one can be removed down to one.
- **Where**: the project, Runs in, and Runs on when a server is paired.
- **More**, folded: If it is still running, If it was missed, Tell me, Stops waiting
  after.
- **Save** and **Cancel**. Save is off, with the reason beside it, until the fields
  make an automation that can run.

**Starting points.** The empty tab and **New automation** offer templates as cards;
picking one opens the editor filled in:

| Template | Trigger | Step |
| --- | --- | --- |
| Morning brief | weekdays 09:00 | agent: what waits on me in pull requests and issues |
| Fix failing checks | checks fail on a pull request of yours | agent, in the pull request's environment |
| Look over new pull requests | a pull request is opened | agent: read it and write up what to check |
| Find critical bugs | weekdays 09:00 | agent (today's template) |
| Weekly changelog | Fridays 16:00 | agent (today's template) |
| Audit dependencies | Mondays 10:00 | agent (today's template) |
| Keep up with main | the default branch moves | command: the project's check |
| Run the tests | by hand | command (today's template) |

### States

| State | What the person sees and can do |
| --- | --- |
| Empty | `No automations yet`, a line on what one is, the templates, **New automation** |
| Loading | a server's list not read yet: nothing for 400 ms, then the loading row under that server's name; this computer's list never loads |
| Normal | as above, with real-looking data |
| A lot | 200 automations: the list scrolls, project groups fold, the filter narrows; a 90-character name ends in an ellipsis with the whole name in its tooltip; History shows 50 runs and scrolls inside the pane |
| A run failed | the failure mark on the row and in History, the reason, **Run now** to try again, **Open session** when there is one |
| Waiting on you | the waiting mark, `Waiting on you`, **Open session** |
| Turned off by a limit | `Turned off: ran 6 times in an hour` under the name, and the switch to turn it on again |
| Its environment is gone | `Its environment is gone` on the row; the editor opens on Where |
| Server unreachable | its automations stay in their project, greyed, each saying `{server} · can't be reached`; read only, with **Try again** |
| Could not save | the notice `Automations not saved`, and a line in the tab's header until a save works; nothing runs meanwhile |
| GitHub signed out or read-only | event triggers that need GitHub say `Needs GitHub` on the row and wait; a merge step is refused in the editor |
| Narrow window, large text | under 620 wide the detail replaces the list, with Back; rows wrap to two lines before they cut |

### Behavior

- **Keyboard.** Up and Down move in the list, Enter opens the detail, `N` a new one,
  `E` edits, Space on a row flips its switch, `R` runs it now. In the editor Tab goes
  through the fields in reading order, Enter in Describe it reads the sentence,
  `Ctrl+Enter` saves, Escape asks before it drops changes. Focus opens on the list,
  on the first field of the editor, and goes back to the row it came from.
- **Screen readers.** Rows are list items named `{name}, {trigger}, {state}`. The
  switch is a switch named `Run {name} on its schedule` (the text that exists) or
  `Wait for {trigger}` for an event. History rows read `{state}, {when}, {cause}`. A
  run that fails or waits is announced through its notice.
- **Motion.** The detail and the editor swap with the fade the Computers tab's
  detail uses; a new History row slides in with the list helper in `ui::motion`; a
  running mark is `working_ring`. Nothing moves while idle. With reduced motion,
  nothing slides.
- **Light, dark and high contrast.** `theme` tokens only. The WHEN / DO / THEN words
  keep the color `rule_line` gives them.
- **Platforms.** Nothing differs. On Windows a command step runs in the dock's
  ConPTY terminal as any does.

### Notices

- A run that fails: a Failure notice titled with the automation's name, `Stopped at
  step 2: exit code 1`, **View** opens the automation.
- A run that waits on you: the session's own notice, as today.
- A run that finishes: only with Tell me set to always.
- A notice step: its text, as today.

`Open` gets an Automation variant for View.

### The phone

A screen **Automations**, reached from the session list's menu: the same rows, grouped
by computer and project, each with its switch and its last run. A row opens its
History, read only, with **Run now** and a link to the session a run started. No
editor. A run that fails or waits on you sends a push, like a session that needs you.

### The approval card

When a session runs `arakun automation add`, the session shows a card in place: the
name, the WHEN / DO / THEN box, where it runs, and **Allow** and **Don't allow**. On
the phone it is a permission like any other. The automation then says `Made by
{session}` in its detail.

## Decided with the mockups

Approved with the screens on 2026-12-27. Where one of these differs from the text
above, this wins.

- **Header.** One header spans both panes, with the filter on top of the list.
- **New automation** first asks how to start: a sentence, a template or empty.
- **Rows have no switch** on the desktop. Space flips the switch of the picked
  automation, which is drawn in the detail. Phone rows have one.
- **A branch "gets new commits"**; it does not "move".
- **A moment** is in the editor under On a schedule, as `Once`.
- **The approval card shows the prompt in full**, on the phone too. The phone's list
  and History still get no prompts or commands.
- **Run now on an event trigger** asks which pull request. A trigger about one pull
  request uses that one; a branch trigger uses the branch's current head.
- **A run that waits on you counts as still running** for "If it is still running".
  It still does not count toward the sessions at once.
- **A server's automations** sit under their project, marked with the server's name.
- **WHEN / DO / THEN in light**: the violet is darkened to reach 4.5:1 against its
  background, as a token change with part 6.

## Decided while building

Where one of these differs from the text above, this wins.

- **"If it is still running" is per subject for an event.** A run blocks a new event
  only when it is about the same pull request, branch or session. Events about others
  start, or wait in line under "at once". Otherwise three pull requests opened
  together gave one run and two skips. Schedules, moments and by-hand runs stand for
  the whole automation.
- **The limit per hour counts runs started by events, and runs an agent starts from
  its session.** A schedule every five minutes fires twelve times an hour by design,
  and your own terminal and Run now have no limit.
- **A "once" automation is not used up by a skip for usage.** Its run waits in line
  until the plan has room.
- **"If it was missed" applies to schedules.** An event found late still fires. A
  reminder made from a sentence rings however late, as before.
- **A merge step needs "checks pass".** "Is merged" leaves nothing to merge.
- **CI fails on a branch repeats every time** unless it is made once.
- **A run that was running or waiting on you when Arakun closed is stopped.** The
  pending question does not survive the agent's process. A run in line stays there.
- **The move puts an automation whose environment is gone in the main checkout**,
  where 0.51 ran it. After the move, a gone environment fails the run.
- **A clock change** does not disturb "every N minutes" or "every N hours": they keep
  their pace.

- **A run an agent starts follows the rules of a run that starts by itself.** It keeps
  the fork rule, is refused while the automation is off, can't start the automation
  that made its session, and waits for a card before it merges. `on` and `off` from a
  session ask with a card too.
- **Work on a stranger's fork is skipped wherever the automation runs**, when it has
  an agent or command step, unless the author can push or is you. It is a skipped
  row with no notice, and counts toward nothing. An opt-in is a later issue.
- **A command's exit code is kept in Arakun's data folder**, which a sandboxed agent
  can't write. An agent without a sandbox still can.
- **A moment runs however late**, wherever it is made. Only schedules skip by default.
- **A server can't watch CI, merge, or see this computer's sessions.** Moving an
  automation to or from a server leaves its history behind.
- **Environments made for each run:** the last five are kept; older ones go when
  nothing in them would be lost.
- **The phone asks before a run that merges**, with a hold, and shows the approval
  card in full. Its list, notices and the watch show one line without buttons.

## Privacy

To add to `docs/privacy.md`:

- No new service. The pull request and branch triggers read through the GitHub
  sign-in Arakun already uses, and only for projects with an automation that needs it.
- `automations.json` and `automation-runs.json` stay on the computer that owns them.
  They hold prompts, commands, and one line about each event (a pull request's number
  and title).
- An automation put on a server is sent to that server, which is yours.
- The phone gets names, triggers, states and reasons, over the connection it has.
  Prompts and commands are not sent to it, except in an approval card, which shows
  what would be saved so it can be allowed there.
- Reading a sentence with Claude sends the sentence and the session titles, after the
  offer, as the palette does today.

## Docs

- A page `docs/automations.md`, linked from the README and `docs/features.md` (whose
  one line becomes a short paragraph).
- `docs/cli.md` (generated), `docs/actions.md` (generated), the storage tables
  (generated), `docs/server.md`, `docs/privacy.md`, `GLOSSARY.md`, CONTRIBUTING's word
  table.

## Constraints

- **Where code lives.** The model, the checks, the store, the limits, the sentence
  parser and the command's texts in `core/src/automation/`. The app and the server
  each give the engine a runner: start a session, run a command, show a notice, merge.
  The tab stays in `src/`.
- **Platforms.** No `cfg`. Local time already goes through `core/src/platform.rs`.
- **Optional parts.** No new cargo feature. Automations stays a tab turned on in
  Settings › Tabs; the engine runs whether the tab shows or not, as today.
- **License.** Nothing in `cloud/` changes, except the route list if the phone screen
  needs one (`cloud/src/teams-router.ts`), written there, not copied.

## Risks

- **Nobody is watching.** A scheduled agent with wide permissions acts alone. The
  editor shows the level and warns when it never asks; the limits cap how often; a
  run is always in History. An agent can't add one without a card.
- **Text from others.** A pull request's title reaches an agent's prompt. It is
  marked as data and never reaches a command line, but an agent can still be talked
  into things. "By someone else" pull requests are the case to watch: the Look over
  template only reads.
- **Loops.** The own-run guard covers what Arakun can see (its sessions, their
  commits and pull requests). A command step that pushes through another tool escapes
  it; the per-hour limit catches that.
- **Moving over.** An automation that ran yesterday must run tomorrow. Part 2 tests
  the move with files from today's version and keeps the old ones in place.
- **The exit code.** A dock terminal runs a command and then a shell
  (`platform::run_then_shell`), and the window does not learn the command's exit code
  today. Part 3 has to carry it out; if that proves hard on Windows, a command step
  there is done when it starts and the History says so.
- **Two polls.** The repeating triggers need a project's open pull requests and
  branch heads more often than the Inbox reads them. Part 7 measures the extra GitHub
  calls and keeps them inside the poll that exists.

## Decided against

- **Two stores with a shared layer** (approach B). No move and smaller pull requests,
  but two models stay, a repeating event has no home, and a server needs both copied.
- **Always in a background service** (approach C). It runs with the window closed
  everywhere, but every person then needs a service installed, and GitHub, CI and
  merges must be rebuilt in core before anything ships.
- **Keeping automations inside each project in `state.json`.** A server has no
  projects, and the history would grow the file every start reads.
- **A file in the repository** (`.arakun/automations.toml`) that a team shares. It is
  where this could go next, but a file that starts agents on whoever pulls it needs a
  trust step of its own.
- **Putting event text into commands** (`npm test -- {branch}`). A branch name is
  text someone else chose. Environment variables give the same reach without it.
- **A permission level per automation.** A second place to look, and one more way for
  a scheduled agent to have more reach than the person thinks.
- **A timeline or calendar view.** The list's "next" and the History answer what was
  asked. A picture of the week can come when someone has enough automations to need
  one.
