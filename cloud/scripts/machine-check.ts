#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Checks a real cloud machine on a deployed Worker (scripts/machine_check.ts):
// makes one, wakes it, runs a command on it and one in the agents' sandbox,
// puts it to sleep, wakes it from the snapshot, finds the file the command
// wrote, and removes it.
//
//   ARAKUN_CHECK_BASE=https://<host> ARAKUN_CHECK_SESSION=<token> node scripts/machine-check.ts
//
// The session is one of an account with the `cloud` flag and a linked GitHub
// account, which has no cloud machine of its own: the check makes one, and an
// account has at most one (cloud/README.md, "Checking a cloud machine"). Each
// step prints `ok` or `FAIL` with its time; the exit code is 1 at the first
// failure, whose step the last line names. The machine is removed however the
// check ends, Ctrl-C included. Node 24 or newer: the script imports .ts files.
//
// Across a deploy (cloud/README.md, "Checking a cloud machine"):
//
//   node scripts/machine-check.ts --before-deploy        # keeps the machine asleep, prints a nonce
//   node scripts/machine-check.ts --after-deploy <nonce> # the file is still there
//   node scripts/machine-check.ts --after-new-image      # the disk started empty

import { parseArgs } from "node:util";
import { check, openLink, workerApi } from "./machine_check.ts";

/// Tries to reach the machine's server for this long: the relay may still be
/// telling devices it is offline just after it dialed in.
const CONNECT_MS = 60_000;

const base = (process.env.ARAKUN_CHECK_BASE ?? "").replace(/\/$/, "");
const session = process.env.ARAKUN_CHECK_SESSION ?? "";
if (!/^https?:\/\/[^/]+$/.test(base) || !session) {
  console.error("Set ARAKUN_CHECK_BASE to the Worker's origin (https://<host>) and ARAKUN_CHECK_SESSION to the check account's session.");
  process.exit(2);
}

const { values: flags } = parseArgs({
  options: { "before-deploy": { type: "boolean" }, "after-deploy": { type: "string" }, "after-new-image": { type: "boolean" } },
});
const halves = [flags["before-deploy"], flags["after-deploy"] !== undefined, flags["after-new-image"]].filter(Boolean).length;
if (halves > 1) {
  console.error("Give one of --before-deploy, --after-deploy <nonce> and --after-new-image.");
  process.exit(2);
}
const across = flags["before-deploy"]
  ? "before"
  : flags["after-deploy"] !== undefined
    ? { after: flags["after-deploy"] }
    : flags["after-new-image"]
      ? { after: null }
      : undefined;

const stop = new AbortController();
for (const sig of ["SIGINT", "SIGTERM"]) {
  process.on(sig, () => {
    if (stop.signal.aborted) process.exit(130);
    console.error(`\n${sig}: stopping; the machine is being removed (again to quit at once)`);
    stop.abort();
  });
}

async function connect(label: string) {
  const until = Date.now() + CONNECT_MS;
  for (;;) {
    try {
      return await openLink(base, label, session);
    } catch (e) {
      if (Date.now() > until || stop.signal.aborted) throw e;
      await new Promise((r) => setTimeout(r, 3000));
    }
  }
}

console.log(`checking a cloud machine on ${base}`);
const result = await check({ api: workerApi(base, session), connect, log: (line) => console.log(line), signal: stop.signal, across });
if (result.ok && result.kept) {
  console.log(`\nkept ${result.kept.label} asleep; after the deploy: node scripts/machine-check.ts --after-deploy ${result.kept.nonce}`);
} else if (result.ok) {
  console.log("\nthe check passed");
} else {
  console.error(`\nthe check failed at: ${result.step}`);
}
// A wake still retrying after a stop would keep Node up.
process.exit(result.ok ? 0 : 1);
