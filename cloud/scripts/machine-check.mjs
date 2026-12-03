#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Checks a real cloud machine on a deployed Worker (scripts/machine_check.ts):
// makes one, wakes it, runs a command on it, puts it to sleep, wakes it from
// the snapshot, finds the file the command wrote, and removes it.
//
//   ARAKUN_CHECK_BASE=https://<host> ARAKUN_CHECK_SESSION=<token> node scripts/machine-check.mjs
//
// The session is one of an account with the `cloud` flag and a linked GitHub
// account, which has no cloud machine of its own: the check makes one, and an
// account has at most one (cloud/README.md, "Checking a cloud machine"). Each
// step prints `ok` or `FAIL` with its time; the exit code is 1 at the first
// failure, whose step the last line names. The machine is removed however the
// check ends, Ctrl-C included. Node 24 or newer: the script imports .ts files.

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

const stop = new AbortController();
for (const sig of ["SIGINT", "SIGTERM"]) {
  process.on(sig, () => {
    if (stop.signal.aborted) process.exit(130);
    console.error(`\n${sig}: stopping; the machine is being removed (again to quit at once)`);
    stop.abort();
  });
}

async function connect(label) {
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
// The workflows set ARAKUN_CHECK_ALONE=1: their concurrency group keeps two
// checks from running at once, so an awake leftover is a dead run's.
const alone = process.env.ARAKUN_CHECK_ALONE === "1";
const result = await check({ api: workerApi(base, session), connect, log: (line) => console.log(line), signal: stop.signal, alone });
if (result.ok) {
  console.log("\nthe check passed");
} else {
  console.error(`\nthe check failed at: ${result.step}`);
}
// A wake still retrying after a stop would keep Node up.
process.exit(result.ok ? 0 : 1);
