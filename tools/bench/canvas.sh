#!/usr/bin/env bash
# What the largest canvases cost in the Canvas tab, against its budget: an edit
# repainted in 16 ms, and 120 frames a second while the plane moves.
#
#   tools/bench/canvas.sh [--canvas DIR] [--frames N] [--app BIN] [--runs N]
#
# Without --canvas it writes a synthetic saved canvas of N frames (300) to
# target/bench/canvas-N with canvas_export.py. Then:
#   1. the engine side, in a release-local test build: opening the canvas's
#      largest page (every frame rendered on the tab's pool, at 1x and 2x) and
#      edits on frames spread over it (raster.rs open_bench, element.rs
#      edit_bench);
#   2. with --app, a release build of arakun: the `canvas` scenario of bench.py
#      in a test Arakun (--runs times, 1 by default), which times the first
#      paint and pans over every frame.
# It runs plain cargo; set CARGO to run another one.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
canvas="" frames=300 app="" runs=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --canvas) canvas="$2"; shift 2 ;;
    --frames) frames="$2"; shift 2 ;;
    --app) app="$2"; shift 2 ;;
    --runs) runs="$2"; shift 2 ;;
    -h|--help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [[ -z "$canvas" ]]; then
  canvas="$root/target/bench/canvas-$frames"
  [[ -f "$canvas/canvas.json" ]] || "$root/tools/bench/canvas_export.py" "$canvas" --frames "$frames"
fi
canvas="$(cd "$canvas" && pwd)"

echo "== engine: $canvas"
(cd "$root" && CANVAS_BENCH="$canvas" ${CARGO:-cargo} test --profile release-local --locked \
  --no-default-features --features canvas --bin arakun -- --ignored --exact --nocapture \
  --test-threads 1 canvas::raster::tests::open_bench canvas::element::tests::edit_bench)

if [[ -n "$app" ]]; then
  echo "== app: $app"
  "$root/tools/bench/bench.py" perf --bin "$app" --only canvas --runs "$runs" --canvas "$canvas"
fi
