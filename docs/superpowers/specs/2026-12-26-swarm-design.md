# Swarm: a captain session and its workers

Status: approach B of three approved on 2026-12-26, with "the captain decides the
split alone". Mockups: `artifacts/swarm.html`, today beside the three approaches and B
in every state, in dark and light. Plan: `docs/superpowers/plans/2026-12-26-swarm.md`.
Decision record: `docs/adr/0012-a-captain-leads-through-the-arakun-agent-commands.md`.
Design issue: ARAKUN-1553.

## Why

A goal too big for one session (a migration across many files, a feature with several
parts, a question with several branches) goes faster with several agents at once, each
in its own environment. Arakun already has the mechanics:

- An agent runs `arakun agent start` from its shell. The new session remembers the
  session that started it, its opener (`opened_by`). It can get a git worktree of its
  own (`--worktree`), report back when a turn ends (`--report`) and wait for another
  session (`--after`).
- The sidebar folds those sessions under the opener's row. Their questions wait on the
  opener for up to 3 minutes before they reach the person.

It is not a feature a person can reach:

- **Nothing tells an agent to lead.** It happens only for someone whose agent learned
  the commands from a skill of their own.
- **The session that leads shows none of it.** Its Session tab knows nothing of the
  sessions it started, and a report from one of them reads as a message from the
  person. The Chief tab draws them, but it is left out of releases (the `chief`
  feature) and shows one private skill's role names.
- **Nothing limits it.** An agent can start any number of sessions. Only `--after` is
  held when Claude's 5-hour limit is nearly used.
- **A start that waits has no name.** `--after` answers `queued  after=<id>  <dir>`, so
  the agent that queued it can't wait for it, write to it or stop it.
- **Only the window knows.** The opener is in the window's state. The phone and the
  server know nothing of it, and a sandboxed agent's socket refuses `arakun agent`
  (until part 8, see "A sandboxed captain").

## What it does not do

- Ask the person to approve the split before workers start. The captain decides it
  alone and the person steers by talking to it. A plan to approve can come on top.
- Give the captain tools of its own in place of the shell commands (see the decision
  record).
- Change the Chief tab or release a board of every swarm (approach C). A board can come
  later as a tab that is off until turned on.
- Limit spend in tokens or money. The limits count workers.
- Stop an agent that hides who it is. The opener comes from the agent's own
  `ARAKUN_SESSION`, so the limits guard against a captain that runs away, not against
  one that unsets the variable.
- Keep a queue over a restart. Queued starts are lost when Arakun restarts, as
  `--after`'s are today.
- Start a swarm from the phone, or run one in a cloud environment or on a server. The
  phone shows a swarm and answers its workers (part 9). Cloud environments get a
  design of their own (see "Cloud environments").
- Change `arakun agent` for a person at a terminal: a session they start has no opener
  and belongs to no swarm.

## Words

Three new entries in `GLOSSARY.md`, and the same three rows in the table under "Words
in the interface" in CONTRIBUTING.md:

- **Swarm**: a **captain** and the **workers** it started, working on one goal.
  _Avoid_: team (a team is people), fleet, crew.
- **Captain**: the **session** that leads a **swarm**. It splits the goal, starts the
  workers, answers what they ask where it can, and reports to the person. A session is
  a captain when Swarm is on for it, or once it has started a session.
  _Avoid_: orchestrator, lead, manager.
- **Worker**: a **session** a **captain** started, or one a worker started. It runs in
  an environment like any session, and the person can open it and write to it.
  _Avoid_: subagent (an agent's own helper inside one session), child.

"Opener" stays the code's word for the link (`opened_by`). The Chief tab keeps "Chief"
and "Orchestrator" as it is; it is not in releases.

## The design

### Starting one

- **The switch.** One section in the session's setup panel, under Focus: the label
  "Swarm" with the line "Splits the work and starts up to 4 workers", and under it the
  switch "Lead a swarm". A click or Enter flips it and the panel stays open. On, the
  chip shows the helm and "Swarm" between the focus and the permissions. It can be turned on before the first prompt and in a running session,
  and off again. The panel is the one from the session setup picker
  (ARAKUN-1551), so this row is built on it.
- **The action** `lead-swarm` does the same for the session on screen, and before the
  first prompt for the session the composer starts: the palette shows it as "Lead a
  swarm", or "Stop leading the swarm" when it is on. No shortcut.
- **The command line.** `arakun agent start --captain <goal>` starts a captain.
- **Which sessions.** Any agent in the window. The row is left out for a server's
  session. In a sandboxed project the captain's workers stay in that project and its
  sandbox (part 8, "A sandboxed captain").
- **Off.** The session stops being told to lead. Workers it already started stay its
  workers, keep reporting, and still count toward the limits.

The pick before the first prompt is kept for that one start. It is not a pick of the
environment as the focus is: a worker started in the same environment must not become
a captain by it. The next session started on screen there takes it, as it takes the
model picked beside it. It goes with a prompt that waits for its new environment, comes
back with the prompt when that start is called off, and survives a restart.

### What the captain is told

Arakun adds a note to the agent's instructions: for Claude Code in the appended system
prompt each time its process starts, for the others with the first prompt, and for a
session that is turned into a captain later, hidden with its next prompt
(`Thread::add_note`). The note is English, as every prompt text is. Its first wording,
to be tuned with `bench` agent runs:

> You lead a swarm in this session: you are its captain. Split the user's goal into
> parts that can be worked on at the same time, hand each part to a worker, and keep
> for yourself what is small or needs the whole picture.
>
> Start a worker with `arakun agent start --title "<what it does>" <its task>`. A
> worker is a session of its own and knows nothing of this one: give it the goal, the
> files, what done means and what to report. Add `--worktree` when it changes files, so
> each worker has its own branch and folder; leave it out for reading and research.
> `--agent` picks the worker's agent (claude, opencode or workers-ai; opencode without
> it) and `--model` a smaller model for a simple part. The command prints the worker's
> id.
>
> Arakun runs at most {at_once} of your workers at once and queues the rest. A queued
> start prints a ticket that `arakun agent status`, `wait` and `stop` take like an id.
>
> Each worker's last message comes to you as a report when its turn ends, so do not
> poll. While you wait, do your own part or end your turn.
> `arakun agent send <id> <text>` gives a worker more to do, `arakun agent log <id>`
> shows what it did, and `arakun agent stop <id>` stops it. `arakun agent pending`
> lists what workers ask permission for: allow or deny what you can judge with
> `arakun agent approve` and `deny`, and leave the rest, which reaches the user after
> 3 minutes.
>
> When the workers are done, check their work yourself: read the diffs and run the
> checks. Bring the branches together, or say which branch holds what. Then tell the
> user what was done, by which worker, and what is left.

Turning Swarm off sends one line the same way: "You no longer lead a swarm. Start no
more workers."

A Claude Code captain reads the start command with `--agent claude` in it: a start that
names no agent runs OpenCode, which allows its own tool calls.

### What a worker is told

A session that reports to the one that started it gets a hidden note with its first
prompt. One that does not report gets none, since the note says its last message is
sent on:

> You are a worker in a swarm. The session "{title}" ({id}) leads it and gave you the
> task below. It does not see your work, only your last message, which is sent to it
> when your turn ends. End with a report: what you did, what is left, and the branch
> or pull request that holds it. Don't start sessions of your own unless the task says
> so.

A captain's workers report without `--report`: the flag stays for sessions that are
not captains.

### Limits

They apply to every session that starts others, with the switch on or not, so a skill
that starts sessions does not escape them. A swarm is counted from its first opener
down: a worker's own workers count in the same swarm.

| Limit | Default | Choices | Over it |
| --- | --- | --- | --- |
| Workers at once | 4 | 2, 4, 8, 16 | The start is queued |
| Workers in a swarm | 24 | 12, 24, 48, 96 | The start is refused |

Both are in Settings › General › Agents.

- **A place is taken** by a worker that works or waits on an answer, and by one whose
  environment is being made. It is free again when the worker's turn ends, fails or is
  stopped, and when the worker is archived or deleted.
- **A queued start** answers `queued  <ticket>  <why>`, where `<why>` is `waiting-place`,
  `waiting-quota(<n>%)` or `after=<id>`. The ticket (`q1`, `q2`, …) is a short id that
  `arakun agent status`, `wait` and `stop` take in place of a session id: `status`
  says `queued`, `wait` goes on waiting once the session exists, `stop` takes the start
  out of the queue. `--after` gets a ticket the same way. The starts of one swarm leave
  the queue in the order they came. A start that never comes (stopped, or the session
  it waited on failed) answers `error` and why. The queue is in memory: a restart drops
  it, as it did `--after`.
- **A follow-up is not held.** `arakun agent send` to a worker that exists starts its
  turn even when the places are taken.
- **Workers in a swarm** counts the workers still listed. Archiving finished ones
  makes room. The refusal tells the captain so, and that the person can raise the
  limit.
- **Claude's 5-hour limit.** A start of a Claude Code worker is held while the limit
  is at 90% or more and goes on under 85%, as `--after` is today.

### Permissions

A worker is never less careful than its captain: the nearest session that leads in
its line of openers, so a worker's own worker answers to the same captain. A start
with no captain above it is as before.

- A worker with the captain's agent starts at the captain's permission level unless
  the command names another. Only Claude Code takes a level from `arakun agent start`
  (`--mode`), so this is a Claude Code worker of a Claude Code captain.
- While the captain asks before it acts, a level that never asks is refused for its
  workers, and OpenCode and Workers AI workers ask too (today they allow their own
  tool calls unless `--ask`).
- A captain that never asks can start workers that never ask.
- A worker with another agent than the captain starts at that agent's default level,
  under the same rule.

### The Session tab

A **Swarm** section in the captain's Session tab, after Artifacts and before
Subagents. It shows when Swarm is on or the session has a worker. It borrows the
Subagents list: the same mark, two lines and a time (`subagent_list`).

- **The heading** counts as the Subagents heading does: "6 · 1 needs you · 3 working",
  parts at zero left out. **Stop all** sits at its end while anything works or is
  queued.
- **A row** is a worker: its state's mark, its title, and what it does now ("Editing
  routes/auth.ts"), asks ("Needs you: run npm test") or said last. The time is how
  long its turn has run. A worker's own workers sit under it, indented. A click opens
  the worker's session.
- **Order:** needs you, working, failed, queued, stopped. Done workers fold into one
  line, "18 done", which opens them.
- **A queued row** has a dashed mark and what it waits for: "Queued: starts when one
  finishes", "Queued: number 2 in line", "Queued: waits for the 5-hour limit to drop".
  It is not a button.
- **A failed row** has the red dot, "Failed" with the time, and under the title the
  error its turn ended with.
- **Archived.** An archived worker is off the list. An archived captain keeps its
  section.
- **A worker that asks.** While its question waits on the captain (the 3 minutes),
  the row reads "Waiting on the captain: run npm test" with the working mark. After
  that it reads "Needs you: …" with the amber dot and moves to the top. Either way
  the command shows under the row, in mono and redacted, with Deny and Allow. They
  answer as `arakun agent deny` and `approve` do. A request that carries a plan or a
  secret file, and a question with choices, shows "Open to answer" instead, which
  opens the worker. "Always allow…" is only in the worker's session.
- **The line at the foot:** "At most 4 at once, 24 in all". It opens the setting.
- **The tab's count** adds the workers to the subagents.
- The tab opens by itself when the first worker starts, as it does for the first
  subagent.

### The transcript

- **A start.** The workers a turn started with `arakun agent start` show as one card
  under the turn's reply: the helm, "Started 6 workers", then a line per worker with
  its mark, title and, when it works in an environment of its own, its branch. A
  finished worker's mark is a tick. The first three show, "and 3 more" opens the rest.
  A line opens its worker. One start reads "Started a worker". A queued start's line
  reads "Queued", and "Not started" once it was taken out of the queue. The calls stay
  rows of the turn's work, so a start that failed is the shell call it is, with its
  error. An archived worker keeps its line.
- **A report.** A prompt that is a worker's report shows as a card, not as a message
  from the person: "{title} reported" or "{title} failed", the time, and the first
  lines of the message, which Show more opens in full. The heading opens the worker.
  Reports that arrived together show as one card each. Find reads the message, and the
  outline names a report "Report: {title}". A report card has no copy or rewind.

### The line above the input

Workers that work or ask show there with the subagents: the one that needs you
first, three at most, then "N more", which opens the Session tab. A narrow pane shows
two names or one, so that no name is cut to nothing. A name opens that worker's
session. With the panel closed or the window narrow, this line is how the swarm shows.

### The sidebar

- The fold is unchanged. The captain's row gets the helm at its end, before the count
  and the chevron. With the fold turned off in Settings the helm still shows.
- The row keeps its state's mark: the helm never takes its place.
- "Show the 6 sessions it started" becomes "Show its 6 workers", and "Hide" likewise.

### A worker's session

A bar above the transcript: an arrow, the helm, "Worker of {captain's title}". It is
one button that opens the captain's session. The worker is a session like any other:
the person can write to it, stop it and archive it.

### Stopping

- **Stop all** stops the swarm: it takes every queued start out of the queue first
  (those waiting for a place and those waiting `--after` the captain or a worker), then
  stops the turn of every worker that works or waits on an answer, then the captain's
  own turn. A start taken out answers `error  stopped before it started`. A worker
  whose agent has not connected yet keeps its prompt in its queue, paused, and a start
  whose environment is still being made is not started; the environment stays. No
  confirmation: nothing is lost, and every session can be written to again.
- **Stop on the captain** (Esc, the Stop button) stops only the captain's turn, as
  today.
- **A stopped session is not woken.** After a stop, reports from the sessions it
  started wait in its queue, which is paused as a stopped session's queue is today.
  This holds for every session with workers, not only a captain, and across a restart.
  The Swarm section says "2 reports wait". They go on when the person resumes the queue
  or sends the session a message. A message another agent sends with
  `arakun agent send` still starts a turn.
- After Stop all the heading reads "6 · stopped · 1 failed", and a stopped row reads
  "Stopped by you". A worker that another session stopped with `arakun agent stop`
  reads "Stopped by {that session's title}".

### Questions from workers

Unchanged: a question waits on its openers while they work, for 3 minutes at most,
then goes up to the person on the captain's row, with the desktop notification. New
is only that the Swarm section answers it.

### States

| State | What shows |
| --- | --- |
| Empty | Swarm on, no worker yet: the helm, "No workers yet", "The captain starts them as it splits the work. Up to 4 run at once." |
| Starting | A worker whose environment is being made: the working mark and "Making its environment…" |
| Normal | Six workers: one asks, three work, one is queued, one is done |
| At the limit | Four work; three rows are queued, each with what it waits for |
| A lot | 24 workers: the open ones, "18 done" in one line, the list scrolls inside the panel; a 90-character title is cut at its end |
| Failed | The red dot, "Failed · 2m ago", and why under the title: "The turn failed: the usage limit was reached" |
| Stopped | "Stopped by you", and "2 reports wait" |
| A start refused | The transcript shows the shell call and Arakun's reply; the captain reads it and decides |
| The worker's agent needs a sign-in | It failed, as its session shows it: the red dot and the agent's line, "Claude Code is not signed in. …". The row opens the worker |
| Offline | Nothing of the swarm needs the network; a worker whose agent can't reach its model fails as any session does |
| Sandboxed project | The switch works as anywhere. A start outside the captain's project, on Workers AI, or for a session that is not its worker is refused, and the captain reads why in the shell call's reply |
| A server's session | No Swarm row and no section |
| Narrow window, large text | The panel hides as today and the line above the input carries the swarm; titles are cut at the end, the time never is |
| Light, dark, high contrast | Only `theme` tokens |

### Keys

No new shortcut. Everything is reached with Tab.

| Where | Keys |
| --- | --- |
| The Swarm heading | Enter or Space folds the section, as every section |
| A row | Enter opens the worker. Tab goes on to Deny and Allow when it asks |
| Deny, Allow | Enter or Space. Enter on the row never allows |
| Stop all | Enter or Space |
| The worker's bar | Enter opens the captain |
| The setup panel's Swarm row | Space or Enter flips the switch; the panel stays open |

After a click on a row the worker's session has the focus. After Allow or Deny the
focus stays on the row.

### Screen readers

- The Swarm heading is a button with its expanded state and the counts in its name.
- The list is a list. A row is a button named by its title, its state's word and
  what it says: "Billing routes, needs you: run npm test". A queued row is a list
  item, not a button.
- Deny and Allow are buttons named "Deny {title}" and "Allow {title}".
- A worker that starts to need you, and a worker that fails, go to the announcer.
- The setup row is a switch named "Lead a swarm" with its line as the description.
- The helm on a row is named "Captain"; on the worker's bar the button is named
  "Open the captain, {title}".

### What moves

All of it through `ui::motion`. Reduce motion snaps it, and nothing redraws while the
swarm is idle.

| When | What | With |
| --- | --- | --- |
| A worker starts | Its row grows in, and the counts change in place | `motion::Rows` |
| A worker finishes | Its row fades out while its gap closes, into the "done" line | `motion::Rows` |
| A worker starts to need you | Its row slides to the top, the rows it passes step down, and the request opens under it | `motion::Rows` |
| A worker works | The ring pulses, as every working mark | `ui::working_ring` |
| The Swarm switch | The knob springs, and the helm comes into the chip as the chip's parts do | as every switch; the setup chip's own motion |
| A card in the transcript | Comes in as tool rows do | as today |

No new piece. This design planned a `LeavingRows` for rows that go; the sidebar's
lists got `motion::Rows` first, which moves rows that come, go and change place, and
the section uses it. A queued row whose start began only closes its gap: its worker's
row grows in. The Subagents list can take `Rows` later.

## Words in the interface

New keys in `locales/en.arb`, each with its `"@key"`, drafted with `ui-copy`:

| Key | Text |
| --- | --- |
| `menu-setup-swarm` | Swarm |
| `menu-setup-swarm-lead` | Lead a swarm |
| `menu-setup-swarm-line` | Splits the work and starts up to {count} workers |
| `composer-setup-swarm` | Swarm |
| `composer-captain-placeholder` | Message the captain |
| `composer-worker-placeholder` | Message this worker |
| `palette-lead-swarm` | Lead a swarm |
| `palette-stop-leading-swarm` | Stop leading the swarm |
| `swarm-title` | Swarm |
| `swarm-empty-title` | No workers yet |
| `swarm-empty-body` | The captain starts them as it splits the work. Up to {count} run at once. |
| `swarm-stop-all` | Stop all |
| `swarm-stop-all-tip` | Stop the workers, the queued starts and the captain |
| `swarm-stopped` | stopped |
| `swarm-count-failed` | {count, plural, one {# failed} other {# failed}} |
| `swarm-row-stopped` | Stopped by you |
| `swarm-row-stopped-by` | Stopped by {name} |
| `swarm-row-starting` | Making its environment… |
| `swarm-row-waits-captain` | Waiting on the captain: {what} |
| `swarm-row-waiting` | {count, plural, one {Waiting on # worker} other {Waiting on # workers}} |
| `subagent-queued` | Queued |
| `swarm-row-queued-next` | Queued: starts when one finishes |
| `swarm-row-queued-place` | Queued: number {place} in line |
| `swarm-row-queued-limit` | Queued: waits for the 5-hour limit to drop |
| `swarm-row-queued-after` | Queued: starts after {name} |
| `swarm-open-to-answer` | Open to answer |
| `swarm-deny-label` | Deny |
| `swarm-allow-label` | Allow |
| `swarm-deny` | Deny {name} |
| `swarm-allow` | Allow {name} |
| `swarm-reports-wait` | {count, plural, one {# report waits} other {# reports wait}} |
| `swarm-limits` | At most {at_once} at once, {in_all} in all |
| `swarm-limits-tip` | Change the limits in Settings |
| `swarm-captain` | Captain |
| `swarm-worker-of` | Worker of {name} |
| `swarm-open-captain` | Open the captain, {name} |
| `swarm-started-one` | Started a worker |
| `swarm-started` | {count, plural, one {Started # worker} other {Started # workers}} |
| `swarm-started-more` | {count, plural, one {and # more} other {and # more}} |
| `swarm-started-queued` | Queued |
| `swarm-started-dropped` | Not started |
| `swarm-reported` | {name} reported |
| `swarm-report-failed` | {name} failed |
| `swarm-outline-report` | Report: {name} |
| `settings-row-swarm-at-once-title` | Workers at once |
| `settings-row-swarm-at-once-description` | How many workers of one swarm run at the same time. More starts wait. |
| `settings-row-swarm-in-all-title` | Workers in a swarm |
| `settings-row-swarm-in-all-description` | How many workers one captain can have. Archive finished ones to make room. |

Reworded, same keys: `family-show` ("Show its {count} workers"), `family-hide`. The
rows reuse `subagent_list`'s state words, its "Needs you: {what}" and its "{count}
done". The message format reads `plural` and `select` only, so a place in line is a
number.

Replies of `arakun agent` and the two notes stay English, with their `// l10n:`
comments.

## A sandboxed captain

Part 8. In a project with Sandbox agents on, every sandboxed agent reaches Arakun
through one socket, and what a request says of its sender is the sender's word. The
three threats and their answers, as built:

- **Who is asking.** Arakun gives a sandboxed session's agent a random token when it
  starts (`ARAKUN_CALLER`, `core/src/agent/caller.rs`), kept in memory while that
  process lives. `arakun` sends it with each `agent` request, as the last argument:
  private modules build `Request` values too, so it is no new field. The window
  takes the caller from the token alone (`Shell::sandboxed_agent`), and the caller
  must lead a swarm. A new worker's opener and a stop's "stopped by" are the caller,
  whatever the request says. `send`, `stop`, `log`, `status` and `--after` take the
  caller's own workers and its own tickets by whole id; any other id gets one
  answer. `approve`, `deny`, `pending` and `ls` stay refused, so the person answers
  the workers, in the Swarm section. `arakun agent pending` drops the refusal and
  prints that nothing waits, as it does with no window.
- **Where a worker may start.** In an environment the window lists under the
  caller's project, and only while a session there runs sandboxed
  (`sandbox::wanted`), read again when the session starts: a queued start comes back
  later, and a new environment has no folder before. Never on Workers AI. A
  sandboxed caller never makes the window register a project.
- **What runs outside.** The project's setup script runs in a plain terminal, on a
  checkout of a branch the sandboxed agent can write. So an environment made for a
  sandboxed captain's worker starts without it. The captain's note says so
  (`captain_note(…, sandboxed)`), and leaves out `pending`, `approve`, `deny` and
  Workers AI.

Left open: the token is in the agent's environment, as `ARAKUN_SECRET_TOKEN` is in
its MCP server's. A process that reads another sandboxed session's environment can
act as that captain, inside that captain's project.

## The phone

Part 9. The phone sees a swarm and answers its workers; it does not start one.

- The inbox row of a session carries its opener (`wire::InboxSession`, mapped through
  `phone_id` as session ids are) and whether it is a captain. A session of no swarm
  has neither field.
- The session list folds workers under their captain's row: "6 workers · 1 needs
  you". A worker that needs you keeps its own row with Deny and "Hold to allow", as
  every session that asks. The captain is the first session of a worker's line of
  openers, as in the computer's sidebar, whether or not it was told to lead. Its row
  counts as working until its workers have finished, and a search lists every worker
  on a row of its own.
- The captain's session screen lists its workers with the cards the subagents use,
  and a worker's screen names its captain.
- The phone folds whatever Settings › Appearance says about the computer's sidebar:
  that setting is the look of one window.
- `docs/privacy.md` needs no new line: it lists what the watch, the widgets and the
  Live Activity get, and none of them shows this.

## Cloud environments

Not in this plan's parts. A swarm on a server needs things the server does not have:
it sets no `ARAKUN_SESSION`, its store keeps no opener, `arakun agent start --server`
refuses `--worktree`, `--report` and `--after`, and its sandboxed agents see only the
app's socket. Part 8 solves the same question on this computer (which session is
asking, and what may it start). The design that follows it is ARAKUN-1569.

## Constraints

- **Where code lives.** The rules are plain functions in `core/src/agent/swarm.rs`:
  who is in a swarm, which places are taken, whether a start goes on, waits or is
  refused, the report's text and its reader, the two notes. No gpui, plain inputs as
  `family::Member` has. The window calls them; the server can later.
- **Platforms.** Nothing differs between Linux, macOS and Windows, except part 8:
  the sandbox is Seatbelt and bubblewrap, and Windows has none.
- **Optional parts.** No cargo feature. A swarm is a property of sessions, as the
  opener and the sidebar's fold are, and every build has those.
- **The license line.** Nothing moves between `cloud/` and the rest.
- **Storage.** `captain` on a session in `state.json`, next to `opened_by`, `reports`
  and `lean`, left out when false. Two numbers in `settings.json`, read leniently so a
  wrong type does not break the file. No new file, so nothing for `core/src/paths.rs`.
- **Docs.** `docs/features.md` ("Sessions an agent starts" becomes the swarm's
  section), `docs/cli.md` and `docs/actions.md` (generated), `docs/headless.md` (part
  8), `docs/storage-and-env.md` (`ARAKUN_SESSION`), `GLOSSARY.md`, CONTRIBUTING.md
  (the words table).
- **Privacy.** No new network call. See "The phone".

## Decided against

- **A. The switch and nothing else.** Two pull requests, but no limits, and the
  session that leads still shows shell calls only.
- **C. A Swarm tab.** One swarm in two places, the board and the captain's session.
- **Captain plans, you approve** and **you build the crew**: both put the person in
  the split, which is what the captain is for.
- **The pick on the environment, as the focus.** Every worker started there would
  become a captain.
- **Creating a queued worker's session at once.** Its environment and setup script would
  run before it has a place.
- **Limits only for sessions with the switch on.** A skill that starts sessions would
  escape them.

## Open

- The notes' wording, tuned with `bench` agent runs in part 2.
- A worker's permission request waits 3 minutes before it reaches the person as a
  notice, for its captain to answer first. A sandboxed captain can't answer, so there
  the wait is for nothing; the Swarm section shows the request at once.
- A queue that survives a restart, and starting a swarm from the phone: both wanted,
  neither in these parts.
