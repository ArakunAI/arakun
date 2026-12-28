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

**Leftover folder**:
A folder among a project's **environments** on disk that git has no worktree for. Arakun
removes one by itself only when it holds nothing but build output.
_Avoid_: stray, orphan, stale worktree

**Space**:
A plain folder Arakun keeps like a project, for work that is not code: research,
writing, planning. Git is never asked about it. It has one **environment**, the folder,
and all its **sessions** run there. **Chats** is the space Arakun keeps in its own data
folder, for sessions that need no project; "Chats" is its name, not a word for sessions.
_Avoid_: workspace, folder project, non-git project

**Session**:
One talk with an agent, and what is in it. A session belongs to one **environment**.
_Avoid_: chat, conversation, thread

**Focus**:
What a **session** is for: Code, Talk, Research, Write or Plan. It is picked before
the first prompt and tells the agent what kind of help is wanted. A **space**'s
sessions start as Talk, a repository's as Code.
_Avoid_: mode (the agent's permission level), persona, preset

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

**Swarm**:
A **captain** and the **workers** it started, working on one goal.
_Avoid_: team (a team is people), fleet, crew

**Captain**:
The **session** that leads a **swarm**. It splits the goal, starts the workers, answers
what they ask where it can, and reports to the person.
_Avoid_: orchestrator, lead, manager

**Worker**:
A **session** a **captain** started, or one a worker started. It runs in an
**environment** like any session, and the person can open it and write to it.
_Avoid_: subagent (an agent's own helper inside one session), child

**Cloud environment**:
A computer Arakun hosts for one account, which keeps that account's **sessions**
working while their own computer is off. It is a place agents run, not an
**Environment**: it holds projects, and each project has environments of its own.
_Avoid_: cloud session, cloud workspace, hosted environment

**Cloud machine**:
The hosted computer behind a **cloud environment**, with its disk. This is the word
of the people who run the service; a person using Arakun reads "cloud environment".
_Avoid_: container, instance, VM

**Sleep**:
A **cloud machine** stopping with its disk saved, to wake later where it left off.
An open **Turn** does not survive it and shows as interrupted.
_Avoid_: suspend, pause, shut down

**Build output**:
The folders of an **environment** that git ignores and a build or a package manager
makes again, such as `target` and `node_modules`. To free it is to delete them; the
environment stays.
_Avoid_: artifacts (an artifact is a page an agent made), cache, junk

**Checkpoint**:
The files of an **environment** at one moment, kept to go back to. Arakun makes one
when a **turn** starts and when it ends; a person or an agent can make one with a
name. A **cloud environment** has those too, and besides them the checkpoints of its
Servers tab, which keep its files under a name to restore or fork from.
_Avoid_: snapshot, backup, save point

**History** (of an environment):
What happened to an **environment**'s files and branches, newest first: turns, commits
and other moves made with git, edits between turns, restores, undos, syncs and
landings.
_Avoid_: operation log, timeline, reflog

**Undo** (of a history entry):
Put the files and the branch back as they were before that entry. An undo is an entry
itself, so it can be undone.

**Authorship** (of a line):
Which **session** wrote a line of a commit, with which agent and model, or that a
person wrote it between **turns**. A line nobody saw being written is "not recorded".
_Avoid_: attribution, provenance, AI blame

**Conflict forecast**:
The files of an **environment** that would conflict if it were merged now with its
base branch or with another environment. Nothing is merged to find out.
_Avoid_: conflict check, merge preview, dry run

**Sync** (of an environment):
Bring an **environment**'s branch onto its base branch as git has it now, by a rebase
or a merge. One **history** entry.
_Avoid_: update, refresh, pull

**Land** (an environment's branch):
Merge another **environment**'s branch into this one, as a captain does with its
workers' branches. One **history** entry.
_Avoid_: collect, integrate, merge in

**Fork** (of a cloud environment):
A new **cloud environment** made from a **checkpoint** of another. A session can be
forked too; that is a new session, not a new cloud environment.
_Avoid_: clone, duplicate

**Keychain**:
The secrets an account keeps for its agents, encrypted so that only its **approved
devices** and its **recovery code** open it. The system's own store is the keyring.
_Avoid_: vault, wallet, password manager

**Approved device**:
A computer or phone that can open the **keychain**. Another approved device let it in
after a person compared the numbers on both, or the **recovery code** did.
_Avoid_: trusted device, linked device

**Recovery code**:
The code that opens the **keychain** when every **approved device** is lost. It is shown
once.
_Avoid_: master password, backup key

**Unlock**:
To give a **cloud environment** the secrets of the **keychain** that are for it. Until
then, and after **Lock**, it is **locked**: its agents cannot use them.
_Avoid_: grant, share, sync

**Action**:
One thing a person can do in the window, such as splitting the tab area or closing a
tab, declared once with a stable name. A shortcut, the palette, a button or
`arakun action` runs it. The command line's own verbs, such as `arakun run`, stay
"commands".
_Avoid_: command (for an action), operation, intent

**Automation**:
Work Arakun starts for a person: a **trigger**, one or more **steps**, and where they
run. A person makes one, or an agent does after the person allows it.
_Avoid_: rule, workflow, job, routine, cron

**Trigger**:
What starts an **automation**: a schedule, something that happens, such as a pull
request being opened, or the person.
_Avoid_: condition, event (an **agent event** is something else)

**Step**:
One thing an **automation** does: an agent with a prompt, a command, a notice or a
merge. Steps go in order, and one that fails stops the rest.
_Avoid_: action (an **action** is what the window can do), task

**Run** (of an automation):
One time an **automation**'s **steps** ran, or were skipped, and how it went. It is not
a **turn**: a run can start a **session**, whose turns are its own. The section that
lists runs is titled History, and the Runs tab keeps its name: it shows GitHub's
workflow runs.
_Avoid_: execution, job

**Connection**:
Something a person installs, signs in to or sets up for Arakun to use: an agent, git,
the GitHub CLI, the Arakun account, a service such as Linear. It says how it stands
(ready, needs a **sign-in**, missing, offline) and what fixes it.
_Avoid_: integration, provider, account (for anything but the Arakun account)

**Sign-in**:
Proving to a **connection** who the person is, in its own way: a CLI's login, a page
in the browser, or a key they paste. Arakun keeps no token for a CLI's sign-in.
_Avoid_: login, auth, authentication (in the interface)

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
