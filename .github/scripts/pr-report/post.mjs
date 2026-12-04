// Posts or updates the pull request report after a CI run (pr-report.yml).
//
// Reads the run's pr-report-* artifacts, the newest copy of each from CI runs
// on main as the baseline, and the job times of both; renders the comment with
// render.mjs and keeps one comment per pull request, found by its marker.
//
// Env: GH_TOKEN, GH_REPO, RUN_ID (the pull request's CI run), HEAD_SHA (its
// head commit), RUN_URL, and WORK (a scratch folder). DRY_RUN=1 prints the
// comment without posting it.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { MARKER, medianDurations, render, sanitize } from "./render.mjs";

const { GH_REPO: repo, RUN_ID: runId, HEAD_SHA: headSha, RUN_URL: runUrl } = process.env;
const work = process.env.WORK ?? "pr-report-work";
// Main runs to look through for a baseline. An artifact only comes from runs
// that changed its part (the Android job runs only for Android changes), so
// the newest one can be some way back.
const BASELINE_RUNS = 60;
// Main runs whose job times make the median.
const TIMING_RUNS = 10;

// Tries three times: the API answers a 502 now and then.
function gh(args, input) {
  for (let attempt = 1; ; attempt++) {
    try {
      return execFileSync("gh", args, { encoding: "utf8", input, maxBuffer: 64 << 20 });
    } catch (err) {
      if (attempt === 3) throw err;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5000 * attempt);
    }
  }
}

function api(path, ...args) {
  return JSON.parse(gh(["api", path, ...args]));
}

// Every page as one array: of each page's `key`, or of the pages themselves.
// `path` asks for per_page=100, so a shorter page is the last.
function apiList(path, key) {
  const all = [];
  for (let page = 1; ; page++) {
    const body = api(`${path}&page=${page}`);
    const items = key ? body[key] : body;
    all.push(...items);
    if (items.length < 100) return all;
  }
}

function download(run, name, dir) {
  mkdirSync(dir, { recursive: true });
  gh(["run", "download", String(run), "--repo", repo, "--name", name, "--dir", dir]);
  const file = join(dir, "report.json");
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null;
}

function merge(target, report) {
  for (const [key, value] of Object.entries(report)) {
    target[key] = key === "sizes" ? { ...target[key], ...value } : value;
  }
}

const artifacts = api(`repos/${repo}/actions/runs/${runId}/artifacts?per_page=100`).artifacts
  .filter((a) => a.name.startsWith("pr-report-") && !a.expired)
  .map((a) => a.name);

const head = {};
for (const name of artifacts) {
  try {
    merge(head, sanitize(download(runId, name, join(work, "head", name))));
  } catch (err) {
    console.log(`::warning::could not read ${name}: ${err.message}`);
  }
}

// The pull request comes from the report, so it is checked: its head must be
// the commit this run tested. A fork's pull request is not in
// workflow_run.pull_requests, so the event can't tell.
let pr = head.pr?.number;
if (pr) {
  const actual = api(`repos/${repo}/pulls/${pr}`).head.sha;
  if (actual !== headSha) {
    console.log(`Pull request #${pr} is at ${actual}, not ${headSha}: a newer push will report.`);
    process.exit(0);
  }
} else {
  const found = JSON.parse(
    gh(["pr", "list", "--repo", repo, "--state", "open", "--search", headSha, "--json", "number,headRefOid"]),
  ).filter((p) => p.headRefOid === headSha);
  if (found.length !== 1) {
    console.log(`No single open pull request has ${headSha} as its head.`);
    process.exit(0);
  }
  pr = found[0].number;
}

const mainRuns = api(
  `repos/${repo}/actions/workflows/ci.yml/runs?branch=main&event=push&status=completed&per_page=${BASELINE_RUNS}`,
).workflow_runs;

const base = {};
const baseShas = [];
const wanted = new Set(artifacts);
for (const run of mainRuns) {
  if (!wanted.size) break;
  const names = api(`repos/${repo}/actions/runs/${run.id}/artifacts?per_page=100`).artifacts
    .filter((a) => wanted.has(a.name) && !a.expired)
    .map((a) => a.name);
  for (const name of names) {
    try {
      const report = sanitize(download(run.id, name, join(work, "base", name)));
      // Lockfile changes on main are main's own; only the measurements compare.
      delete report.deps;
      delete report.pr;
      merge(base, report);
      baseShas.push(run.head_sha);
      wanted.delete(name);
    } catch (err) {
      console.log(`::warning::could not read ${name} from run ${run.id}: ${err.message}`);
    }
  }
}

const jobs = apiList(`repos/${repo}/actions/runs/${runId}/jobs?per_page=100`, "jobs");
const timed = mainRuns.filter((r) => r.conclusion === "success").slice(0, TIMING_RUNS);
const baseline = medianDurations(timed.map((r) => apiList(`repos/${repo}/actions/runs/${r.id}/jobs?per_page=100`, "jobs")));

const body = render({ head, base, jobs, baseline, headSha, runUrl, baseShas });
mkdirSync(work, { recursive: true });
writeFileSync(join(work, "comment.md"), body);
process.stdout.write(body);
if (process.env.DRY_RUN) process.exit(0);

const existing = apiList(`repos/${repo}/issues/${pr}/comments?per_page=100`)
  .find((c) => c.user?.login === "github-actions[bot]" && c.body?.startsWith(MARKER));
if (existing) {
  gh(["api", "--method", "PATCH", `repos/${repo}/issues/comments/${existing.id}`, "--input", "-"], JSON.stringify({ body }));
  console.log(`Updated the report on #${pr}.`);
} else {
  gh(["api", "--method", "POST", `repos/${repo}/issues/${pr}/comments`, "--input", "-"], JSON.stringify({ body }));
  console.log(`Posted the report on #${pr}.`);
}
