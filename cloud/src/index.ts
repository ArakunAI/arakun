// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// One Worker for Arakun's cloud. A host `<label>.<BASE_DOMAIN>` is an old
// relay host: an old app or page is told to update there. The account host
// has the rest: sign-in, the account's machines and their sockets, the
// operator's /admin, the teams API and the phone page. With ACCOUNT_HOST set
// (production), that is the one host; any other answers 404, so the session
// cookie and the page live on one name only. Unset (a Worker of one's own on
// workers.dev, the tests), every other host is the account host.
//
// The cron triggers of wrangler.toml run `scheduled`: once a day, it keeps
// the Linear installs of quiet workspaces working and posts the summary of
// cloud time; every 15 minutes, it watches cloud time against the
// operator's alerts (cloud_watch.ts).

import { summary, watch, WATCH_CRON } from "./cloud_watch";
import { keepWorkspaces } from "./linear_keep";
import { labelFrom, oldHost } from "./relay/router";
import { teamsFetch } from "./teams-router";
import { transferFetch, type TransferConfig } from "./transfer";
import { error, type Env } from "./util";

export { Channel } from "./channel";
export { GitHubGit } from "./cloud_github";
export { CloudMachine } from "./cloud_machine";
export { Events } from "./events";
export { Relay } from "./relay/relay";

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const url = new URL(request.url);
    // Before the host checks: during a move to another Cloudflare account the
    // new Worker is reached on workers.dev, not on ACCOUNT_HOST.
    const transfer = await transferFetch(request, url, transferConfig(env));
    if (transfer) return transfer;
    if (labelFrom(url.hostname, env)) return oldHost(request, env, url.pathname);
    if (env.ACCOUNT_HOST && url.hostname !== env.ACCOUNT_HOST.toLowerCase()) return error(404, "not found");
    return teamsFetch(request, env, ctx);
  },
  async scheduled(controller: ScheduledController, env: Env, ctx: ExecutionContext): Promise<void> {
    if (controller.cron === WATCH_CRON) {
      ctx.waitUntil(watch(env, controller.scheduledTime));
      return;
    }
    ctx.waitUntil(keepWorkspaces(env));
    ctx.waitUntil(summary(env, controller.scheduledTime));
  },
} satisfies ExportedHandler<Env>;

/// What /_transfer copies (transfer.ts): every Durable Object that can hold
/// data, named as the code names them, and the shared artifacts.
function transferConfig(env: Env): TransferConfig {
  const names = async (query: string) => (await env.DB.prepare(query).raw<[string]>()).map((r) => r[0]);
  return {
    secret: env.TRANSFER_SECRET,
    objects: {
      RELAY: { ns: env.RELAY, names: () => names("SELECT label FROM machines ORDER BY label") },
      CHANNEL: { ns: env.CHANNEL, names: () => names("SELECT team_id || '/' || channel_id FROM channels ORDER BY 1") },
      EVENTS: {
        ns: env.EVENTS,
        names: () => names("SELECT 'team:' || team_id FROM teams UNION ALL SELECT 'user:' || id FROM accounts ORDER BY 1"),
      },
      ...(env.CLOUD_MACHINE ? { CLOUD_MACHINE: { ns: env.CLOUD_MACHINE, names: () => names("SELECT label FROM cloud_machines ORDER BY label") } } : {}),
    },
    buckets: env.ARTIFACTS ? { ARTIFACTS: env.ARTIFACTS } : {},
  };
}
