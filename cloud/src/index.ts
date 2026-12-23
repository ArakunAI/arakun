// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// One Worker for Arakun's cloud. A host `<label>.<BASE_DOMAIN>` is an old
// relay host: an old app or page is told to update there. The account host
// has the rest: sign-in, the account's machines and their sockets, the
// operator's /admin, the teams API and the phone page. With ACCOUNT_HOSTS set
// (production), only the hosts it lists are; any other answers 404, so the
// session cookie and the page live on those names only. The first is
// canonical: on the others, the page and the start of a web sign-in answer
// 301 to it, while the API, the sockets and every POST keep answering there
// for the apps that still use that name. Production lists app.arakun.ai, then
// app.arakun.dev (docs/adr/0008).
// Unset (a Worker of one's own on workers.dev, the tests), every other host
// is the account host. `<port>-<label>.<PREVIEW_HOST>` is a web server in a
// cloud machine (cloud_preview.ts).
//
// The cron triggers of cloudflare.config.ts run `scheduled`: once a day, it keeps
// the Linear installs of quiet workspaces working, sends the cloud summary
// (alerts.ts), reminds the operators of what waits (discord_alerts.ts) and
// tells the owners of sleeping cloud machines before
// Cloudflare removes their disks; every five minutes (in production), it sends
// the account's Workers metrics to PostHog; every 15 minutes, it checks the
// cloud alerts.

import { checkCloud, dailyCloud } from "./alerts";
import { sendWorkerMetrics } from "./cf_metrics";
import { DAILY, METRICS_CRON } from "./crons";
import { remind } from "./discord_alerts";
import { sweepCopies } from "./cloud_copy";
import { sweepHosts } from "./cloud_egress";
import { checkDisks } from "./cloud_disk";
import { previewFetch, previewOf } from "./cloud_preview";
import { keepWorkspaces } from "./linear_keep";
import { labelFrom, oldHost } from "./relay/router";
import { guarded, requestFields } from "./telemetry";
import { retryingEnv } from "./d1_retry";
import { isPage, teamsFetch } from "./teams-router";
import { transferFetch, type TransferConfig } from "./transfer";
import { accountHosts, error, type Env } from "./util";

export { Channel } from "./channel";
export { CloudEgress } from "./cloud_egress";
export { GitHubGit } from "./cloud_github";
export { CloudMachine } from "./cloud_machine";
export { DirectoryBackupGateway } from "@cloudflare/sandbox";
export { Events } from "./events";
export { Relay } from "./relay/relay";

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    return guarded("request failed", () => answer(request, retryingEnv(env), ctx), requestFields(request));
  },
  async scheduled(controller: ScheduledController, given: Env, ctx: ExecutionContext): Promise<void> {
    const env = retryingEnv(given);
    // Each job is reported by itself: a job that fails stops none of the others.
    const job = (what: string, run: () => Promise<void>) => ctx.waitUntil(guarded(what, run));
    if (controller.cron === METRICS_CRON) {
      job("sending the Workers metrics failed", () => sendWorkerMetrics(env, controller.scheduledTime));
    } else if (controller.cron === DAILY) {
      job("keeping the Linear installs failed", () => keepWorkspaces(env));
      job("the daily cloud summary failed", () => dailyCloud(env, controller.scheduledTime));
      job("the daily reminder failed", () => remind(env, controller.scheduledTime));
      job("the cloud disk check failed", () => checkDisks(env));
      job("removing old cloud copies failed", () => sweepCopies(env));
      job("removing old cloud hosts failed", () => sweepHosts(env));
    } else {
      job("the cloud alerts check failed", () => checkCloud(env, controller.scheduledTime));
    }
  },
} satisfies ExportedHandler<Env>;

async function answer(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const url = new URL(request.url);
  // Before the host checks: during a move to another Cloudflare account the
  // new Worker is reached on workers.dev, not on an account host.
  const transfer = await transferFetch(request, url, transferConfig(env));
  if (transfer) return transfer;
  if (labelFrom(url.hostname, env)) return oldHost(request, env, url.pathname);
  const preview = previewOf(url.hostname, env);
  if (preview) return previewFetch(request, env, preview);
  const hosts = accountHosts(env);
  if (hosts.length > 0 && !hosts.includes(url.hostname)) return error(404, "not found");
  if (hosts.length > 0 && url.hostname !== hosts[0] && movesToCanonical(request, url)) {
    return Response.redirect(`${url.protocol}//${hosts[0]}${url.pathname}${url.search}`, 301);
  }
  return teamsFetch(request, env, ctx);
}

/// What a former account host sends on to the canonical one. The page, so a
/// bookmark lands on the new name. The start of a web sign-in, because the
/// OAuth App has one callback URL and it names the canonical host.
function movesToCanonical(request: Request, url: URL): boolean {
  return isPage(request) || (request.method === "GET" && url.pathname === "/auth/github/start");
}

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
