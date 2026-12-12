// Measures one part of a CI run for the pull request report (pr-report.yml)
// and adds it to $REPORT_DIR/report.json, which the job uploads as its
// pr-report-<job> artifact. On main the same artifacts are the baselines a
// pull request is compared with.
//
//   measure.mjs size <label> <path>...   raw and gzip bytes of files or folders
//   measure.mjs tests <junit.xml>...      Rust tests run, from nextest's JUnit reports
//   measure.mjs deps <base-ref>           lockfile changes from <base-ref> to the work tree
//   measure.mjs pr                        the pull request's number and head
//
// Uses only Node's standard library and git, so a job needs no npm install.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { gzipSync } from "node:zlib";

export const LOCKFILES = [
  "Cargo.lock",
  "cloud/package-lock.json",
  "cloud/admin/package-lock.json",
  "cloud/artifacts/package-lock.json",
  "cloud/canvas/package-lock.json",
  "mobile/package-lock.json",
  "artifacts-kit/package-lock.json",
];

function filesUnder(path) {
  const stat = statSync(path);
  if (!stat.isDirectory()) return [path];
  return readdirSync(path, { recursive: true })
    .map((name) => join(path, name))
    .filter((file) => statSync(file).isFile() && !file.endsWith(".map"))
    .sort();
}

// Raw bytes, and gzip bytes summed per file: what a server sends for each.
// Source maps are left out; nobody downloads them.
export function measureSize(paths) {
  let bytes = 0;
  let gzip = 0;
  for (const path of paths) {
    for (const file of filesUnder(path)) {
      const data = readFileSync(file);
      bytes += data.length;
      gzip += gzipSync(data, { level: 9 }).length;
    }
  }
  return { bytes, gzip };
}

// Counts the <testcase> elements of a JUnit report: one with <failure> or
// <error> failed, one with <skipped> was ignored, the rest passed.
export function countTests(xml) {
  const counts = { passed: 0, failed: 0, ignored: 0 };
  for (const m of xml.matchAll(/<testcase\b[^>]*?(?:\/>|>([\s\S]*?)<\/testcase>)/g)) {
    const body = m[1] ?? "";
    if (/<(failure|error)\b/.test(body)) counts.failed += 1;
    else if (/<skipped\b/.test(body)) counts.ignored += 1;
    else counts.passed += 1;
  }
  return counts;
}

// name -> sorted versions. Cargo.lock can hold one crate at several versions.
export function cargoPackages(text) {
  const packages = new Map();
  for (const block of text.split(/^\[\[package\]\]$/m).slice(1)) {
    const name = block.match(/^name = "([^"]+)"$/m)?.[1];
    const version = block.match(/^version = "([^"]+)"$/m)?.[1];
    // Only crates from a registry or git: the workspace's own crates have no source.
    if (!name || !version || !/^source = /m.test(block)) continue;
    packages.set(name, [...(packages.get(name) ?? []), version].sort());
  }
  return packages;
}

// Every installed package, dev ones included, keyed by its name.
export function npmPackages(text) {
  const packages = new Map();
  for (const [path, info] of Object.entries(JSON.parse(text).packages ?? {})) {
    if (!path || info.link || !info.version) continue;
    const name = info.name ?? path.slice(path.lastIndexOf("node_modules/") + "node_modules/".length);
    packages.set(name, [...new Set([...(packages.get(name) ?? []), info.version])].sort());
  }
  return packages;
}

export function diffPackages(lockfile, before, after) {
  const added = [];
  const removed = [];
  const changed = [];
  for (const [name, versions] of after) {
    const old = before.get(name);
    if (!old) added.push({ lockfile, name, version: versions.join(", ") });
    else if (old.join() !== versions.join()) {
      changed.push({ lockfile, name, from: old.join(", "), to: versions.join(", ") });
    }
  }
  for (const [name, versions] of before) {
    if (!after.has(name)) removed.push({ lockfile, name, version: versions.join(", ") });
  }
  return { added, removed, changed };
}

function gitShow(ref, path) {
  try {
    return execFileSync("git", ["show", `${ref}:${path}`], { encoding: "utf8", maxBuffer: 64 << 20 });
  } catch {
    return null;
  }
}

export function lockfileChanges(baseRef) {
  const all = { added: [], removed: [], changed: [] };
  for (const lockfile of LOCKFILES) {
    const before = gitShow(baseRef, lockfile);
    const after = existsSync(lockfile) ? readFileSync(lockfile, "utf8") : null;
    if (before === after) continue;
    // A lockfile that is new or gone counts as empty on that side.
    const [parse, empty] = lockfile.endsWith(".lock") ? [cargoPackages, ""] : [npmPackages, "{}"];
    const diff = diffPackages(lockfile, parse(before ?? empty), parse(after ?? empty));
    for (const key of Object.keys(all)) all[key].push(...diff[key]);
  }
  return all;
}

function update(change) {
  const dir = process.env.REPORT_DIR ?? "pr-report";
  mkdirSync(dir, { recursive: true });
  const file = join(dir, "report.json");
  const report = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : { version: 1 };
  change(report);
  writeFileSync(file, `${JSON.stringify(report, null, 2)}\n`);
}

function main([command, ...args]) {
  switch (command) {
    case "size": {
      const [label, ...paths] = args;
      const size = measureSize(paths);
      console.log(`${label}: ${size.bytes} bytes, ${size.gzip} gzip`);
      update((r) => {
        r.sizes = { ...r.sizes, [label]: size };
      });
      break;
    }
    case "tests": {
      const counts = { passed: 0, failed: 0, ignored: 0 };
      for (const file of args) {
        for (const [key, n] of Object.entries(countTests(readFileSync(file, "utf8")))) counts[key] += n;
      }
      console.log(`tests: ${JSON.stringify(counts)}`);
      update((r) => {
        r.tests = counts;
      });
      break;
    }
    case "deps": {
      const deps = lockfileChanges(args[0]);
      console.log(`deps: ${deps.added.length} added, ${deps.removed.length} removed, ${deps.changed.length} changed`);
      update((r) => {
        r.deps = deps;
      });
      break;
    }
    case "pr": {
      const event = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8"));
      update((r) => {
        r.pr = { number: event.pull_request.number, head_sha: event.pull_request.head.sha };
      });
      break;
    }
    default:
      console.error(`measure.mjs: unknown command ${command}`);
      process.exit(2);
  }
}

if (import.meta.url === `file://${process.argv[1]}`) main(process.argv.slice(2));
