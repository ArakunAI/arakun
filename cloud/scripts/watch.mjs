#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The watch from outside the Worker (scripts/watch.ts), as the workflows run
// it and as anyone can by hand:
//
//   ARAKUN_CHECK_BASE=https://app.arakun.dev node scripts/watch.mjs health [--was success|failure|github]
//   ARAKUN_CHECK_BASE=... ARAKUN_CHECK_SESSION=... node scripts/watch.mjs check [--was ...] [--context "<what ran it>"]
//   ARAKUN_CHECK_BASE=... ARAKUN_CHECK_SESSION=... node scripts/watch.mjs session
//
// - `health` calls the health route and exits 1 when it fails. On GitHub it
//   writes `stopped=true|false` to the step's outputs.
// - `check` runs scripts/machine-check.mjs, printing what it prints, and
//   exits with its code.
// - `session` says how many days the check's session has left. It never fails.
//
// With STAFF_WEBHOOK set, `health` and `check` post to that Discord webhook
// when the outcome changes from the run before (`--was`; `github` asks GitHub
// for this workflow's run before, with GITHUB_TOKEN; without `--was`, each
// failure posts), and `session` posts when a renewal is due. Without it,
// what would be posted is printed. A post that fails is a warning, never a
// failed run: the run's outcome is the memory the next run reads.

import { spawn } from "node:child_process";
import { appendFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { checkFailure, message, post, previousOutcome, probeHealth, renewText, sessionDaysLeft } from "./watch.ts";

const [command, ...rest] = process.argv.slice(2);
const flags = new Map();
for (let i = 0; i < rest.length; i += 2) flags.set(rest[i], rest[i + 1] ?? "");

const base = (process.env.ARAKUN_CHECK_BASE ?? "").replace(/\/$/, "");
const session = process.env.ARAKUN_CHECK_SESSION ?? "";
const webhook = process.env.STAFF_WEBHOOK ?? "";
const env = process.env;
const run = env.GITHUB_SERVER_URL && env.GITHUB_REPOSITORY && env.GITHUB_RUN_ID ? `${env.GITHUB_SERVER_URL}/${env.GITHUB_REPOSITORY}/actions/runs/${env.GITHUB_RUN_ID}` : undefined;

function usage(why) {
  console.error(`${why}\nusage: node scripts/watch.mjs health|check|session [--was success|failure|github] [--context <text>]`);
  process.exit(2);
}

for (const name of flags.keys()) if (name !== "--was" && name !== "--context") usage(`no such flag: ${name}`);
if (!/^https?:\/\/[^/]+$/.test(base)) usage("Set ARAKUN_CHECK_BASE to the Worker's origin (https://<host>).");
if ((command === "check" || command === "session") && !session) usage("Set ARAKUN_CHECK_SESSION to the check account's session.");
const wasFlag = flags.get("--was");
if (wasFlag !== undefined && !["success", "failure", "github"].includes(wasFlag)) usage(`--was is success, failure or github, not ${wasFlag}`);

async function was() {
  if (wasFlag === "github") return previousOutcome(env);
  return wasFlag;
}

async function say(text) {
  if (text === null) return;
  if (!webhook) {
    console.log(`would post (STAFF_WEBHOOK is not set): ${text}`);
    return;
  }
  if (await post(webhook, text)) console.log(`posted: ${text}`);
  else console.log(`::warning::the staff webhook did not take the post: ${text}`);
}

const host = new URL(base || "http://unset").host;

if (command === "health") {
  const [result, before] = await Promise.all([probeHealth(base), was()]);
  console.log(result.ok ? `${base}/healthz works${result.stopped ? "; every cloud machine is stopped" : ""}` : `${base}/healthz fails: ${result.why}`);
  if (env.GITHUB_OUTPUT) appendFileSync(env.GITHUB_OUTPUT, `stopped=${result.ok && result.stopped}\n`);
  await say(message({ what: "health", host, outcome: result.ok ? "success" : "failure", was: before, detail: result.ok ? undefined : result.why, run }));
  process.exit(result.ok ? 0 : 1);
} else if (command === "check") {
  const before = await was();
  const script = fileURLToPath(new URL("./machine-check.mjs", import.meta.url));
  const child = spawn(process.execPath, [script], { stdio: ["ignore", "pipe", "pipe"], env });
  let output = "";
  child.stdout.on("data", (d) => {
    process.stdout.write(d);
    output += d;
  });
  child.stderr.on("data", (d) => {
    process.stderr.write(d);
    output += d;
  });
  // A stop goes to the check, which removes its machine before it ends.
  for (const sig of ["SIGINT", "SIGTERM"]) process.on(sig, () => child.kill(sig));
  const code = await new Promise((resolve) => child.on("close", (c) => resolve(c ?? 1)));
  const failed = checkFailure(output);
  const detail = failed ? `${failed.step}${failed.error ? `: ${failed.error}` : ""}` : code === 0 ? undefined : `the script ended with ${code} before a step`;
  await say(message({ what: "check", host, outcome: code === 0 ? "success" : "failure", was: before, context: flags.get("--context"), detail, run }));
  process.exit(code);
} else if (command === "session") {
  const days = await sessionDaysLeft(base, session);
  if (days === null) {
    console.log("the Worker did not say when the check's session runs out; the check itself will say if it no longer works");
  } else {
    console.log(`the check's session runs out in ${days} days`);
    await say(renewText(days));
  }
} else {
  usage(command ? `no such command: ${command}` : "no command");
}
