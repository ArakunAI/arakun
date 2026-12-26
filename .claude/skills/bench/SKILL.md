---
name: bench
description: Benchmark and profile Arakun (perf frame times/CPU/RAM or agent evals) with tools/bench/bench.py and compare changes against main.
---

# Benchmark Arakun

`tools/bench/bench.py` has two suites. Both write JSON to `target/bench/`, and
`compare` turns two results into a table.

| Suite | What it runs | What it measures |
| --- | --- | --- |
| `perf` | A test Arakun (`arakun dev`) on a fixed scratch project, with `GPUI_MEASUREMENTS=1` so GPUI logs each frame's draw time. Scenarios are in the table below | Time to first frame, frames drawn, p50/p95/p99/max frame time, frames over 16.7 ms, CPU % (of the app, and of the programs it ran, such as git) and memory |
| `agent` | Each task in `tools/bench/tasks/` copied to a scratch git repo, its prompt given to Claude Code, then a hidden check run | Pass rate, time, turns, tokens, cost. Runner `arakun` runs the session in a test Arakun; `claude` runs bare `claude -p` as the baseline |

## Perf scenarios

They run in this order, in one test Arakun per run, except `large`.

| Scenario | What it does | What it catches |
| --- | --- | --- |
| `idle` | Nothing, 10 s, on the home page | Anything that draws or polls with nothing happening |
| `palette`, `sidebar`, `zoom` | Opens and closes them | Slow frames in common actions |
| `transitions` | Opens and closes the New environment dialog, slides the Workspace panel shut and open, folds and unfolds the project in the sidebar, switches between two file tabs; five rounds, each given time to finish | Dropped frames (`frames_over_budget`) in `ui::motion` animations |
| `scroll` | Scrolls a 6,000-line file tab | File view frame time |
| `terminal` | About 4 MB of output in a dock terminal | Terminal throughput |
| `changes` | 3,000 untracked files and one of 64 MB in the project, idle for two of the Changes poll's 15 s rounds | The Changes poll (#603); its git runs show as `child_cpu_pct` |
| `artifacts` | The Artifacts tab showing its first page, 10 s | What the tab and the page in it cost while open |
| `working` | A fake agent (`fake_acp.py`) holds a session at work in a focused window | Looping animations (#601) |
| `transcript` | 40 edits with whole-file diffs, three expanded, while the reply streams | Diff cards redone every frame (#600), streaming cost (#607) |
| `permission` | The same edits, then an edit of a 3,000-line file waiting for permission | The permission card's diff and beacon (#600, #601) |
| `asleep` (long) | Waits 160 s untouched for the mascot to sleep, then measures 30 s | An idle window that keeps drawing (#602) |
| `soak` (long) | 3 minutes of rounds of the actions above, sampling memory | `rss_growth_mb` after the first round: leaks |
| `large` | Starts again from a seed: 60 sessions with long transcripts, 300 headless sessions, 500 prompts of history; then 10 s idle | Startup and idle cost of a large state (#605, #606) |
| `canvas` (long) | Opens a 300-frame canvas in the Canvas tab, waits for every frame, then pans over all of them with `arakun canvas --bench` | First paint and frame times of a large canvas (see below) |

`working`, `transcript`, `permission`, `asleep` and `soak` run on Linux only, where the
bench can give the window the focus. The long ones run only with `--all` or when
`--only` names them. `large` records its seed once per `perf` call: one session made
by the app with the fake agent, copied, so the files match the build under test.

## Perf: check a change for regressions

Measure with a release build. Debug builds are several times slower and say
little about what users see.

1. Build the branch: `cargo build --release --locked --no-default-features --features shipped`
   (what a release has, without the browser).
2. Build main in a worktree of its own, so your checkout stays as it is:
   ```sh
   git worktree add /tmp/arakun-main origin/main
   (cd /tmp/arakun-main && cargo build --release --locked --no-default-features --features shipped)
   ```
3. Run both, one after the other on the same machine, never in parallel:
   ```sh
   tools/bench/bench.py perf --bin /tmp/arakun-main/target/release/arakun --out target/bench/main.json
   tools/bench/bench.py perf --out target/bench/branch.json
   tools/bench/bench.py compare target/bench/main.json target/bench/branch.json --markdown
   ```
   `compare` exits 1 when a metric where up is worse grew more than 10 % (`--threshold`)
   and past a noise floor (0.5 ms, 5 MB, 2 % CPU).
4. Something worse? Run that scenario again with `--only <name> --runs 5` before you
   believe it. Xvfb renders on the CPU, so the absolute numbers are higher than on a
   desktop GPU. Compare runs from the same machine only.
5. Remove the worktree: `git worktree remove /tmp/arakun-main`.

`--runs` (default 3) restarts the test Arakun each time. The summary is the median
per metric, and every run is kept under `runs` in the JSON.

To add a scenario, write a `scenario_<name>(dev)` in `bench.py` that drives the app
with `dev.run("key", …)`, `dev.run("type", …)`, `dev.run("scroll", …)` or any
`arakun dev` command, and add it to `SCENARIOS`. The run frames it from the log
offsets around it, so keep it self-contained and leave the app as it found it.
Preparation that must not count goes in `SETUP`, cleanup in `TEARDOWN`. A scenario
may return a dict of extra metrics; name them so `compare` knows which way is worse
(`WORSE_UP`). To have the fake agent do something new, add a word for the prompt
to `fake_acp.py`.

## Perf: a change to motion

A pull request that adds or changes an animation shows what it costs. Run only
`transitions` (and `idle`, if it adds a loop) on main and on the branch, as above:

```sh
tools/bench/bench.py perf --only transitions,idle --runs 5 --bin /tmp/arakun-main/target/release/arakun --out target/bench/main.json
tools/bench/bench.py perf --only transitions,idle --runs 5 --out target/bench/branch.json
tools/bench/bench.py compare target/bench/main.json target/bench/branch.json --markdown
```

Read `frames_over_budget` (dropped frames) and `frame_p95_ms` for `transitions`, and
`frames` for `idle`, which should not grow. A new transition the scenario doesn't
reach yet gets added to `scenario_transitions`, with a pause after it long enough
for the animation to end.

## Perf: the Canvas tab on a large canvas

A change to the Canvas tab (`src/canvas_view*`, `crates/canvas`) or to lienzo shows what it
does to the largest canvases, against the tab's budget: an edit repainted in 16 ms, and
120 frames a second while the plane moves.

```sh
tools/bench/canvas.sh --app /tmp/arakun-main/target/release/arakun --runs 3
```

It runs plain `cargo`; `CARGO=<command>` runs another one in its place.

- Without `--canvas DIR` it writes a synthetic saved canvas of 300 frames
  (`tools/bench/canvas_export.py`: phone screens, desktop and landing pages, components
  and share cards, with photos) to `target/bench/canvas-300`. `--canvas` takes a real one
  (a folder with `canvas.json`).
- The engine half is two ignored tests in a `release-local` build, on the app's own
  code: `open_bench` (`crates/canvas/src/raster.rs`) renders every frame of the largest page at
  once on the tab's pool, at 1x and 2x, and says when the first, half and all of them
  were ready; `edit_bench` (`crates/canvas/src/element.rs`) makes color, text and padding edits
  on 30 frames spread over the canvas and gives layout plus repaint against 16 ms.
- With `--app` it runs the `canvas` scenario of `bench.py perf` (long-only, so
  `--only canvas`; `--runs` times): opens the canvas in a test Arakun, waits until no
  new frame renders for 5 s (`first_paint_ms` is the last one; scene frames and frames
  that fail never count), pans over all of them with `arakun canvas --bench`, and reads
  `arakun canvas --stats` into `pan_fps`, `pan_interval_p99_ms`, `pan_dropped` and
  `pan_paint_p99_ms` (the stage's paint; 8.3 ms is the most a frame at 120 Hz can take).
  On Xvfb only `pan_paint_p50_ms` and `pan_paint_p99_ms` count: the interval follows
  the virtual display's 60 Hz and its CPU-drawn frames, so `pan_fps`, the interval and
  `pan_dropped` are noise there. `compare` against main as in the steps above. A run
  that reads no pan fails instead of saving zeros.

## Perf: compare two releases

`tools/bench/releases.sh [BEFORE [AFTER]]` downloads the Linux builds of two releases
with `gh`, checks them against `SHA256SUMS` and its signature (it needs `minisign`
for that; a release from before signing has no signature and runs on its checksum
alone, with a warning), runs `perf` on one after the other and writes `<tag>.json` and `comparison.md` to `target/bench/releases/`. Without
tags it takes the latest release and the one before it; a nightly's tag works too. It
takes `--runs`, `--only` and `--threshold`, and exits 1 like `compare`.

The **Benchmark releases** workflow runs the same script on a CI runner, on demand:

```sh
gh workflow run bench-releases.yml -f before=v0.10.0 -f after=v0.11.1
gh run watch          # the table is the run's summary; the JSON is the bench-releases artifact
```

A release from before `arakun dev` had the commands a scenario uses fails in that
scenario; leave it out with `--only` (the workflow's `scenarios` input).

## Agent: Claude in Arakun

The agent suite calls the Claude account or API key Claude Code is logged in
with, and costs money. Say so and get the user's go-ahead before you run it, and
start small: one task, the cheapest model.

```sh
tools/bench/bench.py tasks                                   # list them
tools/bench/bench.py agent --tasks fix-bug --model haiku     # one cheap smoke run
tools/bench/bench.py agent --runner arakun,claude --repeat 3 # Arakun against bare Claude Code
```

- Everything a run left behind goes to `target/bench/agent-<time>/<task>/<runner>/<n>/`:
  `transcript.txt` (the session as `arakun agent log` prints it), `diff.txt`, `check.txt`
  (the hidden check's output) and `end.png` (the window when the session ended).
  Read `check.txt` and `transcript.txt` before you explain a failure.
- `status` other than `idle` means the run didn't finish: `needs_input` (a permission
  question got through), `error` or `timeout`.
- For the `arakun` runner, `ui_frames` holds the frame times while the session ran,
  that is how smooth the app stayed while it streamed.
- Agent runs vary a lot. Use `--repeat 3` or more before you claim a difference
  between runners or models, and give the pass rate with the number of runs.

A task is a folder in `tools/bench/tasks/<name>/` with:

- `task.json`: `prompt`, `check` (a shell command run at the repo root; exit 0 is a
  pass) and `timeout` in seconds.
- `repo/`: the starting files. It becomes a fresh git repo with one commit.
- `check/`: the hidden tests, copied to `bench_hidden/` only after the agent is done.

Before you add a task, check that its hidden tests fail on `repo/` as it is and pass
on a fix you wrote yourself. Keep tasks small and in Python with the standard
library, so the check runs anywhere.

## Report

Lead with what changed and whether it matters. Give perf results as the `compare`
table, or as a ```chart bar chart of p95 frame time per scenario, before and after.
Give agent results as pass rate, median time and total cost per runner. Name the
build (commit, release or debug) and the machine, and say which runs you skipped.
