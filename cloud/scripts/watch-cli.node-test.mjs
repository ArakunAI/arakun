// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Runs scripts/watch.mjs itself, as the workflows do, against a stub of the
// Worker, GitHub's API and the Discord webhook, for what decides whether a
// check runs: the stop switch, a deploy in progress, and how a skip exits.
// Node's own test runner, not vitest: vitest runs in workerd, which cannot
// start a process.
//
//   node --test scripts/watch-cli.node-test.mjs

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

const SCRIPT = fileURLToPath(new URL("./watch.mjs", import.meta.url));

/// What the stub answers, set by each test, and the paths it was asked.
const stub = { stopped: false, deploying: false, previous: "success", asked: [], posts: [] };
let server;
let base;

before(async () => {
  server = createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      const path = req.url ?? "";
      stub.asked.push(path);
      const json = (status, value) => {
        res.writeHead(status, { "Content-Type": "application/json" });
        res.end(JSON.stringify(value));
      };
      if (path === "/healthz") return json(200, { ok: true, database: true, cloud_stopped: stub.stopped });
      if (path === "/hook") {
        stub.posts.push(JSON.parse(body).content);
        return json(204, null);
      }
      if (path.startsWith("/api/repos/o/r/actions/workflows/release.yml/runs?status=in_progress")) return json(200, { workflow_runs: stub.deploying ? [{ id: 7 }] : [] });
      if (path.startsWith("/api/repos/o/r/actions/workflows/cloud-deploy.yml/runs?status=in_progress")) return json(200, { workflow_runs: [] });
      if (path.startsWith("/api/repos/o/r/actions/runs/7/jobs")) return json(200, { jobs: [{ name: "Cloud / Deploy the cloud, admin and artifacts Workers", status: "in_progress" }] });
      if (path.startsWith("/api/repos/o/r/actions/workflows/cloud-check.yml/runs")) return json(200, { workflow_runs: [{ id: 1, conclusion: stub.previous }] });
      // The check's first request: the account's machines. Refused, so a
      // check that runs ends at once.
      return json(401, { error: "not signed in" });
    });
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  base = `http://127.0.0.1:${server.address().port}`;
});

after(() => server.close());

/// Runs `watch.mjs check` with `args` and returns its exit code.
async function check(args, { stopped = false, deploying = false, previous = "success" } = {}) {
  Object.assign(stub, { stopped, deploying, previous, asked: [], posts: [] });
  const child = spawn(process.execPath, [SCRIPT, "check", ...args], {
    stdio: "ignore",
    env: {
      PATH: process.env.PATH,
      ARAKUN_CHECK_BASE: base,
      ARAKUN_CHECK_SESSION: "session",
      STAFF_WEBHOOK: `${base}/hook`,
      GITHUB_API_URL: `${base}/api`,
      GITHUB_REPOSITORY: "o/r",
      GITHUB_RUN_ID: "2",
      GITHUB_TOKEN: "token",
      GITHUB_WORKFLOW_REF: "o/r/.github/workflows/cloud-check.yml@refs/heads/main",
    },
  });
  return new Promise((resolve) => child.on("close", resolve));
}

const ran = () => stub.asked.includes("/cloud/machines");

test("skips while every machine is stopped, green after a pass", async () => {
  assert.equal(await check(["--was", "github"], { stopped: true }), 0);
  assert.equal(ran(), false);
  assert.deepEqual(stub.posts, []);
});

test("skips while stopped, red without a post after a failure", async () => {
  assert.equal(await check(["--was", "github"], { stopped: true, previous: "failure" }), 1);
  assert.equal(ran(), false);
  assert.deepEqual(stub.posts, []);
});

test("the daily check skips while a release deploys", async () => {
  assert.equal(await check(["--was", "github"], { deploying: true }), 0);
  assert.equal(ran(), false);
  assert.ok(stub.asked.some((p) => p.startsWith("/api/repos/o/r/actions/runs/7/jobs")));
});

test("the deploy's own check runs during a deploy and posts its failure", async () => {
  assert.equal(await check(["--context", "after the deploy"], { deploying: true }), 1);
  assert.equal(ran(), true);
  assert.equal(stub.asked.some((p) => p.startsWith("/api/")), false);
  assert.equal(stub.posts.length, 1);
  assert.match(stub.posts[0], /failed \(after the deploy\) at remove an earlier check's machine/);
});

test("the daily check runs when nothing stops it", async () => {
  assert.equal(await check(["--was", "github"]), 1);
  assert.equal(ran(), true);
  assert.match(stub.posts[0] ?? "", /Cloud machine check\*\* failed/);
});
