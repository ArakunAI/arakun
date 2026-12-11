// Renders the pull request report comment from what measure.mjs wrote.
//
// Everything from the pull request's run is untrusted: a fork's pull request
// runs its own ci.yml, so it writes its own report.json and names its own
// jobs. Nothing from there reaches the comment as written: sizes and counts
// must be whole numbers, size labels come from SIZE_LABELS, lockfiles from
// LOCKFILES, and every other piece of text is cut to a few safe characters.
import { LOCKFILES } from "./measure.mjs";

export const MARKER = "<!-- arakun-pr-report -->";

// Label in report.json -> what the comment calls it, in the order shown.
export const SIZE_LABELS = {
  "release-binary": "Desktop app, Linux (stripped)",
  "mobile-dist": "Web page (mobile/dist)",
  "phone-dist": "Phone page (phone/dist)",
  "artifacts-kit-dist": "Artifact kit (artifacts-kit/dist)",
  "worker-cloud": "Cloud Worker",
  "worker-canvas": "Canvas Worker",
  "worker-admin": "Admin Worker and page",
  "worker-artifacts": "Artifacts Worker and page",
  "android-aab": "Android release bundle",
};

// Labels whose gzip size matters: what a browser or Worker loads. Their
// change is in gzip bytes; the others' in raw bytes.
const WEB = new Set(["phone-dist", "artifacts-kit-dist", "worker-cloud", "worker-canvas", "worker-admin", "worker-artifacts"]);
// Labels shown with their gzip size too: the web ones, and the binary, which
// ships compressed.
const SHOW_GZIP = new Set([...WEB, "release-binary"]);

const MAX_PACKAGES = 300;

// Letters, digits and a few marks; no markdown, HTML or @mentions.
export function plain(value, max = 80) {
  return String(value ?? "")
    .replace(/[^A-Za-z0-9 .,:;()/_+~^=-]/g, "")
    .slice(0, max);
}

function count(value) {
  return Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function packageName(value) {
  return typeof value === "string" && /^[@A-Za-z0-9._/-]{1,214}$/.test(value) ? value : null;
}

function versions(value) {
  return typeof value === "string" && /^[A-Za-z0-9.+_\-, ]{1,200}$/.test(value) ? value : null;
}

export function sanitize(report) {
  const out = {};
  if (!report || typeof report !== "object") return out;

  if (report.sizes && typeof report.sizes === "object") {
    out.sizes = {};
    for (const label of Object.keys(SIZE_LABELS)) {
      const size = report.sizes[label];
      const bytes = count(size?.bytes);
      const gzip = count(size?.gzip);
      if (bytes !== null && gzip !== null) out.sizes[label] = { bytes, gzip };
    }
  }

  if (report.tests) {
    const passed = count(report.tests.passed);
    const failed = count(report.tests.failed);
    const ignored = count(report.tests.ignored);
    if (passed !== null && failed !== null && ignored !== null) out.tests = { passed, failed, ignored };
  }

  if (report.deps) {
    out.deps = {};
    for (const kind of ["added", "removed", "changed"]) {
      const list = Array.isArray(report.deps[kind]) ? report.deps[kind] : [];
      out.deps[kind] = list
        .filter((p) => LOCKFILES.includes(p?.lockfile) && packageName(p.name))
        .map((p) =>
          kind === "changed"
            ? { lockfile: p.lockfile, name: p.name, from: versions(p.from) ?? "?", to: versions(p.to) ?? "?" }
            : { lockfile: p.lockfile, name: p.name, version: versions(p.version) ?? "?" },
        );
    }
  }

  const number = count(report.pr?.number);
  const sha = typeof report.pr?.head_sha === "string" && /^[0-9a-f]{40}$/.test(report.pr.head_sha) ? report.pr.head_sha : null;
  if (number && sha) out.pr = { number, head_sha: sha };
  return out;
}

export function formatBytes(n) {
  const abs = Math.abs(n);
  if (abs < 1000) return `${n} B`;
  if (abs < 1e6) return `${(n / 1e3).toFixed(1)} kB`;
  if (abs < 1e9) return `${(n / 1e6).toFixed(2)} MB`;
  return `${(n / 1e9).toFixed(2)} GB`;
}

function signed(text, n) {
  return n > 0 ? `+${text}` : text;
}

function percent(now, before) {
  if (!before) return "";
  const p = ((now - before) / before) * 100;
  if (Math.abs(p) < 0.05) return "";
  return ` (${p > 0 ? "+" : ""}${p.toFixed(1)}%)`;
}

export function sizeChange(now, before) {
  if (before === undefined) return "new";
  const d = now - before;
  if (d === 0) return "no change";
  const text = `${signed(formatBytes(d), d)}${percent(now, before)}`;
  // Growth of 1% or more stands out; a shrink never needs to.
  return d > 0 && d / before >= 0.01 ? `**${text}**` : text;
}

export function formatDuration(seconds) {
  const s = Math.round(seconds);
  if (s < 60) return `${s}s`;
  return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

// name -> seconds, for jobs that ran to the end.
export function jobDurations(jobs) {
  const out = new Map();
  for (const job of jobs ?? []) {
    if (job.conclusion !== "success" && job.conclusion !== "failure") continue;
    if (!job.started_at || !job.completed_at) continue;
    const seconds = (Date.parse(job.completed_at) - Date.parse(job.started_at)) / 1000;
    if (Number.isFinite(seconds) && seconds >= 0) out.set(plain(job.name), seconds);
  }
  return out;
}

export function medianDurations(runs) {
  const all = new Map();
  for (const jobs of runs) {
    for (const [name, seconds] of jobDurations(jobs)) all.set(name, [...(all.get(name) ?? []), seconds]);
  }
  return new Map([...all].map(([name, list]) => [name, median(list)]));
}

function sizesSection(head, base) {
  const rows = [];
  for (const [label, title] of Object.entries(SIZE_LABELS)) {
    const now = head.sizes?.[label];
    if (!now) continue;
    const before = base.sizes?.[label];
    const web = WEB.has(label);
    const value = (s) =>
      SHOW_GZIP.has(label) ? `${formatBytes(s.bytes)} (${formatBytes(s.gzip)} gzip)` : formatBytes(s.bytes);
    const change = web
      ? `${sizeChange(now.gzip, before?.gzip)}${before ? " gzip" : ""}`
      : sizeChange(now.bytes, before?.bytes);
    rows.push(`| ${title} | ${before ? value(before) : "–"} | ${value(now)} | ${change} |`);
  }
  if (!rows.length) return [];
  return ["### Sizes", "", "| | main | this pull request | change |", "| --- | ---: | ---: | ---: |", ...rows, ""];
}

function depsSection(deps) {
  if (!deps) return [];
  const { added, removed, changed } = deps;
  const total = added.length + removed.length + changed.length;
  if (!total) return ["### Dependencies", "", "No dependency changes.", ""];

  const rows = [
    ...added.map((p) => `| added | \`${p.name}\` | ${p.version} | ${p.lockfile} |`),
    ...removed.map((p) => `| removed | \`${p.name}\` | ${p.version} | ${p.lockfile} |`),
    ...changed.map((p) => `| updated | \`${p.name}\` | ${p.from} → ${p.to} | ${p.lockfile} |`),
  ];
  const shown = rows.slice(0, MAX_PACKAGES);
  const parts = [
    added.length && `${added.length} added`,
    removed.length && `${removed.length} removed`,
    changed.length && `${changed.length} updated`,
  ].filter(Boolean);
  return [
    "### Dependencies",
    "",
    `${parts.join(", ")}.`,
    "",
    "<details><summary>Packages</summary>",
    "",
    "| | package | version | lockfile |",
    "| --- | --- | --- | --- |",
    ...shown,
    ...(rows.length > shown.length ? [`| | ${rows.length - shown.length} more | | |`] : []),
    "",
    "</details>",
    "",
  ];
}

function testsSection(head, base) {
  if (!head.tests) return [];
  const { passed, failed, ignored } = head.tests;
  let line = `${passed} passed`;
  if (base.tests) {
    const d = passed - base.tests.passed;
    line += d ? ` (${d > 0 ? "+" : ""}${d} since main)` : " (as many as main)";
  }
  if (failed) line += `, ${failed} failed`;
  if (ignored) line += `, ${ignored} ignored`;
  return ["### Rust tests", "", `${line}.`, ""];
}

function ciSection(jobs, baseline) {
  const durations = jobDurations(jobs);
  if (!durations.size) return [];
  const rows = [];
  let slower = 0;
  for (const [name, seconds] of [...durations].sort((a, b) => b[1] - a[1])) {
    const before = baseline.get(name);
    let change = "–";
    if (before !== undefined) {
      const d = seconds - before;
      // Under a minute or a fifth of main's time is noise: runners vary that much.
      const notable = d >= 60 && d / before >= 0.2;
      if (notable) slower++;
      change = `${d >= 0 ? "+" : "−"}${formatDuration(Math.abs(d))}`;
      if (notable) change = `**${change}**`;
    }
    rows.push(`| ${name} | ${before !== undefined ? formatDuration(before) : "–"} | ${formatDuration(seconds)} | ${change} |`);
  }
  const summary = slower
    ? `${slower} job(s) took notably longer than on main`
    : "No job took notably longer than on main";
  return [
    "### CI time",
    "",
    `<details><summary>${summary}</summary>`,
    "",
    "| job | main (median) | this run | change |",
    "| --- | ---: | ---: | ---: |",
    ...rows,
    "",
    "</details>",
    "",
  ];
}

// head, base: sanitized reports. jobs: this run's jobs from the API.
// baseline: job name -> main's median seconds. baseShas: main commits measured.
export function render({ head, base, jobs = [], baseline = new Map(), headSha, runUrl, baseShas = [] }) {
  const short = (sha) => plain(sha).slice(0, 7);
  const lines = [MARKER, "## Pull request report", ""];
  const against = baseShas.length ? `main at ${[...new Set(baseShas.map(short))].map((s) => `\`${s}\``).join(", ")}` : "main";
  lines.push(`For \`${short(headSha)}\`, compared with ${against} ([CI run](${runUrl})).`, "");
  const sections = [
    ...sizesSection(head, base),
    ...depsSection(head.deps),
    ...testsSection(head, base),
    ...ciSection(jobs, baseline),
  ];
  if (!sections.length) lines.push("Nothing was measured in this run.", "");
  lines.push(...sections);
  lines.push("<sub>Updated after each CI run by `.github/workflows/pr-report.yml`.</sub>");
  return `${lines.join("\n")}\n`;
}
