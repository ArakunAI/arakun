# Version control for agents is a layer on plain git

Arakun records what agents do to an environment's files and branches with git's own
objects and refs, in the repository's `.git` folder: a checkpoint is a commit under
`refs/arakun/checkpoints/`, the history is a file under `.git/arakun/history/`, and
who wrote a line is a note on `refs/notes/ai`. Agents and people keep running plain
`git`. Arakun reads what they did when a turn starts and ends, and never stands in
between.

The ideas come from jj (the working files are always recorded; every operation can be
undone), git-ai (authorship per line, in its open note format) and Anthropic's Scion
(a record per change, refs moved by compare-and-swap, conflicts found early and fixed
by agents). The code is ours, in `core/src/vcs/`.

We did not embed jj. `jj-lib` does not support git worktrees, and every environment
is one. Its storage may change before 1.0, and an agent would still run `git` beside
it.

We did not run git-ai. It installs hooks in each agent's settings and a daemon that
reads git's trace events. Arakun already knows each turn and each edit, so it needs
only the format. We write that format, so `git ai blame` reads our notes, and where
git-ai is installed we only read.

We did not put a wrapper named `git` in front of agents, and we add nothing to the
commits they make. A bug in a wrapper would break every agent's git; a note or a ref
beside a commit breaks nothing.

The costs: Arakun sees git's state only at checkpoints, so what happened inside a turn
is one entry, and two sessions with turns open in one environment cannot be told
apart by checkpoints. A conflict still has to be in the files to be fixed, as git
wants it; jj's conflict inside a commit is out of reach. Checkpoints add objects to
`.git` until their refs are deleted, 14 days later. Git's per-worktree refs would
have cleaned up by themselves, but git's own cleanup deletes what they point to, so
the refs are shared ones with the environment's name in them. And a commit made
while Arakun was not running has no authorship.
