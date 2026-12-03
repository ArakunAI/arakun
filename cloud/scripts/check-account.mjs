#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The machine check's account on the TEST Worker, `arakun-cloud-dev`, written
// straight into its D1 database: the test Worker has no GitHub OAuth secret,
// so nobody can sign in there with GitHub, and a cloud machine needs a linked
// GitHub account. It writes the account (on the `internal` plan), a GitHub
// identity with an ID no GitHub user has, the `cloud` flag, and a new session,
// then saves the session where the check reads it:
//
//   node scripts/check-account.mjs --base https://arakun-cloud-dev.<subdomain>.workers.dev \
//     --out ~/.config/arakun/cloud-dev/check.env
//
// The file gets ARAKUN_CHECK_BASE and ARAKUN_CHECK_SESSION, readable by you
// alone. Run it again for a new session; the old ones stay until they run out.
// It reaches D1 with wrangler's own Cloudflare login, so it can do nothing a
// person without that login could not; the database is named here, never
// production's, and production's check account signs in like anyone
// (cloud/README.md, "Checking a cloud machine").

import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { b64url, sha256, utf8 } from "../src/relay/frames.ts";
import { hex } from "../src/relay/label.ts";

const DATABASE = "arakun-cloud-dev";
const CLOUD_DIR = fileURLToPath(new URL("..", import.meta.url));
/// A fixed ID, so a second run updates the same account. Sign-in gives
/// random IDs from 2^32 to 2^53 (auth.ts), so one clashing with it is
/// unlikely; `peers.mjs --local` uses 9_000_000_001.
const ACCOUNT = 9_000_000_002;
/// A GitHub user ID far past any GitHub has given.
const GITHUB_ID = "9000000002";
const SESSION_DAYS = 90;

const args = new Map();
for (let i = 2; i < process.argv.length; i += 2) args.set(process.argv[i], process.argv[i + 1] ?? "");
const base = (args.get("--base") ?? "").replace(/\/$/, "");
const out = args.get("--out") ?? "";
if (!/^https:\/\/[^/]+$/.test(base) || !out) {
  console.error("usage: node scripts/check-account.mjs --base https://<test Worker host> --out <file>");
  process.exit(2);
}

const token = b64url(crypto.getRandomValues(new Uint8Array(32)));
const hash = hex(await sha256(utf8(token)));
const id = hex(crypto.getRandomValues(new Uint8Array(16)));
const now = Math.floor(Date.now() / 1000);
const sql = [
  `INSERT INTO accounts (id, login, created_at, last_seen_at, plan) VALUES (${ACCOUNT}, 'machine-check', ${now}, ${now}, 'internal') ON CONFLICT (id) DO UPDATE SET plan = 'internal', blocked_at = NULL;`,
  `INSERT INTO identities (provider, subject, account_id, linked_at) VALUES ('github', '${GITHUB_ID}', ${ACCOUNT}, ${now}) ON CONFLICT DO NOTHING;`,
  `INSERT INTO user_flags (account_id, flag, granted_at) VALUES (${ACCOUNT}, 'cloud', ${now}) ON CONFLICT DO NOTHING;`,
  `INSERT INTO sessions (token_hash, id, name, kind, account_id, created_at, expires_at, last_used_at) VALUES ('${hash}', '${id}', 'machine check', 'app', ${ACCOUNT}, ${now}, ${now + SESSION_DAYS * 86_400}, ${now});`,
].join(" ");
// The folder first, so a session is never made and then lost.
mkdirSync(dirname(out), { recursive: true, mode: 0o700 });
// --env="" is the top-level Worker, the only one with this database.
execFileSync("npx", ["wrangler", "d1", "execute", DATABASE, "--remote", "--env=", "--command", sql], { cwd: CLOUD_DIR, stdio: ["ignore", "ignore", "inherit"] });
writeFileSync(out, `ARAKUN_CHECK_BASE=${base}\nARAKUN_CHECK_SESSION=${token}\n`, { mode: 0o600 });
chmodSync(out, 0o600);
console.log(`account ${ACCOUNT} on ${DATABASE}: the cloud flag and a new session, saved in ${out}`);
