# Version Control for Agents Implementation Plan

**Goal:** Arakun keeps the files of every environment at each turn, records what
happened to its files and branches, takes any of it back, knows which session wrote
each line, says which environments would conflict, and brings their branches
together. Agents and people keep using plain `git`.

**Architecture:** `core/src/vcs/` on the git CLI. A checkpoint is a commit of the
working files under `refs/arakun/checkpoints/<environment>/<n>`, made where
`shell_diff::snapshot` is called today. The history is one JSON line per entry in
`<git common dir>/arakun/history/<environment>.jsonl`. Authorship is `git blame` over
a chain of checkpoints, written as a note on `refs/notes/ai` in the Git AI Standard
3.0.0 format. The conflict forecast is `git merge-tree --write-tree` between
checkpoints. The window, `arakun vcs` and a paired server all go through
`git_call::Call`.

**Spec:** `docs/superpowers/specs/2026-12-26-agent-version-control-design.md` ·
picture `artifacts/agent-version-control.html` · decision record
`docs/adr/0013-version-control-for-agents-is-a-layer-on-plain-git.md` · Linear project
"Version control for agents": ARAKUN-1573 is the design, each part below names its
issue.

## Global constraints

- No git call outside `git::git` / `git_hooked`: pinned, no hooks in a sandboxed
  project, every call with a time limit.
- Arakun moves a ref only with its expected old value (`git update-ref <ref> <new>
  <old>`), and never a branch of another environment.
- Nothing is pushed, and no commit a person or agent made is changed.
- No bare `git stash`: `git stash push -u -m <unique tag>`, found again by its SHA.
- Tests build their repositories in a temp folder with `git init`, set `user.name`
  and `user.email` there, and run on Linux, macOS and Windows.
- A project with checkpoints turned off behaves as today: `shell_diff` still gets its
  two trees, and nothing is kept.
- New text in `locales/en.arb` with its `"@key"`; replies of `arakun vcs` are English
  with their `// l10n:` comment. `words_lint`: "checkpoint", "history", "authorship",
  never "snapshot" or "operation log" in a string.
- Each part: `tools/rustfmt.sh --check`, clippy with `-D warnings`
  (`--no-default-features --features extras`), the tests named in the part, the four
  interface lints and `arakun dev` screenshots in dark and light where it draws, and
  `anti-slop` before the pull request.
- One pull request per part, in one stack in this order. Parts 5, 8 and 10 start with
  `design-ui` and wait for a yes on the mockup.

## Part 1: Checkpoints

`feat(vcs): keep the files of an environment at each turn` · ARAKUN-1575

1. **`core/src/vcs/mod.rs`, `core/src/vcs/checkpoint.rs`** (new, test first).
   `environment_of(dir) -> String` (the name under `.git/worktrees`, or `main`).
   `Checkpoint { commit, tree, head, branch, big, n }`. `take(dir, Meta) ->
   Option<Checkpoint>` writes the tree as `shell_diff::snapshot` does, then
   `commit-tree -p <HEAD>` with the trailers and `update-ref
   refs/arakun/checkpoints/<environment>/<n> <commit> ""`. It returns the newest one
   instead when its tree and HEAD are the same. `list(dir)`, `newest(dir)`.
2. **`core/src/agent/shell_diff.rs`**: `Snapshot` is built from a `Checkpoint`; its
   own tree writing moves to `checkpoint.rs`. `changes` stays.
3. **`core/src/agent/thread.rs`** (`turn_tree`, `diff_shell_changes`): take a
   checkpoint with the session, the turn number and `turn-start` / `turn-end`. The
   end one is taken after every turn, not only one that ran a shell command.
4. **Keeping:** `checkpoint::prune(repo, now)` (14 days, 300 per environment, never a
   named one or the newest), called from `take` each time an environment's count
   passes a multiple of 50, so the app, a server and a cloud environment all do it.
   `git::remove_worktree` deletes the environment's refs.
5. **Setting:** `general.checkpoints`, on at first (`core/src/settings.rs`), for all
   projects until Settings › Version control has a row per project (part 5). Off,
   the turn's trees are written and not kept.
6. **Tests:** untracked and deleted files are in the tree; an ignored file and one
   over 1 MB are not, and the big one is listed; the index is untouched; an unchanged
   checkout gives the same checkpoint; a repository with no commit; `git gc
   --prune=now` from another worktree keeps a checkpoint; prune keeps named ones;
   removing a worktree removes its refs.
7. **Check:** `cargo test --locked --no-default-features -p arakun-core vcs
   shell_diff`, `cargo test … --bin arakun thread`, and `tools/bench/bench.py perf`
   for a turn's start and end on a 50,000-file checkout, table in the pull request.

## Part 2: History

`feat(vcs): record what happens to an environment's files and branches` · ARAKUN-1576

1. **`core/src/vcs/history.rs`** (new, test first). `Entry { n, at, kind, session,
   turn, agent, model, before, after, commits, files, shared, name }`, `State { head,
   branch, checkpoint }`, `Kind`. `append(dir, entry)` is one `write` on a file
   opened for append; `read(dir, limit)` reads from the end and skips a line it
   cannot parse.
2. **`record(dir, checkpoint, Meta)`**: compares with the last entry's `after`. A
   turn's end makes `turn`; a moved HEAD or branch with no turn open makes `git`;
   changed files alone make `edit`. `commits` is `rev-list <before.head>..<after.head>`
   capped at 50.
3. **Callers:** the turn's end in `thread.rs`; `src/git_watch.rs` when HEAD or a ref
   changed and no turn is open in that environment (debounced with the Changes
   list's refresh). Two open turns mark both entries `shared`.
4. **`git::remove_worktree`** deletes the history file.
5. **Tests:** a turn with a commit; a turn with `git reset --hard`; a rebase (the
   branch's old tip is in `before`); a person's commit between turns; edits between
   turns; two overlapping turns; a torn last line.
6. **Check:** `cargo test --locked --no-default-features -p arakun-core vcs`.

## Part 3: Restore, undo and `arakun vcs`

`feat(vcs): take back anything an agent did with arakun vcs undo` · ARAKUN-1577

1. **`core/src/vcs/restore.rs`** (new, test first). `plan(dir, target, paths) ->
   RestorePlan { write, delete, skipped_big, conflicts }` and `apply`. `apply` takes a
   `before-restore` checkpoint, runs `git restore --source=<checkpoint> --worktree`
   for the written paths, deletes the rest, and appends a `restore` entry.
   `undo(dir, n)`: the plan for `before.checkpoint`, the branch back by
   compare-and-swap, `git reset`, an `undo` entry. Refused while a turn is open. An
   older entry restores only files no later entry touched.
2. **`core/src/vcs/cli.rs`**: `arakun vcs log | show | diff | checkpoint | checkpoints
   | restore | undo`, `--json`, `--env`, run in the folder it is called from
   (`src/control.rs` hands `vcs` to it as it hands `mem` to memory). No window and no
   socket: a sandboxed agent runs it as it runs `git`.
3. **Open turns between processes:** `history::open_turn` writes a file per open turn
   in `.git/arakun/turns/<environment>/`, and appends take a lock file. The
   `git_call::Call`s move to part 5, the first to read them over a connection.
4. **Docs:** `docs/features.md` "Version control"; the command table through
   `ARAKUN_BLESS=1`; `GLOSSARY.md` and CONTRIBUTING.md's word table (Checkpoint,
   History, Undo); the ADR.
5. **Tests:** undo of a turn that edited, created and deleted files; undo of a turn
   that committed; undo of a `git reset --hard` brings the commits back; undo of an
   undo; the branch moved since (refused, names what moved it); a pushed branch (the
   warning); an untracked file made after the checkpoint is deleted, an ignored one
   is not; restore of two paths only.
6. **Check:** `cargo test … -p arakun-core vcs git_call`, `cargo test … --bin arakun
   control`.

## Part 4: Rewind for every agent

`feat(agent): rewind restores files for every agent` · ARAKUN-1578

1. **`core/src/vcs/restore.rs`**: `plan_since_turn(dir, session, turn)`, the files
   that session's turns changed from that turn on, as they were before it, and
   `put_back_recorded`, a restore with its checkpoint and history entry.
2. **`core/src/agent/acp.rs`**: the rewind plan takes its files from the history when
   it knows the turns (`acp_rewind_from_history`), and falls back to the diffs the
   transcript kept. An agent that cannot fork may rewind too (`can_rewind`,
   `acp_rewind_point`): its files go back and the prompt opens in a new session.
3. **Droid** keeps its own rewind: it restores its files itself and is asked as before.
4. **`locales/en.arb`:** `agent-view-cards-rewind-body-fresh`, for the new session that
   starts without the earlier messages.
5. **Tests:** turns of two sessions, a binary file, a turn the history does not know
   (`a_rewind_takes_back_a_sessions_turns_from_one_on`); the existing rewind tests.
6. **Check:** `cargo test … --lib -- vcs agent::`, the interface lints.

## Part 5: History in the Changes panel

`feat(app): show an environment's history and undo from it` · ARAKUN-1579

As built (mockup: `artifacts/version-control-screens.html`, approved):

1. **`git_call::Call`** gains `History`, `EntryDiff`, `Undo` and `Restore`, with
   `HistoryPage` and `PutBack` as answers, so a server's environment answers as a
   local one does.
2. **`src/shell/history.rs`** (new): the section under the files of the Changes tab,
   folded at first. Rows, the open row's actions, the note after an undo, "Show
   older", and the keys. It is read again when the files or the branch move.
3. **`TabKind::EntryDiff`**: the tab that shows what one entry changed.
4. **Actions** `history-undo` and `history-restore` (`--entry`), run through
   `run_action`.
5. **Settings › General:** the Checkpoints switch. The Version control page with the
   per-project settings comes with part 7.
6. **Motion:** the open row's actions enter with `motion::enter`, the note with
   `motion::rise`.

## Part 6: Authorship

`feat(vcs): record which session wrote each line` · ARAKUN-1580

As built:

1. **`core/src/vcs/note.rs`** (new): read and write of the Git AI Standard 3.0.0
   note. `session_key(tool, id)`, `trace_key(seed)`, `human_key(identity)`, ranges,
   `Note::parse` and `Note::text`. Tests on the example in git-ai's specification.
2. **`core/src/vcs/authorship.rs`** (new): `record(dir, entry)` writes the notes of
   the commits an entry brought. Per commit: the lines it adds (`git show -U0`), then
   `git blame -S <file>` over the chain parent → checkpoints → commit. The `-S` file
   tells git which commit follows which, so no extra commit is made. The chain goes
   back from the entry's start to the newest checkpoint with nothing uncommitted, 64
   at most. A checkpoint's lines belong to the history entry that ends at it; the
   oldest checkpoint's lines were there before and are not recorded.
3. **Only commits made here.** The list of what HEAD did (`git log -g`) says how a
   commit came: `commit` (what the checkpoints do not have is the entry's writer's),
   a rebase, cherry-pick or revert (lines come from other commits), anything else (a
   pull, a merge, a checkout: no note).
4. **Rewritten commits:** lines no checkpoint names are looked up in the notes of the
   commits the new one replaced: those the entry took off the branch, and those HEAD
   was on that were written at the same time. `git diff -U0 <old> <new>` says which
   line of the old commit each line is. A note git copied that fits no line is removed.
5. **Caller:** `history::append`, after the entry is written.
6. **`GIT_NOTES_REWRITE_REF=refs/notes/ai`** in `git::git` and in `control::export_env`
   (what agents and terminals inherit), unless the user set their own.
7. **`arakun vcs blame <file>`, `arakun vcs stats [<range>]`.** `Call::Blame` and
   `Call::Stats` come with part 8, which shows them.
8. **Tests:** agent, person and second agent in one file; a commit of half the
   changes; lines from before Arakun looked; two turns at once; amend; rebase onto a
   base that moved the lines; squash; cherry-pick; a commit from another environment;
   git-ai's folder.
9. **Docs:** `docs/privacy.md` "Authorship", `docs/features.md` "Authorship", the
   glossary's Authorship.

Left for later: in a stretch where two turns ran at once, the edit tools' own diffs
could name the writers; now those lines are not recorded. A cherry-pick of a commit
HEAD was never on here is not recorded either.

## Part 7: Sharing authorship

`feat(vcs): share authorship with the repository when asked` · ARAKUN-1581

As built:

1. **The switch** is git's own setting `arakun.shareAuthorship` in the repository's
   config, off unless set: it holds on a server and in a terminal too, and needs no
   state of the app. `arakun vcs share [on|off]` reads and sets it.
2. **`core/src/vcs/share.rs`** (new): `push(dir, remote)` after `git::push`,
   `fetch_all(dir)` after `git::fetch` and `git::pull`. A fetch lands in
   `refs/notes/ai-remote/<remote>` and is merged with `git notes merge -s ours`: the
   format has one note per commit, so two notes cannot be joined.
3. **Tests:** two clones and a bare remote: nothing sent or fetched while off; notes
   for different commits from both sides; a commit both sides noted.
4. **Docs:** `docs/privacy.md`, `docs/features.md`.

With part 8: the switch on the project's page in Settings, and the stats line in the
pull request form.

## Part 8: Authorship in the file view and the diff

`feat(app): show who wrote each line` · ARAKUN-1582

As built:

1. **`Call::Blame { path }`** (`core/src/git_call.rs`, `GitAt::blame`): the
   `authorship::Line`s of a file without their text, here or on a server. Lines not
   committed yet get their writers from the checkpoints (`authorship::uncommitted`).
2. **`src/shell/authorship.rs`** (new): a button in the header of a file tab and of a
   followed file's diff tab shows a bar beside each line: the accent color for an
   agent, a quiet one for a person, none where no writer is recorded. Hovering names
   the agent, its model and the commit; a click opens the agent's session when the
   environment still has it. A file tab's header gives each writer's part in percent.
   In a diff only added lines get a bar. Off for each tab until asked for, and asked
   again when the tab reloads.
3. **Action** `toggle-authorship` for the tab in front, without a default key.
4. **Settings › Project › Share authorship**: the switch for `arakun vcs share`.
5. **Tests:** the parts and the hover's words, which tabs can show writers, the call.

One color stands for every agent, as the theme has no color per agent; the hover
names it. The pull request form's line of stats is not built.

## Part 9: The conflict forecast

`feat(vcs): say which environments would conflict before a merge` · ARAKUN-1583

As built:

1. **`core/src/vcs/forecast.rs`** (new): `against(dir, ours, theirs)` gives the
   files that would conflict, with `git merge-tree --write-tree --name-only
   --no-messages -z`. `of(dir, ours)` compares an environment with its base branch
   and with the newest checkpoint of every other environment (30 at most), and
   answers `Off::OldGit` for a git before 2.38.
2. **`arakun vcs conflicts [--json] [--env <name>]`**: takes a checkpoint of the
   files as they are now (HEAD when checkpoints are off) and prints the forecast.
3. **Tests:** two environments with uncommitted edits to the same line; edits to
   different files and a rename against an edit; a base that moved; a commit git does
   not know; git's version.

The runner in the window (on a turn's end and a base's move, at most once per
environment per 30 seconds, swarm pairs first) and `Call::Conflicts` come with part
10, which shows the forecast.

## Part 10: Conflicts, sync and land in the window

`feat(app): show conflicts between environments and sync or land from there` · ARAKUN-1584

As built:

1. **`core/src/vcs/land.rs`** (new): `sync(dir, onto, how, start, me)` and
   `land(dir, names, me)`. A sync forecasts first and changes nothing when it would
   conflict, unless `start` is set. Uncommitted changes are set aside with
   `git stash create` (a commit no list holds, so the shared stash list is not
   touched) and applied after. The rebase runs with the user's hooks and
   `--no-update-refs`. A landing merges with `--no-ff`, clean ones first, and stops at
   the first conflict. Each is one `sync` or `land` entry between two checkpoints;
   `restore::undo` stops a rebase or merge that is still open before it moves back.
2. **`arakun vcs sync [--merge] [--start] [--onto <branch>]`**,
   **`arakun vcs land <environment or branch>…`**, and `Call::Conflicts`, `Call::Sync`,
   `Call::Land` with their replies `Conflicts` and `Landing`.
3. **The window** (`src/shell/conflicts.rs`, new): the forecast runner (a turn's end, a
   branch or base that moved, 30 seconds apart at least), the mark on an environment's
   row, the Conflicts section of the Changes tab with Sync and Land, the note with
   Undo, "Start and resolve" and "Run check". Actions `sync-base`, `sync-base-start`,
   `land-branch`.
4. **Agents' notes:** the captain's note names `arakun vcs conflicts` and
   `arakun vcs land`; every agent's note of commands gains one line on `arakun vcs`.
5. **Tests:** a clean sync and its undo; a sync with uncommitted files that leaves
   the stash list alone; a conflicting sync (the files, the prompt, undo brings the
   branch back); a branch at the same commit that does not move; landing three workers
   where one conflicts; a branch by name and the refusals; the commands and the calls;
   the notes the window shows.

Different from the plan: the Session tab's Swarm section arrived on `main` while
this part was built, so the forecast's line and Land are in the Conflicts section,
and Land shows there for a session that leads a swarm. Moving them to the Swarm
section is a follow-up. The project check after a landing is offered as a button (and as a
line in the command's answer), not run on its own: `arakun vcs` has no window to
ask for the command. A file in the list does not open a diff against the other
side. The notes were not tuned with `bench` agent runs.

## Part 11: Servers, cloud environments and the phone

`feat(phone): show an environment's history and undo from the phone` · ARAKUN-1585

As built:

1. **Server:** the daemon runs any `Call` in a folder of its own, so it answers the
   new ones as they are; `core/src/phone/mod.rs` tests that each reads as a device
   sends it over `ClientMsg::Git`. Its turns take checkpoints since part 1.
2. **This computer answers a phone** (`Shell::phone_git`) for `History` and `Undo` in
   one of its own environments; every other call is still refused there.
3. **Cloud:** `docs/features.md` and the glossary say a turn's checkpoint and the
   named checkpoint of the Servers tab apart.
4. **Phone** (`mobile/`): `src/lib/history.ts` (a row's words, how an undo ended),
   `History` in the model and the link (`history` and `undo` become numbered git
   calls), `src/screens/session/History.tsx` under the files in the Changes sheet and
   panel, Undo after a question; the rebuilt `mobile/dist`.

Not built: the history on the watch, and a diff of an entry on the phone.

## After these parts

- A checkpoint after each tool call for agents that report none of their edits.
- The forecast against open pull requests of the repository, not only local
  environments.
- Authorship for commits made outside Arakun, from git-ai's own notes when fetched.
