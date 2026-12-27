# Clean up environments

Status: approved on 2026-12-28, with its mockup (`artifacts/clean-up-environments.html`).
Issues: ARAKUN-1621 to ARAKUN-1625, one per part.

## The job

Environments pile up: 40 on one computer, 1 to 2 GB each, most of it build output. The
person wants the disk back without checking each one by hand, and without losing work.
The one main action is **Clean up**.

## Today

- `src/cleanup.rs` removes an environment by itself when its pull request is merged or
  closed, nothing is uncommitted, no ignored file other than build output would be lost,
  every commit is in the pull request, and it sat unused for 7, 14 or 30 days. The check
  runs hourly and is off until a number of days is picked.
- An environment with no pull request never goes: one that never got a commit, and a
  worker's whose branch was landed into another branch.
- Nothing says why an environment stayed, how big it is, or how much went. On
  2026-12-28 seventeen merged environments (28 GB) were removed by hand.
- There is no way to ask for a cleanup now, in the window or from a terminal.
- Build output stays as long as the environment does.
- A folder under the workspaces folder that git no longer lists as a worktree is never
  looked at. `git worktree prune` only runs after a removal.
- The automatic removal leaves the environment's checkpoints and history behind
  (`git::remove_clean_worktree` does not call `vcs::checkpoint::forget`; the removal by
  hand does).

## One verdict per environment

Every surface asks the same function. `cleanup::survey` returns, for one environment:

| Verdict | When |
| --- | --- |
| **Goes**, with the reason | Nothing can be lost (as today) and one of: its pull request is merged or closed and holds every commit; it has no pull request and every commit is in origin's default branch; it has no pull request and every commit is in a branch another environment has checked out |
| **Kept**, with the reason | The first rule that fails, in this order: the main checkout; on screen; an agent is working or waiting; an automation runs here; a process started from it still runs; uncommitted files (how many); an ignored file would be lost (its name); a pull request that is open; commits outside the pull request (how many); no pull request and commits in no other branch (how many); GitHub can't be asked |

With it come the folder's size on disk and how much of that is build output.

The rule "unused for N days" stays outside the verdict. The automatic cleanup applies it;
a cleanup the person asked for does not, since asking is the answer.

A branch goes with its environment only when the pull request was merged and the setting
is on, as today. In the two cases without a pull request the branch is deleted too when
its tip is in the default branch, and kept otherwise.

Removal forgets the environment's checkpoints and history, by either path.

## Settings › Branches

- **Remove old environments** gains **1 day**: Off, 1 day, 7 days, 14 days, 30 days.
- **Free build output** (new): Off, 3 days, 7 days, 14 days. Off by default. In an
  environment unused that long, not on screen, with no agent, automation or process
  running, it deletes the folders git ignores whose name is in the existing list
  (`target`, `node_modules`, `dist`, `.next`, `.venv` and the rest). The main checkout
  is never touched. An alert says how much was freed, once per pass.
- **Clean up now** (new): a row with a **Clean up…** button that opens the dialog.

The alert after an automatic removal gains the space freed.

## The Clean up dialog

Borrowed from the existing confirm dialogs: a title, a scrolling list, and the action at
the bottom right. The list has three groups.

1. **Can be removed**: checked. Each row has the branch, the folder name, the reason and
   the size.
2. **Build output only**: environments that are kept but idle. Checked when unused for
   3 days or more, unchecked when used since.
3. **Kept**: no checkbox, the reason and the size.

The button reads **Clean up, free 9.6 GB** and follows the checkboxes. Each environment is
checked again right before it goes, as the automatic cleanup does.

| State | What shows |
| --- | --- |
| Looking | The groups fill in row by row as git and GitHub answer. The button is off until all answered. No spinner |
| Normal | As above |
| Nothing to remove | "Nothing to remove", one line why, and the Kept group below it |
| A lot | The list scrolls, group titles stick. Kept shows 5 rows and "…and N more", which unfolds |
| Some failed | "Removed 7" with the space freed, then each one that stayed with what happened |
| Offline, or no `gh` | Environments with a pull request are Kept with "GitHub can't be asked". The rules without a pull request still work |
| Narrow, large text | The branch name truncates in the middle; the reason wraps; the size keeps its column |

Keyboard: focus opens on the list, Space toggles a row, Enter is Clean up, Escape closes.
Every row is a checkbox named by its branch and reason. The dialog enters and leaves with
the dialogs' `ui::motion` helper, and removed rows leave with the list helper.

It is also a command in the palette, **Clean up environments**.

## The command

`arakun clean` lists the same three groups as text and removes nothing. `--yes` removes
what is listed as removable and frees build output, `--no-build-output` leaves build
output alone, `--all` prints every kept row, `--json` prints data, and a path or branch
name limits it to those environments. It asks the running window, which knows what is on
screen and where agents work; with no window it says so. Agents see it in the command
list, so "remove old worktrees" is one call.

## Strays

- **Records of folders that are gone**: the daily pass runs `git worktree prune` in each
  project.
- **Leftover folders**: a folder under `<workspaces>/<project>/` that git does not list
  as a worktree of that project. When it holds only build output and junk and did not
  change for a day, the daily pass removes it. Otherwise it shows in the dialog under
  Kept as "A leftover folder with files", with a **Show in Finder** action (named per
  platform), and is never removed by Arakun.
- **Checkpoints of environments that are gone**: the daily pass forgets checkpoints and
  history whose environment no longer exists.
- **Worktrees outside the workspaces folder**, such as `.claude/worktrees/agent-*`: they
  already show as environments, and the rule for work that is in another branch covers
  them. A locked worktree is Kept with that as the reason.

## Where the code goes

- `src/cleanup.rs` becomes `src/cleanup/`: `rules.rs` (the verdict), `size.rs`,
  `build_output.rs`, `strays.rs`, with the settings accessors in `mod.rs`. It stays in
  the app: it needs `gh` and what the window knows.
- `core/src/settings.rs`: `Cleanup::Days(1)` needs nothing new;
  `branches.free_build_output: Option<u8>` is new.
- `src/shell/cleanup.rs` drives the automatic passes; `src/dialogs/clean_up.rs` is the
  dialog; `core/src/cli.rs` and `src/control.rs` get the command.
- Docs: README's command table, `docs/storage-and-env.md` for the new setting,
  `GLOSSARY.md` gets **Build output** and **Leftover folder**.
- Platforms: sizes count disk blocks on Unix and file lengths on Windows. No new
  network call and no new stored data, so `docs/privacy.md` is unchanged.

## Parts, as one stack

1. **Verdicts** (ARAKUN-1621): the rules as one function with reasons and sizes, the two
   rules without a pull request, 1 day, checkpoints forgotten on removal, space freed in
   the alert.
2. **Strays** (ARAKUN-1622): prune, leftover folders, orphaned checkpoints, in the daily
   pass.
3. **Free build output** (ARAKUN-1623): the setting and the daily pass.
4. **`arakun clean`** (ARAKUN-1624): the command over parts 1 to 3.
5. **The dialog** (ARAKUN-1625): Settings row, palette command, all states.

## Decided against

- **Removing an environment with an open pull request**, however old. The person may
  come back to it; freeing its build output gets most of the space.
- **Treating a squash merge without a pull request as merged** by comparing trees. Too
  easy to get wrong; such an environment says "commits in no other branch".
- **Deleting a leftover folder that holds files**. Arakun did not make them and can't
  tell whose they are.
- **A cleanup for `arakun server`**. Its environments belong to runs it tracks itself;
  a follow-up if it is wanted.
- **Moving the rules to `arakun-core`** so the command works without a window. Without
  the window nothing knows which environment an agent is working in.
