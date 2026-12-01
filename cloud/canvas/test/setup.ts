// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { applyD1Migrations } from "cloudflare:test";
import { env } from "cloudflare:workers";

await applyD1Migrations(
  env.DB,
  (env as unknown as { TEST_MIGRATIONS: D1Migration[] }).TEST_MIGRATIONS,
);

// Who may come in is configuration: the tests' owner account is on the allowlist.
await env.DB.prepare(
  "INSERT OR IGNORE INTO allowlist (account_id, note, created_at) VALUES ('1001', 'tests', 0)",
).run();
