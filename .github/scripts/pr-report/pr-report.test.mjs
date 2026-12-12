// node --test .github/scripts/pr-report/
import assert from "node:assert/strict";
import { test } from "node:test";
import { cargoPackages, countTests, diffPackages, npmPackages } from "./measure.mjs";
import { MARKER, formatBytes, medianDurations, plain, render, sanitize, sizeChange } from "./render.mjs";

test("counts the test cases of a JUnit report", () => {
  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="4" failures="1" errors="0">
  <testsuite name="arakun::bin/arakun" tests="4" disabled="0" errors="0" failures="1">
    <testcase name="a::passes" classname="arakun::bin/arakun" time="0.01">
    </testcase>
    <testcase name="a::also_passes" classname="arakun::bin/arakun" time="0.01"/>
    <testcase name="a::fails" classname="arakun::bin/arakun" time="0.02">
      <failure type="test failure">assertion failed</failure>
    </testcase>
    <testcase name="a::ignored" classname="arakun::bin/arakun" time="0">
      <skipped/>
    </testcase>
  </testsuite>
</testsuites>`;
  assert.deepEqual(countTests(xml), { passed: 2, failed: 1, ignored: 1 });
});

test("reads registry crates from Cargo.lock and skips the workspace's own", () => {
  const lock = `version = 4

[[package]]
name = "arakun"
version = "0.7.0"

[[package]]
name = "serde"
version = "1.0.200"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "syn"
version = "2.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "syn"
version = "1.0.109"
source = "registry+https://github.com/rust-lang/crates.io-index"
`;
  const packages = cargoPackages(lock);
  assert.equal(packages.has("arakun"), false);
  assert.deepEqual(packages.get("syn"), ["1.0.109", "2.0.1"]);
});

test("reads npm packages, nested ones by their own name", () => {
  const lock = JSON.stringify({
    packages: {
      "": { name: "cloud", version: "1.0.0" },
      "node_modules/zod": { version: "4.0.0" },
      "node_modules/a/node_modules/zod": { version: "3.0.0" },
      "node_modules/@scope/pkg": { version: "1.2.3" },
      "node_modules/local": { link: true },
    },
  });
  const packages = npmPackages(lock);
  assert.deepEqual(packages.get("zod"), ["3.0.0", "4.0.0"]);
  assert.deepEqual(packages.get("@scope/pkg"), ["1.2.3"]);
  assert.equal(packages.has("local"), false);
});

test("diffs packages into added, removed and changed", () => {
  const before = new Map([["a", ["1.0.0"]], ["b", ["1.0.0"]], ["c", ["2.0.0"]]]);
  const after = new Map([["a", ["1.0.0"]], ["c", ["2.1.0"]], ["d", ["0.1.0"]]]);
  assert.deepEqual(diffPackages("Cargo.lock", before, after), {
    added: [{ lockfile: "Cargo.lock", name: "d", version: "0.1.0" }],
    removed: [{ lockfile: "Cargo.lock", name: "b", version: "1.0.0" }],
    changed: [{ lockfile: "Cargo.lock", name: "c", from: "2.0.0", to: "2.1.0" }],
  });
});

test("sanitize drops what a fork could use to write its own text", () => {
  const clean = sanitize({
    sizes: { "release-binary": { bytes: 10, gzip: 5 }, "made-up": { bytes: 1, gzip: 1 }, "mobile-dist": { bytes: -1, gzip: 2 } },
    tests: { passed: 1.5, failed: 0, ignored: 0 },
    deps: {
      added: [
        { lockfile: "Cargo.lock", name: "ok-crate", version: "1.0.0" },
        { lockfile: "Cargo.lock", name: "[click](https://evil)", version: "1" },
        { lockfile: "../etc/passwd", name: "x", version: "1" },
        { lockfile: "Cargo.lock", name: "v", version: "<img src=x>" },
      ],
    },
    pr: { number: 5, head_sha: "not a sha" },
  });
  assert.deepEqual(clean.sizes, { "release-binary": { bytes: 10, gzip: 5 } });
  assert.equal(clean.tests, undefined);
  assert.deepEqual(clean.deps.added, [
    { lockfile: "Cargo.lock", name: "ok-crate", version: "1.0.0" },
    { lockfile: "Cargo.lock", name: "v", version: "?" },
  ]);
  assert.equal(clean.pr, undefined);
  assert.equal(plain("@someone <b>[x](y)</b> `z`"), "someone bx(y)/b z");
});

test("formats sizes and changes", () => {
  assert.equal(formatBytes(999), "999 B");
  assert.equal(formatBytes(1500), "1.5 kB");
  assert.equal(formatBytes(-2_500_000), "-2.50 MB");
  assert.equal(sizeChange(100, undefined), "new");
  assert.equal(sizeChange(100, 100), "no change");
  assert.equal(sizeChange(1_020_000, 1_000_000), "**+20.0 kB (+2.0%)**");
  assert.equal(sizeChange(1_000_500, 1_000_000), "+500 B (+0.1%)");
  assert.equal(sizeChange(900_000, 1_000_000), "-100.0 kB (-10.0%)");
});

test("takes the median of each job across main's runs", () => {
  const job = (name, seconds) => ({
    name,
    conclusion: "success",
    started_at: "2026-12-01T00:00:00Z",
    completed_at: new Date(Date.parse("2026-12-01T00:00:00Z") + seconds * 1000).toISOString(),
  });
  const medians = medianDurations([[job("Tests", 100)], [job("Tests", 300)], [job("Tests", 200), { name: "Skipped", conclusion: "skipped" }]]);
  assert.deepEqual([...medians], [["Tests", 200]]);
});

test("renders a report with every section", () => {
  const job = (name, start, end) => ({ name, conclusion: "success", started_at: start, completed_at: end });
  const body = render({
    head: {
      sizes: { "release-binary": { bytes: 61_500_000, gzip: 20_000_000 }, "mobile-dist": { bytes: 1_100_000, gzip: 300_000 } },
      tests: { passed: 4210, failed: 0, ignored: 37 },
      deps: { added: [{ lockfile: "Cargo.lock", name: "tokio-util", version: "0.7.0" }], removed: [], changed: [] },
    },
    base: { sizes: { "release-binary": { bytes: 61_000_000, gzip: 19_900_000 } }, tests: { passed: 4198, failed: 0, ignored: 37 } },
    jobs: [job("Tests (Linux, no browser)", "2026-12-04T10:00:00Z", "2026-12-04T10:12:00Z")],
    baseline: new Map([["Tests (Linux, no browser)", 360]]),
    headSha: "0123456789abcdef0123456789abcdef01234567",
    runUrl: "https://github.com/ArakunAI/arakun/actions/runs/1",
    baseShas: ["fedcba9876543210fedcba9876543210fedcba98"],
  });
  assert.ok(body.startsWith(MARKER));
  assert.match(body, /compared with main at `fedcba9`/);
  assert.match(body, /\| Desktop app, Linux \(stripped\) \| 61\.00 MB \(19\.90 MB gzip\) \| 61\.50 MB \(20\.00 MB gzip\) \| \+500\.0 kB \(\+0\.8%\) \|/);
  assert.match(body, /\| Phone page \(mobile\/dist\) \| – \| 1\.10 MB \(300\.0 kB gzip\) \| new \|/);
  assert.match(body, /1 added\./);
  assert.match(body, /4210 passed \(\+12 since main\), 37 ignored\./);
  assert.match(body, /1 job\(s\) took notably longer than on main/);
  assert.match(body, /\| Tests \(Linux, no browser\) \| 6m 00s \| 12m 00s \| \*\*\+6m 00s\*\* \|/);
});
