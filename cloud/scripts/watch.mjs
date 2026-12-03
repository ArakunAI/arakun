#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The watch from outside the Worker (scripts/watch.ts), as the workflows run
// it and as anyone can by hand:
//
//   ARAKUN_CHECK_BASE=https://app.arakun.dev node scripts/watch.mjs health [--was success|failure|github]
//   ARAKUN_CHECK_BASE=... ARAKUN_CHECK_SESSION=... node scripts/watch.mjs check [--was ...] [--context "<what ran it>"]
//   ARAKUN_CHECK_BASE=... ARAKUN_CHECK_SESSION=... node scripts/watch.mjs session
//
// - `health` calls the health route and exits 1 when it fails.
// - `check` runs scripts/machine-check.mjs, printing what it prints, and
//   exits with its code. It skips the check while the operator stops every
//   cloud machine, and with `--was github` (the daily run) while a deploy
//   runs, which checks after itself; a skip exits as the run before did.
// - `session` says how many days the check's session has left. It never fails.
//
// With STAFF_WEBHOOK set, `health` and `check` post to that Discord webhook
// when the outcome changes from the run before (`--was`; `github` asks GitHub
// for this workflow's run before, with GITHUB_TOKEN; without `--was`, each
// failure posts), and `session` posts when a renewal is due. Without it,
// what would be posted is printed. A post that fails is a warning, never a
// failed run: the run's outcome is the memory the next run reads.

import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { checkDetail, deployRunning, message, parseArgs, post, previousOutcome, probeHealth, renewText, sessionDaysLeft, skipCode, skipReason } from "./watch.ts";

const env = process.env;
const args = parseArgs(process.argv.slice(2));
const base = (env.ARAKUN_CHECK_BASE ?? "").replace(/\/$/, "");
const session = env.ARAKUN_CHECK_SESSION ?? "";
const webhook = env.STAFF_WEBHOOK ?? "";
const run = env.GITHUB_SERVER_URL && env.GITHUB_REPOSITORY && env.GITHUB_RUN_ID ? `${env.GITHUB_SERVER_URL}/${env.GITHUB_REPOSITORY}/actions/runs/${env.GITHUB_RUN_ID}` : undefined;

function usage(why) {
  console.error(`${why}\nusage: node scripts/watch.mjs health|check|session [--was success|failure|github] [--context <text>]`);
  process.exit(2);
}

if ("error" in args) usage(args.error);
if (!/^https?:\/\/[^/]+$/.test(base)) usage("Set ARAKUN_CHECK_BASE to the Worker's origin (https://<host>).");
if ((args.command === "check" || args.command === "session") && !session) usage("Set ARAKUN_CHECK_SESSION to the check account's session.");
const host = new URL(base).host;

async function was() {
  return args.was === "github" ? previousOutcome(env) : args.was;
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

if (args.command === "health") {
  const [result, before] = await Promise.all([probeHealth(base), was()]);
  console.log(result.ok ? `${base}/healthz works${result.stopped ? "; every cloud machine is stopped" : ""}` : `${base}/healthz fails: ${result.why}`);
  await say(message({ what: "health", host, outcome: result.ok ? "success" : "failure", was: before, detail: result.ok ? undefined : result.why, run }));
  process.exit(result.ok ? 0 : 1);
} else if (args.command === "check") {
  const [health, deploying, before] = await Promise.all([probeHealth(base), args.was === "github" ? deployRunning(env) : false, was()]);
  const skip = skipReason(health, deploying);
  if (skip) {
    const code = skipCode(before);
    console.log(`::notice::${skip}${code ? "; the last check failed, so this run stays red" : ""}`);
    process.exit(code);
  }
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
  await say(message({ what: "check", host, outcome: code === 0 ? "success" : "failure", was: before, context: args.context, detail: checkDetail(output, code), run }));
  process.exit(code);
} else {
  const days = await sessionDaysLeft(base, session);
  if (days === null) {
    console.log("the Worker did not say when the check's session runs out; the check itself will say if it no longer works");
  } else {
    console.log(`the check's session runs out in ${days} days`);
    await say(renewText(days));
  }
}
