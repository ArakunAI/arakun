# Version control for agents, on top of git

Status: approved on 2026-12-26, with "Checkpoint" as the word for a turn's files too,
checkpoints on for every project from the start, and 14 days and 300 kept until use
shows otherwise. The approach is plain git with no new engine, and ideas from jj,
git-ai and Scion.
Picture: `artifacts/agent-version-control.html`. Plan:
`docs/superpowers/plans/2026-12-26-agent-version-control.md`. Decision record:
`docs/adr/0013-version-control-for-agents-is-a-layer-on-plain-git.md`. Linear project
"Version control for agents": ARAKUN-1573 is the design, each part of the plan names
its issue.

## Why

Arakun runs many agents at once, each in an environment, all on one `.git` folder. It
leaves version control to the `git` each agent runs in its shell. Five things are
missing:

- **Going back depends on the agent.** Rewind restores files where the agent offers it
  (Droid, and Claude Code through `session/rewind`). The other agents get their
  messages back and keep their files. No agent restores what a shell command changed.
- **Nothing records what happened.** An agent that runs `git reset --hard`, a rebase
  that goes wrong, or `sed -i` over forty files leaves no trace Arakun can undo. The
  reflog covers commits, not working files, and nobody but git reads it.
- **Nobody knows who wrote a line.** `git blame` names the person whose name is on the
  commit. Which agent, which model and which session wrote it is lost at the commit.
- **Conflicts show up late.** Two environments, or two workers of one swarm, learn
  that they changed the same lines when someone merges.
- **Bringing work together is by hand.** The captain's note says "bring the branches
  together"; it has `git merge` and nothing else.

Arakun already has the start of it: `core/src/agent/shell_diff.rs` writes the working
files as a git tree when a turn starts and ends, to show what its shell commands
changed. The tree is thrown away after the diff.

## What it takes from the three projects

| From | The idea | Here |
| --- | --- | --- |
| jj | The working files are recorded all the time, without `add` or `commit` | A **checkpoint** at the start and end of every turn |
| jj | An operation log, and undo for any operation | The **history** of an environment, and `undo` |
| jj | Import what plain `git` did, on each command | Arakun reads HEAD and the branch at each checkpoint and records the move |
| jj | A conflict does not stop the work | Conflicts are found before a merge and handed to a session; git still needs them in the files |
| jj | Descendants follow when their parent is rewritten | **Sync** brings an environment onto its moved base, on request |
| git-ai | Each line linked to its agent, model and session | **Authorship**, worked out from the checkpoints |
| git-ai | One note per commit on `refs/notes/ai`, in an open format | The same ref and format (Git AI Standard 3.0.0), so `git ai blame` reads Arakun's notes and Arakun reads git-ai's |
| Scion (Anthropic) | A record per change that costs what the change costs | A checkpoint hashes only files changed since the last one (the index copy does this today) |
| Scion | A ref moves by compare-and-swap | Every ref Arakun moves is moved with its expected old value |
| Scion | Blame and history are derived data, asked for through an interface | `arakun vcs … --json`, answered from the history and the notes |
| Scion | No lock on merging: test after, agents fix conflicts | A landing that conflicts goes to a session to fix, and the project check runs after |
| Scion (Google) | One agent, one worktree, one branch | Arakun's environments already are that |

"SCION" is read as Anthropic's source control ("Redesigning source control at
Anthropic", 2026-10-13), which is not open source. Its server side (changesets in a
log, Spanner, a virtual working copy) is not copied: a person's repository here is a
git repository on their disk.

## What it does not do

- Replace git, or stand between an agent and `git`. Agents keep running the git they
  know. No wrapper, no git hooks, no hooks written into an agent's settings.
- Store anything outside the repository's `.git` folder, or change a commit a person
  or agent made. No new header, no trailer.
- Keep a conflict inside a commit as jj does. Git's tools do not read that.
- Rebase anything on its own. Sync and landing start when a person or an agent asks.
- Cover a space that is a plain folder. Git is never asked about one.
- Push, or force-push, to take something back. Undo of a pushed commit moves the local
  branch and says the remote still has it.
- Send prompts or transcripts anywhere. A note names the session; the transcript stays
  where it is.

## Words

`GLOSSARY.md` and the table under "Words in the interface" in CONTRIBUTING.md change:

- **Checkpoint** (changed): the files of an **environment** at one moment, kept to go
  back to. Arakun makes one when a **turn** starts and when it ends; a person or an
  agent can make one with a name. A cloud environment's checkpoint keeps the rest of
  its disk too. _Avoid_: snapshot, backup, save point (as today).
- **History** (new): what happened to an **environment**'s files and branches, newest
  first: turns, commits and other moves made with git, restores, syncs and landings.
  _Avoid_: operation log, timeline, reflog.
- **Undo** (new, of a history entry): put the files and the branch back as they were
  before that entry. Undo is an entry itself, so it can be undone.
- **Authorship** (new): which **session** wrote a line, with which agent and model, or
  that a person wrote it. _Avoid_: attribution, provenance, AI blame.
- **Sync** (new): bring an environment's branch up to date with its base. The Changes
  panel's ahead and behind counts keep their own words.
- **Land** (new): bring an environment's branch into another branch, such as a
  worker's into its captain's. _Avoid_: gather, integrate. "Merge" stays for the git
  merge into the main checkout the Changes panel already offers.

The code says `vcs`, `Checkpoint`, `Op` and `Authorship`.

## The design

All of it is in `core/src/vcs/`, on the git CLI through `git::git`, so the app, a
paired server and a cloud environment do the same. Nothing here needs a window.

### Checkpoints

A checkpoint is a commit nobody sees:

- **Tree:** the working files, tracked and untracked but not ignored, written through
  a copy of the index as `shell_diff::snapshot` does. Files over 1 MB stay out, as
  today, and the checkpoint lists them.
- **Parent:** the commit HEAD was at. So a checkpoint can be given to `git diff`,
  `git merge-tree` and `git blame` like any commit, uncommitted work included.
- **Message:** one line, then `Arakun-Session`, `Arakun-Turn`, `Arakun-Kind`
  (`turn-start`, `turn-end`, `named`, `before-restore`) and `Arakun-Branch`.
- **Author:** a fixed `Arakun <checkpoint@arakun.invalid>`, never signed
  (`git commit-tree`, no hooks run).
- **Ref:** `refs/arakun/checkpoints/<environment>/<number>`, where `<environment>` is
  the worktree's name in `.git/worktrees`, or `main`. The ref keeps the objects from
  git's cleanup. Refs outside `refs/heads` are not pushed and not shown as branches.

Tried and rejected: git's per-worktree refs (`refs/worktree/…`). On git 2.54
`git gc --prune=now` run from another checkout deleted the commits they pointed to,
and the next `gc` in that worktree failed with "bad object".

When the files and HEAD are what the last checkpoint has, no new one is made: the end
of one turn is usually the start of the next.

**When:** at the start and end of every turn (`Thread`, where `turn_tree` is set
today), before every restore, and on `arakun vcs checkpoint <name>`. Not after each
tool call: the edit tools already report their diffs, and a checkpoint of a large
checkout costs tens of milliseconds.

**How long:** a checkpoint's ref is deleted after 14 days, and at most 300 are kept
per environment; a named one and the newest always stay. Arakun looks for old ones
every fiftieth checkpoint of an environment. Removing an environment
(`git::remove_worktree`) deletes its refs and its history file. Git's own cleanup then frees
the objects.

### History

One file per environment, `<git common dir>/arakun/history/<environment>.jsonl`. One
line per entry, written with a single append under a lock file, since the window and
an `arakun vcs` in an agent's shell both write it. Which turns are open is kept beside
it, one file per turn in `arakun/turns/<environment>/`, so every process knows:

```json
{"n": 41, "at": 1798300000, "kind": "turn", "session": "…", "turn": 7,
 "agent": "claude", "model": "claude-opus-5-6",
 "before": {"head": "a1b2…", "branch": "feat/x", "checkpoint": "c3d4…"},
 "after":  {"head": "e5f6…", "branch": "feat/x", "checkpoint": "0718…"},
 "commits": ["e5f6…"], "files": 6}
```

Kinds:

| Kind | Made when |
| --- | --- |
| `turn` | A turn ends; `before` is its start checkpoint. |
| `git` | HEAD or the branch moved and no turn was open: a person's commit, a pull, a checkout. Found at the next checkpoint or when `git_watch` reports a ref change. |
| `edit` | The files changed between two turns. A person's edits, or a terminal's. |
| `restore`, `undo` | Files, and for undo the branch, were put back. |
| `sync`, `land` | See below. |
| `named` | A checkpoint with a name. |

What an agent does with `git` inside its turn (a commit, a rebase, a reset) is part of
that turn's entry: `commits` lists the commits that are new on the branch, and
`before.head` holds what a reset or rebase left behind.

Two sessions can have turns open in one environment at the same time. Each gets its
own entry, and both are marked `shared`: the files one of them changed cannot be told
from the other's by checkpoints alone. Undo of a shared entry asks first and names
the other session.

### Restore and undo

- **Restore** puts files back as a checkpoint has them: all of them or the paths
  named. It takes a `before-restore` checkpoint first. Files the checkpoint does not
  have and the newest one does are deleted. Files left out for their size, and
  ignored files, are not touched; the reply lists the former. HEAD does not move.
- **Undo** of an entry restores its `before` checkpoint, and if the entry moved the
  branch, moves it back with `git update-ref <branch> <before.head> <after.head>`,
  then `git reset` (mixed) so the index agrees. The old value in `update-ref` is the
  compare-and-swap: if the branch moved again since, undo stops and says what moved
  it. Undo of an older entry with entries after it restores only the files that entry
  changed and no later entry touched, and lists the rest.
- **Nothing is lost by it.** A restore or undo is an entry with a checkpoint before
  it, so undoing it brings everything back.
- **A branch that was pushed:** undo moves the local branch and says that the remote
  still has the commits. It never pushes.
- **A turn that is open:** refused for a person and for any other session; stop the
  turn first. The agent of that turn may undo: with no entry named it goes back to
  where its turn started, files and branch, and writes no entry, since the turn's own
  entry will say what it changed in the end.

**Rewind** uses it. Going back to before a prompt restores that turn's start
checkpoint for every agent, and the agent's own rewind is asked only for the
messages. The rewind card lists the files from the two checkpoints, shell changes
included.

### Authorship

Worked out from what Arakun already records, with no hook in any agent:

1. Between two checkpoints of a `turn` entry, the changed lines are that session's.
   Between turns (`edit`), they are the person's. In a `shared` stretch, where two
   turns ran at once, lines are left without an author (later: the edit tools' own
   diffs, `Entry::Tool`, can say which session wrote which lines).
2. When a commit appears on the branch, Arakun runs `git blame` for each file the
   commit changed over a chain: the commit's parent, the checkpoints taken since the
   files last had nothing uncommitted, then the commit. A file given to `git blame -S`
   says which follows which, so no extra commit is made. Each added line gets the
   writer of the checkpoint that introduced it. Only a commit made in the environment
   is noted: the list of what HEAD did says whether it came from `git commit`, from a
   rebase or cherry-pick, or from a pull.
3. The result is one git note on the commit, on `refs/notes/ai`, in the Git AI
   Standard 3.0.0 format: per file, `s_<session>::t_<turn> <ranges>` lines, then
   `---`, then JSON with `schema_version: "authorship/3.0.0"`, `base_commit_sha` and
   `sessions` (`agent_id`: tool, id, model). The session key is git-ai's:
   `s_` and 14 hex digits of SHA-256 of `<tool>:<session id>`. Lines a person wrote get
   the `h_` key. No prompt text and no `messages_url`.

**When commits are rewritten:**

- Amend and rebase: git copies the note itself when `GIT_NOTES_REWRITE_REF` is
  `refs/notes/ai`. Arakun sets it for the git it runs and in the environment of every
  agent and terminal it starts. Tried: the note followed an amend and a rebase.
- A rebase that changed the lines around, a squash, a cherry-pick: git does not copy,
  or copies line numbers that no longer fit. When Arakun sees a new commit without a
  note (or with a copied one whose `base_commit_sha` is not its parent), it works the
  note out again: from the checkpoints when they cover it, else from the notes of
  the commits it replaced (those that left the branch, and those HEAD was on that
  were written at the same time). A diff of the old commit with the new one says
  which line is which.
- A commit made where Arakun was not running gets no note. Its lines read as "not
  recorded", never as a person's.

**git-ai on the same repository:** when the `git-ai` daemon is installed and has the
repository, Arakun writes no notes and only reads them. Two writers of one note per
commit would overwrite each other.

**Sharing:** notes stay in the local repository. A project setting, off at first,
"Share authorship with the repository", pushes and fetches `refs/notes/ai` with the
branch. Without it nothing about authorship leaves the computer.

**Reading it:** `arakun vcs blame <file>` and `arakun vcs stats [<range>]`; in the
window, a column beside the lines in the file view and the diff, and one line a
person can add to a pull request's description ("Agents wrote 62% of the added
lines"), off unless asked for.

### Conflicts, before they happen

`git merge-tree --write-tree <a> <b>` merges two commits without a checkout and says
which files conflict. A checkpoint is a commit, so work that is not committed counts.

- **Against the base:** each environment's newest checkpoint against its base branch.
- **Against each other:** the environments of one swarm, pair by pair, and any two
  environments whose changed files overlap (a cheap check of names first).

It runs when a turn ends and when a base moves, off the main thread, at most once per
environment per 30 seconds. The answer is a list of files per pair. Git older than
2.38 has no `--write-tree`; there the forecast is off and says why.

It shows as a mark on the environment's row and in the Swarm section ("Conflicts with
<environment> in 2 files"), and a captain reads it with `arakun vcs conflicts`.

### Sync and land

Both are one history entry, so one undo takes either back.

- **Sync** brings an environment's branch onto its base as it is now: a rebase, or a
  merge where the project is set to merge. Arakun tries it first with `merge-tree`.
  Clean: it runs. Not clean: it asks, then starts it and tells a session of that
  environment which files conflict and how to go on. Dirty files are checkpointed
  and stashed under a unique tag first, by its SHA, as AGENTS.md asks.
  It never passes `--update-refs`: other environments' branches do not move. Their
  rows say "behind its base" and each is synced on its own.
- **Land** brings one environment's branch into another's, for a captain collecting
  its workers: `arakun vcs land <worker>…` lands them one at a time, those the
  forecast calls clean first, each as a merge commit. At the first conflict it stops,
  leaves that merge in the files, and says which worker and which files. After a
  clean landing it runs the project check when one is set and reports the result; a
  red check does not take the landing back, undo does.

The captain's note gains two lines: read `arakun vcs conflicts` before splitting
further, and collect the workers with `arakun vcs land`.

### The commands

`arakun vcs` for people and agents; every one takes `--json`, and `--env <name>` for
an environment other than the folder it runs in.

| Command | What it does |
| --- | --- |
| `arakun vcs log [-n N]` | The history, newest first |
| `arakun vcs show <n>` | One entry: its files, commits, session |
| `arakun vcs diff <n> [<m>]` | What an entry changed, or what changed between two |
| `arakun vcs checkpoint <name>` | A named checkpoint, now |
| `arakun vcs checkpoints` | The checkpoints kept |
| `arakun vcs restore <n> [<path>…]` | Files back as they were after entry `n`; `--checkpoint <n>` for a checkpoint |
| `arakun vcs undo [<n>]` | The newest entry, or entry `n`, taken back |
| `arakun vcs blame <file>` | Who wrote each line |
| `arakun vcs stats [<range>]` | Lines by agent, model and person |
| `arakun vcs conflicts` | What this environment would conflict with |
| `arakun vcs sync` | Onto the base |
| `arakun vcs land <environment>…` | Their branches into this one |

The commands run git in the folder they are called from and need no window, so a
sandboxed agent runs them as it runs `git`. `sync` and `land` wait for the sandboxed
captain work in the Swarm plan (its part 8).

Agents are told in one short note, with the first prompt: Arakun keeps checkpoints,
`arakun vcs undo` takes back a mistake, so there is no need for `git stash` or a WIP
commit to be safe.

### In the window

Each of these gets its states and a mockup from `design-ui` before it is built.

- **History**, a section of the Changes panel under the changes: one row per entry
  with what it was, who, when and how many files. A row opens its diff. Its actions
  are Undo and "Restore files to here".
- **Rewind card:** the same card, with the file list from checkpoints.
- **Authorship:** a narrow column in the file view and the diff, with the agent's
  logo or the person's mark, and the session, model and time on hover. Clicking opens
  the session at that turn when it still exists.
- **Conflicts:** a mark on the environment's row in the sidebar and a line in the
  Swarm section; it opens the list of files and offers Sync.
- **Settings › Version control:** checkpoints on or off per project, how long they are
  kept, and "Share authorship with the repository".

### Servers, cloud environments and the phone

`git_call::Call` gains `History`, `EntryDiff`, `Restore`, `Undo`, `Blame`,
`Conflicts`, `Sync` and `Land`, so a server's environment answers as a local one. A
turn on a server makes its checkpoints there. In a cloud environment the checkpoint of
a turn is this one; the named checkpoint that keeps the whole disk in R2 stays as it
is. The phone shows the history and offers Undo, in a later part.

## Constraints

- **Where code lives:** `core/src/vcs/` (`checkpoint.rs`, `history.rs`, `restore.rs`,
  `authorship.rs`, `note.rs`, `forecast.rs`, `land.rs`). `shell_diff` keeps its diff
  and takes its trees from `vcs::checkpoint`. The app adds `arakun vcs` in
  `src/control.rs` and the views in `src/shell/`. Nothing through `host.rs`: the
  server does the same as the app.
- **Platforms:** the git CLI on Linux, macOS and Windows; no `cfg`. `merge-tree
  --write-tree` needs git 2.38, the rest 2.25. iOS and Android show what the relay
  sends.
- **Optional parts:** none. Rewind depends on it, so it is in every build.
- **License:** nothing in `cloud/`. The git-ai format is implemented from its public
  specification; no code is copied from git-ai (Apache-2.0) or jj (Apache-2.0).
- **Sandboxed projects:** every call goes through `git::git`, pinned and without
  hooks. A sandboxed agent can write `.git`, so it can delete checkpoint refs or edit
  the history of its own repository; the history is a convenience, not a guard.
- **Storage and docs:** `refs/arakun/checkpoints/`, `refs/notes/ai` and
  `.git/arakun/history/` are in the repository, not in Arakun's folders, so they go in
  `docs/features.md` under a new "Version control" heading rather than in
  `core/src/paths.rs`. The commands go in the table generated from `src/control.rs`.
- **Privacy:** a section "Version control" in `docs/privacy.md`. Checkpoints hold
  every file git does not ignore, a secret that is not ignored included, in `.git` on
  this computer, as the turn trees do today. They are never pushed. A note holds the
  agent, the model, a hash of the session's id and line numbers, and leaves the
  computer only with the sharing setting on.
- **Speed:** a checkpoint hashes only files changed since the index was written. The
  history file is read from its end. `bench` measures a turn's start and end on a
  checkout of 50,000 files before part 1 merges; the budget is what the two trees
  cost today plus one `commit-tree` and one `update-ref`.
- **Other environments:** refs and files carry the environment's name, and Arakun
  moves no ref it did not read first.

## Decided against

- **jj as the engine (`jj-lib`, colocated).** It does not support git worktrees, which
  every environment is, nor hooks, submodules or LFS. Its format may change before
  1.0. Agents would still run plain `git` beside it.
- **Running git-ai itself.** It needs hooks in each agent's settings and a daemon that
  reads git's trace events. Arakun already sees each turn and each edit; it only
  needs the format.
- **A wrapper named `git` on the agent's PATH.** Every agent's git call would pass
  through Arakun's code, and one bug there breaks all of them.
- **A checkpoint after every tool call.** More exact authorship in shared stretches,
  for a `git add` of the whole checkout dozens of times a turn.
- **A trailer or header on commits** for session and turn. It changes what the person
  pushes; a note does not.

## Open

- The 14 days and 300 checkpoints: to be set from what `bench` and a week of use show
  in `.git` size.
