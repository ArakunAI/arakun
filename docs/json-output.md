# JSON output

What the `arakun` commands print with `--json`, for scripts and agents. The commands
themselves are in [Command line](cli.md). `arakun canvas` is not here: its `--json` prints
what its server answers, see [Canvas](canvas.md).

Within one major version a field here keeps its name, its type and its meaning; see
[Versions and compatibility](compatibility.md#what-is-covered). New fields may appear, in
any order, and a field with a set of words may get new ones, so skip what you don't know.
There is no version field in the output: `arakun --version` says which Arakun printed it.

In the tables, `checks[].name` is the `name` of each item in the list `checks`, and a type
in code, such as `ok`, is that word. A field that is "not always there" is left out where
it does not apply, inside an object that is there.

## `arakun ls --json`

The projects, their environments, and the tabs, panes and sessions in them, as the
window has them. A tab's `id` lasts while Arakun runs, and a pane's `tab` is that `id`.

<!-- json: arakun ls --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `projects` | list |
| `projects[]` | object |
| `projects[].environments` | list |
| `projects[].environments[]` | object |
| `projects[].environments[].branch` | string |
| `projects[].environments[].label` | string |
| `projects[].environments[].panes` | list |
| `projects[].environments[].panes[]` | object |
| `projects[].environments[].panes[].focused` | boolean |
| `projects[].environments[].panes[].tab` | integer |
| `projects[].environments[].path` | string |
| `projects[].environments[].sessions` | list |
| `projects[].environments[].sessions[]` | object |
| `projects[].environments[].sessions[].id` | string |
| `projects[].environments[].sessions[].status` | `error`, `idle`, `needs_input`, `working` |
| `projects[].environments[].sessions[].title` | string |
| `projects[].environments[].shown` | boolean |
| `projects[].environments[].tabs` | list |
| `projects[].environments[].tabs[]` | object |
| `projects[].environments[].tabs[].focused` | boolean |
| `projects[].environments[].tabs[].id` | integer |
| `projects[].environments[].tabs[].kind` | `browser`, `diff`, `file`, `new-session`, `session`, `view` |
| `projects[].environments[].tabs[].title` | string |
| `projects[].name` | string |
| `projects[].path` | string |

<!-- json: arakun ls --json; end -->

## `arakun action ls --json`

The [actions](actions.md) this Arakun has. `mac_only` is there, and `true`, on those only
macOS has.

<!-- json: arakun action ls --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].about` | string |
| `[].args` | list |
| `[].args[]` | object |
| `[].args[].kind` | `agent`, `env`, `line`, `number`, `path`, `project`, `pull`, `run`, `session`, `setting`, `text`, `url`, `view` |
| `[].args[].name` | string |
| `[].args[].required` | boolean |
| `[].class` | `guarded`, `irreversible`, `plain` |
| `[].mac_only` | boolean; not always there |
| `[].name` | string |
| `[].scope` | `env`, `on-screen`, `window` |

<!-- json: arakun action ls --json; end -->

## `arakun action run --json`

What an [action](actions.md#from-the-command-line) did, or in `code` why it did not run.
`result` is there when the action returns something; what is in it depends on the action.

<!-- json: arakun action run --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `action` | string |
| `code` | `bad-argument`, `declined`, `needs-approval`, `not-found`, `not-now`, `timed-out`, `unknown-action`; not always there |
| `env` | string or null |
| `message` | string |
| `ok` | boolean |
| `result` | anything; not always there |

<!-- json: arakun action run --json; end -->

## `arakun clean --json`

What a cleanup can remove. `results` and `freed` are there with `--yes`. Sizes are in
bytes.

<!-- json: arakun clean --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `freed` | integer; not always there |
| `results` | list; not always there |
| `results[]` | object |
| `results[].branch` | string or null |
| `results[].branch_deleted` | boolean; not always there |
| `results[].build_output` | integer |
| `results[].freed` | integer; not always there |
| `results[].group` | `build-output`, `kept`, `remove` |
| `results[].kind` | `environment`, `leftover-folder`, `main-checkout` |
| `results[].path` | string |
| `results[].picked` | boolean |
| `results[].project` | string |
| `results[].reason` | string |
| `results[].repo` | string |
| `results[].result` | `done`, `not-done` |
| `results[].size` | integer |
| `results[].unused_days` | integer or null |
| `results[].why` | string; not always there |
| `rows` | list |
| `rows[]` | object |
| `rows[].branch` | string or null |
| `rows[].build_output` | integer |
| `rows[].group` | `build-output`, `kept`, `remove` |
| `rows[].kind` | `environment`, `leftover-folder`, `main-checkout` |
| `rows[].path` | string |
| `rows[].picked` | boolean |
| `rows[].project` | string |
| `rows[].reason` | string |
| `rows[].repo` | string |
| `rows[].size` | integer |
| `rows[].unused_days` | integer or null |
| `would_free` | integer |

<!-- json: arakun clean --json; end -->

## `arakun doctor --json`

What Arakun and its agents need on this computer. `ok` is `false` when no agent can run a
session; a check that is `off` is for something you have not installed and may not want.

<!-- json: arakun doctor --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `checks` | list |
| `checks[]` | object |
| `checks[].detail` | string |
| `checks[].fix` | string or null |
| `checks[].name` | string |
| `checks[].status` | `fail`, `off`, `ok`, `warn` |
| `ok` | boolean |

<!-- json: arakun doctor --json; end -->

## `arakun agent pending --json`

The tool calls that wait for you. Those of the window's sessions have `source` and `cwd`;
the other fields that are not always there are those of headless sessions. `args` is what
the agent gave the tool. `created` and `expires` are Unix seconds.

<!-- json: arakun agent pending --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].answer` | `approved`, `denied` or null; not always there |
| `[].args` | anything; not always there |
| `[].command` | string or null; not always there |
| `[].created` | integer; not always there |
| `[].cwd` | string; not always there |
| `[].expires` | integer; not always there |
| `[].level` | `always`, `confirm`; not always there |
| `[].phrase` | string; not always there |
| `[].req_id` | string |
| `[].session` | string |
| `[].source` | `window`; not always there |
| `[].summary` | string |
| `[].title` | string |
| `[].tool` | string; not always there |
| `[].why` | string; not always there |

<!-- json: arakun agent pending --json; end -->

## `arakun automation show --json`

One [automation](automations.md), with its last run in `last_run`. Times are Unix seconds.
The `trigger` has the fields of its `type`, and a step those of its `type`. Where a field
is a word or an object, the object has the word as its only field:
`"state": {"failed": "Step 1: exit code 1"}`.

`arakun automation list --json` prints a list of these, and
`arakun automation history --json` a list of runs, each with the fields of `last_run`.

<!-- json: arakun automation show --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `ends` | integer or null |
| `id` | string or integer |
| `if_missed` | `run_once`, `skip` |
| `if_running` | `skip`, `wait` |
| `last_run` | object or null |
| `last_run.automation` | integer |
| `last_run.cause` | object |
| `last_run.cause.key` | string; not always there |
| `last_run.cause.line` | string; not always there |
| `last_run.cause.session` | string or null; not always there |
| `last_run.cause.type` | `by_hand`, `command`, `event`, `schedule` |
| `last_run.ended` | integer or null |
| `last_run.exit` | integer or null |
| `last_run.id` | integer |
| `last_run.says` | string |
| `last_run.started` | integer |
| `last_run.state` | `done`, `queued`, `running`, `stopped`, `waiting_on_you` or object |
| `last_run.state.failed` | string; not always there |
| `last_run.state.skipped` | `arakun_closed`, `environment_gone`, `still_running`, `usage_near_limit` or object; not always there |
| `last_run.state.skipped.other` | string; not always there |
| `last_run.state.skipped.strangers_fork` | integer or null; not always there |
| `last_run.state.skipped.unchecked` | string or null; not always there |
| `last_run.steps` | list |
| `last_run.steps[]` | object |
| `last_run.steps[].exit_code` | integer; not always there |
| `last_run.steps[].handed_over` | list; not always there |
| `last_run.steps[].handed_over[]` | string |
| `last_run.steps[].session` | string; not always there |
| `last_run.steps[].state` | `done`, `not_started`, `running`, `stopped`, `waiting_on_you` or object |
| `last_run.steps[].state.failed` | string |
| `last_run.steps[].terminal` | string; not always there |
| `made` | integer |
| `made_by` | `you` or object |
| `made_by.session` | string |
| `name` | string |
| `next` | integer or null |
| `on` | boolean |
| `place` | `this_computer` or object |
| `place.server` | string |
| `project` | string or null |
| `repeat` | `every_time`, `once` |
| `runs_in` | `main`, `new_each_time`, `pull_request` or object |
| `runs_in.environment` | string |
| `stale_since` | integer or null |
| `steps` | list |
| `steps[]` | object |
| `steps[].agent` | string; not always there |
| `steps[].command` | string; not always there |
| `steps[].method` | string; not always there |
| `steps[].model` | string; not always there |
| `steps[].prompt` | string; not always there |
| `steps[].text` | string; not always there |
| `steps[].type` | `agent`, `merge`, `notify`, `run` |
| `tell_me` | `always`, `never`, `only_problems` |
| `trigger` | object |
| `trigger.at` | integer; not always there |
| `trigger.branch` | string or null; not always there |
| `trigger.by_others` | boolean; not always there |
| `trigger.count` | integer; not always there |
| `trigger.day` | integer; not always there |
| `trigger.days` | list; not always there |
| `trigger.days[]` | `fri`, `mon`, `sat`, `sun`, `thu`, `tue`, `wed` |
| `trigger.every` | `daily`, `days`, `hourly`, `hours`, `manual`, `minutes`, `monthly`, `weekdays`, `weekly`; not always there |
| `trigger.hour` | integer; not always there |
| `trigger.id` | string; not always there |
| `trigger.minute` | integer; not always there |
| `trigger.number` | integer; not always there |
| `trigger.project` | string or null; not always there |
| `trigger.repo` | string; not always there |
| `trigger.title` | string; not always there |
| `trigger.type` | `at`, `branch_moves`, `by_hand`, `checks_fail_on_mine`, `ci_failed`, `pr_checks_pass`, `pr_merged`, `pr_opened`, `schedule`, `session_done` |
| `when` | string |

<!-- json: arakun automation show --json; end -->

## `arakun usage tools --json`

The tokens of Workers AI sessions' tool results, by tool.

<!-- json: arakun usage tools --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].bytes` | integer |
| `[].calls` | integer |
| `[].tokens` | integer |
| `[].tool` | string |

<!-- json: arakun usage tools --json; end -->

## `arakun usage where --json`

Where the tokens of Claude Code sessions go. Every number of tokens is an estimate;
`last_used` is in Unix seconds.

<!-- json: arakun usage where --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `context` | integer |
| `findings` | list |
| `findings[]` | object |
| `findings[].fix` | object |
| `findings[].fix.action` | `none`, `plugin_off`, `server_off`, `skills_off`, `subagent_model` |
| `findings[].fix.id` | string; not always there |
| `findings[].fix.model` | string; not always there |
| `findings[].fix.name` | string; not always there |
| `findings[].fix.names` | list; not always there |
| `findings[].fix.names[]` | string |
| `findings[].fix.plugin` | string or null; not always there |
| `findings[].place` | object |
| `findings[].place.open` | `file`, `nothing`, `plugins`, `servers`, `skills` |
| `findings[].place.path` | string; not always there |
| `findings[].projects` | list |
| `findings[].projects[]` | string |
| `findings[].suggestion` | string |
| `findings[].title` | string |
| `findings[].tokens` | integer |
| `messages` | integer |
| `past_half` | integer |
| `peaks` | list |
| `peaks[]` | object |
| `peaks[].cwd` | string |
| `peaks[].model` | string |
| `peaks[].peak` | integer |
| `peaks[].session` | string |
| `peaks[].title` | string |
| `peaks[].window` | integer |
| `projects` | list |
| `projects[]` | object |
| `projects[].cwd` | string |
| `projects[].first` | integer |
| `projects[].folders` | list |
| `projects[].folders[]` | string |
| `projects[].sessions` | integer |
| `sessions` | integer |
| `setup` | list |
| `setup[]` | object |
| `setup[].calls` | integer |
| `setup[].kind` | `file`, `hook`, `server`, `skill` |
| `setup[].last_used` | integer or null |
| `setup[].name` | string |
| `setup[].plugin` | string or null |
| `setup[].projects` | list |
| `setup[].projects[]` | string |
| `setup[].sessions` | integer |
| `setup[].tokens` | integer |
| `setup[].total` | integer |
| `setup[].used_in` | integer |
| `subagents` | object |
| `subagents.context` | integer |
| `subagents.count` | integer |
| `subagents.messages` | integer |
| `subagents.opus_context` | integer |
| `subagents.opus_messages` | integer |
| `tools` | list |
| `tools[]` | object |
| `tools[].calls` | integer |
| `tools[].tokens` | integer |
| `tools[].tool` | string |

<!-- json: arakun usage where --json; end -->

## `arakun linear show --json`

The issues you name, with the fields as Linear has them.

<!-- json: arakun linear show --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].assignee` | object or null |
| `[].assignee.name` | string |
| `[].attachments` | object |
| `[].attachments.nodes` | list |
| `[].attachments.nodes[]` | object |
| `[].attachments.nodes[].title` | string or null |
| `[].attachments.nodes[].url` | string |
| `[].children` | object |
| `[].children.nodes` | list |
| `[].children.nodes[]` | object |
| `[].children.nodes[].identifier` | string |
| `[].children.nodes[].state` | object |
| `[].children.nodes[].state.type` | string |
| `[].estimate` | number or null |
| `[].identifier` | string |
| `[].labels` | object |
| `[].labels.nodes` | list |
| `[].labels.nodes[]` | object |
| `[].labels.nodes[].name` | string |
| `[].priorityLabel` | string |
| `[].project` | object or null |
| `[].project.name` | string |
| `[].state` | object |
| `[].state.name` | string |
| `[].state.type` | string |
| `[].title` | string |

<!-- json: arakun linear show --json; end -->

## `arakun linear list --json`

The issues, with the fields as Linear has them.

<!-- json: arakun linear list --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].assignee` | object or null |
| `[].assignee.name` | string |
| `[].identifier` | string |
| `[].state` | object |
| `[].state.name` | string |
| `[].state.type` | string |
| `[].title` | string |

<!-- json: arakun linear list --json; end -->

## `arakun server status --json`

The devices connected to the [server](server.md) and the turns its sessions have open.
Times are Unix seconds.

<!-- json: arakun server status --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `devices_connected` | integer |
| `turns` | list |
| `turns[]` | object |
| `turns[].cpu_seconds` | number or null |
| `turns[].last_event` | integer or null |
| `turns[].session` | string |
| `turns[].started` | integer or null |
| `turns[].tool` | object or null |
| `turns[].tool.kind` | string |
| `turns[].tool.since` | integer |
| `turns[].waiting_on_you` | boolean |

<!-- json: arakun server status --json; end -->

## `arakun vcs show --json`

One entry of an environment's [history](features.md#workspace), and in `files` a line for
each file it changed, as `git diff --name-status` writes it. `at` is in Unix seconds, and
`checkpoint` in `before` and `after` is a commit.

`arakun vcs log --json` prints a list of entries, each with the fields of `entry`.

<!-- json: arakun vcs show --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `entry` | object |
| `entry.after` | object |
| `entry.after.branch` | string; not always there |
| `entry.after.checkpoint` | string; not always there |
| `entry.after.head` | string; not always there |
| `entry.agent` | string; not always there |
| `entry.at` | integer |
| `entry.before` | object |
| `entry.before.branch` | string; not always there |
| `entry.before.checkpoint` | string; not always there |
| `entry.before.head` | string; not always there |
| `entry.commits` | list; not always there |
| `entry.commits[]` | string |
| `entry.files` | integer |
| `entry.kind` | `edit`, `git`, `land`, `named`, `restore`, `sync`, `turn`, `undo` |
| `entry.model` | string; not always there |
| `entry.n` | integer |
| `entry.name` | string; not always there |
| `entry.session` | string; not always there |
| `entry.shared` | boolean; not always there |
| `entry.turn` | integer; not always there |
| `entry.undoes` | integer; not always there |
| `files` | list |
| `files[]` | string |

<!-- json: arakun vcs show --json; end -->

## `arakun vcs undo --json`

What an undo put back. `entry` is the entry it made in the history, with the fields it
has in `arakun vcs show --json`; it is null when nothing changed, or inside an open turn,
where `checkpoint` has the files as they were before.

`arakun vcs restore --json` prints the same.

<!-- json: arakun vcs undo --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `checkpoint` | integer or null |
| `deleted` | list |
| `deleted[]` | string |
| `entry` | object or null |
| `entry.after` | object |
| `entry.after.branch` | string; not always there |
| `entry.after.checkpoint` | string; not always there |
| `entry.after.head` | string; not always there |
| `entry.agent` | string; not always there |
| `entry.at` | integer |
| `entry.before` | object |
| `entry.before.branch` | string; not always there |
| `entry.before.checkpoint` | string; not always there |
| `entry.before.head` | string; not always there |
| `entry.commits` | list; not always there |
| `entry.commits[]` | string |
| `entry.files` | integer |
| `entry.kind` | `edit`, `git`, `land`, `named`, `restore`, `sync`, `turn`, `undo` |
| `entry.model` | string; not always there |
| `entry.n` | integer |
| `entry.name` | string; not always there |
| `entry.session` | string; not always there |
| `entry.shared` | boolean; not always there |
| `entry.turn` | integer; not always there |
| `entry.undoes` | integer; not always there |
| `left_out` | list |
| `left_out[]` | string |
| `pushed` | boolean |
| `skipped` | list |
| `skipped[]` | string |
| `written` | list |
| `written[]` | string |

<!-- json: arakun vcs undo --json; end -->

## `arakun vcs checkpoint --json`

The checkpoint it made: its number and its commit.

<!-- json: arakun vcs checkpoint --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `checkpoint` | integer |
| `commit` | string |

<!-- json: arakun vcs checkpoint --json; end -->

## `arakun vcs checkpoints --json`

The checkpoints kept, oldest first. `at` is in Unix seconds.

<!-- json: arakun vcs checkpoints --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].at` | integer |
| `[].commit` | string |
| `[].kind` | `before-restore`, `named`, `seen`, `turn-end`, `turn-start` or null |
| `[].n` | integer |
| `[].name` | string or null |

<!-- json: arakun vcs checkpoints --json; end -->

## `arakun vcs blame --json`

Who wrote each line of a file. `agent` and `person` are null for a line that neither
wrote, and `commit` for one that is not committed.

<!-- json: arakun vcs blame --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].agent` | object or null |
| `[].agent.id` | string |
| `[].agent.model` | string |
| `[].agent.tool` | string |
| `[].commit` | string or null |
| `[].line` | integer |
| `[].person` | string or null |
| `[].text` | string |
| `[].writer` | `agent`, `not_committed`, `not_recorded`, `person` |

<!-- json: arakun vcs blame --json; end -->

## `arakun vcs stats --json`

How many added lines agents and people wrote.

<!-- json: arakun vcs stats --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `added` | integer |
| `agents` | list |
| `agents[]` | object |
| `agents[].lines` | integer |
| `agents[].model` | string |
| `agents[].tool` | string |
| `commits` | integer |
| `not_recorded` | integer |
| `person` | integer |

<!-- json: arakun vcs stats --json; end -->

## `arakun vcs share --json`

Whether this repository's authorship notes go to the remote.

<!-- json: arakun vcs share --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `share` | boolean |

<!-- json: arakun vcs share --json; end -->

## `arakun vcs conflicts --json`

The base branch and the other environments, with the files that would conflict.

<!-- json: arakun vcs conflicts --json; begin -->

A list:

| Field | Type |
| -- | -- |
| `[]` | object |
| `[].base` | boolean |
| `[].branch` | string or null |
| `[].files` | list |
| `[].files[]` | string |
| `[].with` | string |

<!-- json: arakun vcs conflicts --json; end -->

## `arakun vcs sync --json`

What a sync did. `entry` is the number of its history entry, and `kept` the checkpoint
that has your uncommitted changes when putting them back conflicted.

`arakun vcs land --json` prints the same; `stopped_at`, `not_landed` and `uncommitted`
are for it.

<!-- json: arakun vcs sync --json; begin -->

An object:

| Field | Type |
| -- | -- |
| `conflicts` | list |
| `conflicts[]` | string |
| `entry` | integer or null |
| `kept` | integer or null |
| `not_landed` | list |
| `not_landed[]` | string |
| `prompt` | string or null |
| `started` | boolean |
| `stopped_at` | string or null |
| `uncommitted` | list |
| `uncommitted[]` | string |
| `up_to_date` | boolean |
| `with` | list |
| `with[]` | string |

<!-- json: arakun vcs sync --json; end -->
