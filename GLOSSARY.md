# Arakun

Arakun runs coding agents side by side, each in its own checkout. This glossary names
the concepts people and agents talk about. For words in the interface, the table under
"Words in the interface" in `CONTRIBUTING.md` is the rule; this file must not disagree
with it.

## Language

**Environment**:
A checkout to work in: the main one or a git worktree, on its own branch, with its own
**sessions**. All environments of a project share one `.git` folder and one machine.
_Avoid_: worktree (say "git worktree" only for what an environment is on disk)

**Session**:
One talk with an agent, and what is in it. A session belongs to one **environment**.
_Avoid_: chat, conversation, thread

**Turn**:
One run of the agent in a **Session**, from a prompt until the agent stops.
A turn is open while it runs or is **Waiting on you**.
_Avoid_: run, task, job

**Agent event**:
Something the agent sends during a **Turn**: a piece of a message, a tool call or
its update, or a plan.
_Avoid_: activity, update, token

**Waiting on you**:
A **Turn** paused until a person answers a permission prompt or a question.
_Avoid_: needs input, blocked, pending

**Stuck turn**:
An open **Turn** with no **Agent event** and almost no CPU use for 20 minutes,
and not **Waiting on you**.
_Avoid_: hung, frozen, dead

**Sleep**:
A cloud machine stopping with its disk saved, to wake later where it left off.
An open **Turn** does not survive it and shows as interrupted.
_Avoid_: suspend, pause, shut down

**Look**:
How Arakun is drawn: its color scheme, its shape and its sidebar. A look can be
shared as one line and taken over part by part.
_Avoid_: theme, skin, style (a style is the sidebar's)

**Approval**:
A person's Allow or Keep to a change a command asked for. The command waits for it,
and Keep leaves everything as it was.
_Avoid_: confirmation, permission (a permission prompt is an agent's, inside a **Turn**)

**Guarded setting**:
A setting a command changes only after an **Approval**: one that limits what agents
do or see, one that records what the person agreed to send, or a keyboard shortcut.
Every setting is guarded for a sandboxed agent.
_Avoid_: protected, locked, restricted

## Localization

**Locale**:
A language, sometimes with a region, that the interface can show: `de` or `pt-BR`.
English is the source locale; every other one is a translation of it.
_Avoid_: lang, culture, region

**Translation key**:
The readable name of one string in the interface, with its area first:
`settings-telemetry-title`. Every **locale** gives its own text for the same key.
_Avoid_: message id, string id, label key

## Teams

**Membership log**:
The chain of signed **entries** that says who is in a team and with which role.
_Avoid_: audit log, roster log, membership history

**Entry**:
One change to a team's members or roles in the **membership log**: create, add,
remove, leave or role. A **signer** signs it, and it names the entry before it.
_Avoid_: log record, event

**Head**:
The newest **entry** of a **membership log**, named by its position and hash.
_Avoid_: tip, latest entry

**Signer**:
The member whose device signs an **entry**. Their role before that entry decides
whether they may make the change. The `create` entry is the exception: its signer
is not a member yet, and becomes the team's first owner by it.
_Avoid_: author, actor

**First device**:
The device a member joined a team with, which the **membership log** pins by
both its keys. The member's later devices count only when they chain to it.
_Avoid_: root device, primary device
