// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// GET /healthz, which the scheduled watch (.github/workflows/cloud-health.yml)
// calls every 15 minutes: one row read from D1 and the stop switch read from
// KV, so it says whether the Worker can reach what every request needs.
//
//   200 { ok: true,  database: true,  cloud_stopped: false | true }
//   503 { ok: false, database: false | true, cloud_stopped: false | true | null }
//
// Anyone may call it, so it says only whether each answers: no error text, no
// counts and not the stop's reason, which owners read but strangers need not.
// `cloud_stopped` is null when KV did not answer. A stop is the operator's
// choice, not a fault, so it keeps `ok`.

import { STOP_ALL_KEY, stopReason } from "./cloud_meter";
import type { Env } from "./util";

export async function health(env: Env): Promise<Response> {
  const [database, stopped] = await Promise.all([
    (async () => {
      try {
        // A table every deploy has, so a database without the migrations fails.
        await env.DB.prepare("SELECT 1 FROM accounts LIMIT 1").first();
        return true;
      } catch {
        return false;
      }
    })(),
    env.CONFIG.get(STOP_ALL_KEY).then(
      (text) => stopReason(text) !== null,
      () => null,
    ),
  ]);
  const ok = database && stopped !== null;
  return Response.json({ ok, database, cloud_stopped: stopped }, { status: ok ? 200 : 503, headers: { "Cache-Control": "no-store" } });
}
