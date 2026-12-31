# Actions

An action is one thing a person can do in the window, such as splitting the tab area
or closing a tab, with a stable name. A shortcut, the palette, a button and
`arakun action` all run the same list below. A command may run a plain action at once;
a guarded or irreversible one needs a person's approval. Keys are written the Windows
and Linux way; [shortcuts.md](shortcuts.md) says how macOS writes them.

## From the command line

```sh
arakun action ls                     # every action: name, what it does, arguments, class
arakun action ls split               # only the actions with "split" in their name or description
arakun action ls --json              # the same as JSON, for agents
arakun action run split-right
arakun action run select-tab --n 3
arakun action run split-right --env arakun/keen-coral --json
```

`arakun action ls` needs no running Arakun: the list is built in. [JSON
output](json-output.md#arakun-action-ls---json) has the fields it prints with `--json`.

`arakun action run <name>` takes the action's arguments as `--<argument> <value>`. It acts
on the environment the command runs in; `--env` names another one, by its folder or its
`project/env` label (an action that takes `--env` itself, such as `select-env`, gets it as
that). On success it prints one line on what changed, or with `--json`
[an object](json-output.md#arakun-action-run---json) whose `code` says why it was refused.
Codes and keys are never translated.

| Exit | When | Code |
| -- | -- | -- |
| 0 | The action ran | — |
| 1 | It can't run now, or what it names is not there | `not-now`, `not-found` |
| 2 | The action or one of its arguments is unknown | `unknown-action`, `bad-argument` |
| 3 | It needs a person's approval | `needs-approval`, `declined`, `timed-out` |

`needs-approval` means a person has to do it in the window for now: commands can't ask for
approval yet. That is every guarded and irreversible action, and every action a sandboxed
agent asks for. `arakun quit` and `arakun restart` are not actions and still work at once.

<!-- actions: begin; written from src/actions.rs -->

| Action | What it does | Arguments | Class | Shortcut |
| -- | -- | -- | -- | -- |
| `open-palette` | Open the palette: jump to a session, environment or command | — | plain | `Ctrl+K` / `Ctrl+P` |
| `next-env` | Shows the next environment | — | plain | `Alt+Down` |
| `prev-env` | Shows the previous environment | — | plain | `Alt+Up` |
| `tab-back` | Goes back to the tab shown before | — | plain | `Alt+Left` |
| `tab-forward` | Goes forward again to the tab left with Back | — | plain | `Alt+Right` |
| `toggle-sidebar` | Shows or hides the sidebar. The workspace panel has its own toggle | — | plain | `Ctrl+B` |
| `toggle-panel` | Hide or show the Workspace panel | — | plain | `Ctrl+Alt+B` |
| `toggle-subagents` | Switch the Workspace panel to its Session tab and back | — | plain | `Ctrl+Alt+S` |
| `search-session` | Search the session, or the Marketplace | — | plain | `Ctrl+F` |
| `session-page-up` | Scroll the session up | — | plain | `PgUp` |
| `session-page-down` | Scroll the session down | — | plain | `PgDn` |
| `prev-prompt` | Go to the prompt before | — | plain | `Shift+PgUp` |
| `next-prompt` | Go to the prompt after | — | plain | `Shift+PgDn` |
| `jump-to-latest` | Jump to latest | — | plain | `Ctrl+End` |
| `pinned` | Open pin 1–9, from anywhere | `--n` 1–9 | plain | `Ctrl+Alt+1` … `Ctrl+Alt+9` |
| `settings` | Agents, the island, shortcuts and more | — | plain | `Ctrl+,` |
| `open-setting` | Opens Settings at one of its rows | `--setting` | plain | — |
| `select-project` | Shows a project | `--project` | plain | — |
| `select-env` | Shows an environment | `--env` | plain | — |
| `show-profile` | Show a profile in the sidebar, or all projects | `--profile` (optional) | plain | — |
| `move-to-profile` | Move a project to a profile, or out of its own | `--project`, `--profile` (optional) | plain | — |
| `show-changes` | Open the Changes of the session on screen | — | plain | — |
| `open-session` | Opens a session in its environment | `--env`, `--session` | plain | — |
| `project-sessions` | Shows the sessions of project 1–9 in the sidebar | `--n` 1–9 | plain | `Alt+1` … `Alt+9` |
| `new-session` | A new agent session in the visible environment | — | plain | `Ctrl+T` |
| `new-chat` | Start a session in Chats, a space of its own that needs no project | — | plain | `Ctrl+Shift+J` |
| `new-env` | New environment, at once on a random branch | — | plain | `Ctrl+Shift+N` |
| `new-env-options` | New environment, asking for the branch and options first | — | plain | `Ctrl+Alt+N` |
| `add-project` | Open a folder as a project | — | plain | `Ctrl+O` |
| `clean-up` | See which environments can go and how much space that frees | — | plain | — |
| `onboarding` | The setup from first launch: agents, look, connections and a project | — | plain | — |
| `more-agents` | Search the agents in the ACP registry and pick one for the composer | — | plain | — |
| `ask` | Starts an agent session on a prompt, with a model or on a branch when given | `--prompt`, `--model` (optional), `--branch` (optional) | plain | — |
| `send` | Send, or queue while the agent works | — | plain | `Enter` in the composer |
| `send-now` | Stop the turn and send now | — | plain | `Ctrl+Enter` in the composer |
| `stop` | Stop the running agent turn | — | plain | `Esc` in the composer |
| `sign-in` | Opens a terminal with an agent's login | `--agent` | plain | — |
| `close-tab` | Closes the tab in front | — | plain | `Ctrl+W` |
| `reopen-tab` | Opens the last closed tab again, where it was | — | plain | `Ctrl+Alt+T` |
| `next-tab` | Shows the next tab, across environments | — | plain | `Ctrl+Tab` / `Ctrl+PgDn` |
| `prev-tab` | Shows the previous tab, across environments | — | plain | `Ctrl+Shift+Tab` / `Ctrl+PgUp` |
| `select-tab` | Go to tab 1–8, or the last tab | `--n` 1–9 | plain | `Ctrl+1` … `Ctrl+9` |
| `move-tab-left` | Moves the tab in front one place left | — | plain | `Ctrl+Shift+PgUp` |
| `move-tab-right` | Moves the tab in front one place right | — | plain | `Ctrl+Shift+PgDn` |
| `pin-tab` | Pin or unpin the session's tab in the title bar | — | plain | `Alt+P` |
| `lead-swarm` | Has the session in front lead a swarm, or stop leading one. Before the first prompt, sets it for the session the composer starts | — | plain | — |
| `stop-swarm` | Stops the swarm the session in front leads: its queued starts, its workers and the session itself | — | plain | — |
| `split-right` | Splits the tab area into panes side by side; again for a third pane, then to unsplit | — | plain | `Ctrl+D` |
| `split-down` | Splits the tab area into panes one above the other; again for a third pane, then to unsplit | — | plain | `Ctrl+Shift+D` |
| `focus-prev-pane` | Moves the focus to the previous pane | — | plain | `Ctrl+Alt+Left` / `Ctrl+Alt+Up` |
| `focus-next-pane` | Moves the focus to the next pane | — | plain | `Ctrl+Alt+Right` / `Ctrl+Alt+Down` |
| `swap-panes` | Swap the focused pane with the next one | — | plain | `Ctrl+Alt+Shift+Arrows` |
| `keep-diff` | Keep the diff open when the next file's opens | — | plain | `Enter` in the Changes tab |
| `toggle-authorship` | Shows or hides who wrote each line of the file or diff in front | — | plain | — |
| `toggle-dock` | Shows or hides the terminals under the main area | — | plain | `Ctrl+J` / `` Ctrl+` `` |
| `new-terminal` | A terminal in the visible environment | — | plain | `Ctrl+Shift+T` / `` Ctrl+Shift+` `` |
| `new-browser` | A browser tab beside your work | — | plain | `Ctrl+Shift+B` |
| `run-in-terminal` | Runs a shell command in a new terminal of the environment | `--command` | plain | — |
| `open-file` | Opens a file in a tab, at a line when given | `--path`, `--line` (optional) | plain | — |
| `history-undo` | Takes an entry of the environment's history back: its files, and the branch if it moved | `--entry` | plain | — |
| `history-restore` | Puts the files back as they were after an entry of the environment's history | `--entry` | plain | — |
| `sync-base` | Brings the environment's branch onto its base branch; changes nothing when that would conflict | — | plain | — |
| `sync-base-start` | Brings the environment's branch onto its base branch and leaves a conflict in the files to resolve | — | plain | — |
| `land-branch` | Merges another environment's branch, or a branch by name, into the environment's branch | `--branch` | plain | — |
| `open-url` | Opens a link: in a browser tab, or where it belongs | `--url` | plain | — |
| `open-view` | Opens a view of the sidebar, such as Inbox or Usage | `--view` | plain | — |
| `open-runs` | Opens the Runs tab, at a run when given | `--run` (optional) | plain | — |
| `open-branches` | Opens the Branches tab | — | plain | — |
| `reveal-branch` | Shows a branch in the Branches tab | `--branch` | plain | — |
| `open-github` | Opens the GitHub tab | — | plain | — |
| `open-memory` | Opens the Memory tab | — | plain | — |
| `toggle-todo` | Ticks a to-do off, or opens it again | `--todo` | plain | — |
| `open-automation` | Opens an automation and its runs in the Automations tab | `--automation` | plain | — |
| `run-automation` | Runs an automation now, also when it is off | `--automation` | plain | — |
| `toggle-automation` | Turns an automation on or off | `--automation` | guarded | — |
| `remove-automation` | Deletes an automation and its history | `--automation` | guarded | — |
| `rerun-ci` | Runs a CI run again | `--run` | irreversible | — |
| `fix-run` | Starts an agent session on a failed CI run | `--run` | plain | — |
| `open-pull` | Shows a pull request or issue in the GitHub tab | `--pull` | plain | — |
| `merge-pull` | Merges a pull request at the head that was confirmed | `--pull`, `--head` | irreversible | — |
| `approve-pull` | Approves a pull request, after the confirmation in its sheet | `--pull` | irreversible | `A` in the GitHub tab |
| `comment-pull` | Opens the comment box of a pull request or issue | `--pull` | irreversible | `C` in the GitHub tab |
| `review-pull` | Review with an agent | `--pull` | plain | `R` in the GitHub tab |
| `catch-up` | Has an agent say what changed on a pull request or issue since you last looked | `--pull` | plain | `U` in the GitHub tab |
| `summarize` | Has an agent summarize a pull request or issue | `--pull` | plain | `S` in the GitHub tab |
| `cloud-task` | Opens the form that hands a task to arakun-pilot | — | plain | — |
| `pilot-connect` | Connects arakun-pilot, your pull request agent, or changes its settings | — | plain | — |
| `toggle-setting` | Turns a setting on or off | `--setting` | guarded | — |
| `toggle-redacted` | Redacted mode: hide emails, keys and codes on screen | — | guarded | `Ctrl+Shift+H` |
| `customize` | Colors, color schemes, corners, spacing and text size, beside the app | — | plain | — |
| `customize-sidebar` | Which views and blocks the sidebar shows, and in what order | — | plain | — |
| `show-island` | Brings the Dynamic Island out for a few seconds, even when nothing needs you | — | plain | — |
| `zoom-in` | Makes the whole interface larger | — | plain | `Ctrl+=` / `Ctrl++` |
| `zoom-out` | Makes the whole interface smaller | — | plain | `Ctrl+-` |
| `zoom-reset` | The interface back at 100% | — | plain | `Ctrl+0` |
| `send-feedback` | A bug, an idea or anything else, sent to the Arakun team | — | plain | — |
| `minimize-window` | Hides the window to the dock or taskbar | — | plain | — |
| `maximize-window` | Fills the screen with the window, or puts it back | — | plain | — |
| `full-screen` | The window alone on the screen, without its title bar | — | plain | — |
| `hide` | Hides Arakun until you come back to it (macOS) | — | plain | — |
| `hide-others` | Hides the other apps (macOS) | — | plain | — |
| `quit` | Closes every window and stops the agents Arakun runs | — | irreversible | — |
| `open-canvas` | Opens the Canvas tab, or a canvas in it at a page and a frame (only with the Canvas tab) | `--canvas` (optional), `--page` (optional), `--frame` (optional) | plain | — |
| `canvas-open` | A canvas saved as a folder with canvas.json, in the Canvas tab (only with the Canvas tab) | — | plain | — |
| `open-bot` | Opens a bot's Home Chat and its panel (only with bots, experimental) | `--bot` | plain | — |
| `new-bot` | Opens the New bot dialog (only with bots, experimental) | — | plain | — |
| `new-bot-from-template` | Opens the New bot dialog on its templates (only with bots, experimental) | — | plain | — |

<!-- actions: end -->
