// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Arakun's cloud, one Worker: the relay phones reach a computer through (one
// Durable Object per computer, the phone page served as static assets), and
// the teams API (sign-in with GitHub, per-user feature flags and the teams of
// PROTOCOL.md, with a D1 database, one Durable Object per channel and one per
// team and user for live events). A host `<label>.<BASE_DOMAIN>` is an old
// relay host and only tells old apps to update; every other host is the
// account host.
//
// `--mode prod` is the hosted Worker, which .github/workflows/cloud-deploy.yml
// deploys with each release through scripts/deploy.ts. Every other mode is
// the test Worker, for `cf dev`, the tests and test deploys. Their names
// differ so a test deploy cannot replace production's bindings. The phone
// page's folder and `cf dev`'s settings are in wrangler.config.ts.
//
// Secrets stay Worker secrets, set with `cf workers secrets update <name>
// --worker <Worker>`: ADMIN_SECRET, GITHUB_CLIENT_SECRET,
// CLOUD_REQUESTS_WEBHOOK, BETA_REQUESTS_WEBHOOK, STAFF_WEBHOOK, DISCORD_APP_ID,
// DISCORD_BOT_TOKEN, DISCORD_CLIENT_SECRET, DISCORD_PUBLIC_KEY, PUSHOVER_TOKEN, PUSHOVER_USER, APNS_KEY, APNS_KEY_ID, FCM_SERVICE_ACCOUNT,
// ASC_KEY, ASC_KEY_ID, ASC_ISSUER_ID, ASC_BETA_GROUP, LINEAR_API_KEY,
// CF_ANALYTICS_TOKEN and GITHUB_APP_PRIVATE_KEY (src/env.d.ts). None is
// declared here: a declared secret that is not set fails the deploy, and
// `cf deploy` keeps the ones that are set.
import { bindings, defineConfig, defineContainer, exports, triggers } from "cf/config";
import { machineImage } from "./scripts/deploy_image.ts";

/// What scripts/deploy.ts hands the Worker for each deploy, from the
/// release it deploys (README.md, "Cloud machines"). Unset outside a deploy.
const DEPLOY_VARS = ["CLOUD_SERVER_VERSION", "CLOUD_CLAUDE_ACP", "CLOUD_CODEX_ACP"] as const;

export default defineConfig(({ mode }) => {
  const prod = mode === "prod";
  const name = prod ? "arakun-cloud" : "arakun-cloud-dev";
  /// Rate limits with the same namespace in one account share their counters,
  /// so every namespace is used once: the test Worker has 1003, 1004, 1005,
  /// 1007, 1009, 1011, 1013, 1015, 1017, 1021, 1023 and 1025, production 1001,
  /// 1002, 1006, 1008, 1010, 1012, 1014, 1016, 1018, 1022, 1024 and 1026. 1019
  /// and 1020 were the admin panel's, which now has none: they are free.
  const rateLimit = (test: string, production: string, limit: number, period: 10 | 60) =>
    bindings.rateLimit({ namespace: prod ? production : test, simple: { limit, period } });

  // The container behind CloudMachine. Under the `durable-object` policy the
  // object picks the image and the size at each start, and can snapshot the
  // disk. A snapshot restores only on the image it was taken from, so a deploy
  // never builds the image from the Dockerfile: scripts/deploy.ts pins the
  // image of machine/'s content by digest, pushed only when that content is
  // new, and the prod mode refuses to build without it. The Dockerfile is for
  // `cf dev` with containers on.
  const machine = defineContainer({
    name: prod ? "arakun-cloud-machine" : "arakun-cloud-dev-machine",
    schedulingPolicy: "durable-object",
    // src/cloud_machine.ts starts the image by this name.
    images: { server: machineImage(prod, process.env.CLOUD_MACHINE_IMAGE) },
  });

  // The tests run without it, as `cf dev` does (wrangler.config.ts): the
  // test runner would build the image with Docker before every run, and has
  // no switch to skip it. Vitest evaluates this file in the `test` mode.
  const container = mode === "test" ? undefined : machine;

  const deployVars = Object.fromEntries(
    DEPLOY_VARS.flatMap((key) => {
      const value = process.env[key];
      return value ? [[key, bindings.text(value)]] : [];
    }),
  );

  return {
    containers: container ? [container] : [],
    worker: {
      name,
      entrypoint: "src/index.ts",
      // On or after 2026-04-07, so the runtime answers a WebSocket client's
      // close by itself (src/channel.ts relies on it).
      compatibilityDate: "2026-11-01",
      // @cloudflare/sandbox reads Linux error names from node:os. And a fetch
      // to a host of our own zones goes through its front door, as anyone's
      // does, not straight to its origin past Access: a cloud machine picks the
      // host (src/cloud_egress.ts).
      compatibilityFlags: ["nodejs_compat", "global_fetch_strictly_public"],
      // The phone page, as built into mobile/dist (`npm run build:web` in mobile/
      // writes it, and it is committed): the Worker runs first and hands the
      // rest to the assets.
      assets: { runWorkerFirst: true },
      triggers: [
        ...(prod
          ? [
              // The wildcard route covers the account host app.arakun.dev and
              // the old label hosts, which tell old apps to update. On
              // arakun.ai the route is one host: the zone's apex, www and
              // workspace hosts belong to other Workers.
              triggers.fetch({ pattern: "*.arakun.dev/*", zone: "arakun.dev" }),
              triggers.fetch({ pattern: "app.arakun.ai/*", zone: "arakun.ai" }),
              // Previews of cloud machines (src/cloud_preview.ts).
              triggers.fetch({ pattern: "*.preview.arakun.ai/*", zone: "arakun.ai" }),
            ]
          : []),
        // Once a day, the Worker refreshes the Linear tokens of quiet
        // workspaces (src/linear_keep.ts), sends the cloud summary and tells
        // owners of sleeping cloud machines before their disks go
        // (src/cloud_disk.ts, which counts on one run a day); every 15 minutes
        // it checks the cloud alerts (src/alerts.ts). In production, also
        // every five minutes: the account's Workers metrics go to PostHog
        // (src/cf_metrics.ts), only there so they are not sent twice.
        // src/index.ts tells them apart by their text.
        triggers.scheduled({ schedule: "17 4 * * *" }),
        ...(prod ? [triggers.scheduled({ schedule: "*/5 * * * *" })] : []),
        triggers.scheduled({ schedule: "*/15 * * * *" }),
      ],
      ...(prod && {
        workersDev: false,
        observability: {
          // Logs go to PostHog Logs through the account's `posthog-logs`
          // destination (Observability > Destinations in the dashboard, OTLP
          // to https://us.i.posthog.com/i/v1/logs). Not kept in Cloudflare as
          // well, which would be billed.
          logs: { enabled: true, destinations: ["posthog-logs"], persist: false },
          // Traces go to PostHog too: Cloudflare's own spans for each request
          // and what it calls (D1, KV, R2, Durable Objects, fetches), through
          // the account's `posthog-traces` destination. One request in ten:
          // every message through a relay socket is an invocation, and a
          // tenth of them still shows where the time goes.
          traces: {
            enabled: true,
            destinations: ["posthog-traces"],
            headSamplingRate: 0.1,
            persist: false,
          },
        },
      }),
      env: {
        ASSETS: bindings.assets(),
        // The GitHub OAuth App "Arakun" (ArakunAI). The desktop app runs the
        // device flow with this public ID and no secret; the Worker asks
        // GitHub whether that app issued a token with GITHUB_CLIENT_SECRET.
        GITHUB_CLIENT_ID: bindings.text("Ov23lipgmMeATCa5aTr3"),
        // The old relay hosts are `<label>.<BASE_DOMAIN>`.
        BASE_DOMAIN: bindings.text("arakun.dev"),
        // Who Apple delivers the iOS app's notices for (src/push.ts). The key
        // itself is the APNS_KEY and APNS_KEY_ID secrets.
        APNS_TEAM_ID: bindings.text("V9JGU28UV7"),
        APNS_TOPIC: bindings.text("com.arakun.ios"),
        // Where sign-in codes come from (src/email_auth.ts).
        EMAIL_FROM: bindings.text("sign-in@arakun.ai"),
        // Where the artifacts Worker serves shared artifacts: a link is
        // `<ARTIFACTS_ORIGIN>/<id>`. `npm run dev` in cloud/artifacts listens
        // on the test Worker's.
        ARTIFACTS_ORIGIN: bindings.text(prod ? "https://artifacts.arakun.ai" : "http://localhost:8789"),
        ...(prod && {
          // Workers metrics in PostHog (src/cf_metrics.ts); the Cloudflare
          // token is the CF_ANALYTICS_TOKEN secret. Errors go to the same
          // project (src/telemetry.ts). The PostHog project token is public.
          CF_ACCOUNT_ID: bindings.text("ccb9d669cdd3197f708762cd21c4acfa"),
          POSTHOG_TOKEN: bindings.text("phc_kXKrLfaWumKa3mfXcFVBCRpyKa6DZiUv7hCkQW2epLQZ"),
          POSTHOG_HOST: bindings.text("https://us.i.posthog.com"),
          // The routes take every host under arakun.dev and app.arakun.ai;
          // only these are the account's. The first is canonical:
          // app.arakun.dev sends its page and web sign-in there and keeps its
          // API (src/index.ts, docs/adr/0008). The GitHub OAuth App's callback
          // is https://app.arakun.ai/auth/github/callback.
          ACCOUNT_HOSTS: bindings.text("app.arakun.ai,app.arakun.dev"),
          PREVIEW_HOST: bindings.text("preview.arakun.ai"),
          // Each location keeps a session check for 10 seconds (src/auth.ts),
          // so most requests skip D1. A sign-out shows at once where it was
          // made; a block, a flag change or a sign-out from another location
          // shows within these seconds.
          SESSION_CACHE_SECONDS: bindings.text("10"),
          // The Arakun team in Linear, where feedback becomes customer
          // requests (src/feedback.ts), with the LINEAR_API_KEY secret.
          LINEAR_TEAM_ID: bindings.text("8b4b9034-fa97-447d-b9db-04ee52b0f360"),
          // The Arakun Cloud GitHub App, which gives cloud machines access to
          // the repositories it is installed on (src/cloud_github.ts;
          // README.md, "Cloud machines"), with the GITHUB_APP_PRIVATE_KEY
          // secret. The test Worker has none: its machines get no GitHub
          // token.
          GITHUB_APP_ID: bindings.text("5915702"),
          GITHUB_APP_SLUG: bindings.text("arakun-cloud"),
          // The cloud alerts go through Pushover (src/alerts.ts), with the
          // PUSHOVER_TOKEN and PUSHOVER_USER secrets; without them, no alerts
          // are sent. The link in an alert opens the admin panel, behind
          // Cloudflare Access: the alerts carry totals only, and the detail
          // needs a sign-in.
          ADMIN_URL: bindings.text("https://admin.arakun.ai"),
        }),
        ...deployVars,
        // Users, sessions, flags, devices, teams, invites, envelopes and
        // channels. The test Worker has a database of its own, so a test
        // deploy and its admin secret never reach production's data. The
        // tables are in migrations/, applied with
        // `cf d1 migrations apply <id> --dir migrations`.
        DB: prod
          ? bindings.d1({ name: "prod-arakun-cloud", id: "19563a7c-3f3c-4798-b358-7bb2efa77c2a" })
          : bindings.d1({ name: "arakun-cloud-dev", id: "92565c5a-7896-4228-8c59-b6e4e402903a" }),
        // Global switches and per-plan limits of the relay.
        CONFIG: bindings.kv({
          id: prod ? "6ccbf77e5299432d9248785d0767660d" : "e3c1c4cea734499e955dc91f5d40b5de",
        }),
        // The pages of shared artifacts. This Worker writes them; the
        // artifacts Worker (cloud/artifacts) reads the same bucket and serves
        // them.
        ARTIFACTS: bindings.r2({ name: prod ? "arakun-artifacts" : "arakun-artifacts-dev" }),
        // The copies of the cloud machines' files (src/cloud_copy.ts).
        COPIES: bindings.r2({ name: prod ? "arakun-cloud-copies" : "arakun-cloud-copies-dev" }),
        // Email Sending, for the sign-in codes. The domain is onboarded once
        // per Cloudflare account. The binding may only send from EMAIL_FROM.
        EMAIL: bindings.sendEmail({ allowedSenderAddresses: ["sign-in@arakun.ai"] }),
        // One SQLite-backed object per channel: its messages, their seq and
        // the live sockets.
        CHANNEL: bindings.durableObject({ worker: name, exportName: "Channel" }),
        // One SQLite-backed object per team (`team:<id>`) and per user
        // (`user:<id>`): live events for clients, and each team's channel
        // heads (src/events.ts).
        EVENTS: bindings.durableObject({ worker: name, exportName: "Events" }),
        // One SQLite-backed object per computer, named by its label: the relay.
        RELAY: bindings.durableObject({ worker: name, exportName: "Relay" }),
        // One SQLite-backed object per cloud machine, named by its label: the
        // container that runs `arakun-server` for an account with the `cloud`
        // flag (src/cloud_machine.ts).
        CLOUD_MACHINE: bindings.durableObject({ worker: name, exportName: "CloudMachine" }),
        // Sign-in calls GitHub and writes to D1, so each client IP gets a few
        // a minute.
        SIGN_IN_LIMIT: rateLimit("1003", "1001", 10, 60),
        // Sign-in codes mailed for each client IP (src/email_auth.ts). Each
        // is a mail sent, and a person needs one, or two when the first is
        // slow to come.
        EMAIL_CODE_LIMIT: rateLimit("1021", "1022", 3, 60),
        // Messages each device may send on channel sockets: 60 every 10
        // seconds.
        SEND_LIMIT: rateLimit("1004", "1002", 60, 10),
        // Each invite asks GitHub who has the login, which counts against the
        // OAuth App's hourly limit that sign-in needs too: 30 a minute per
        // inviting user.
        INVITE_LIMIT: rateLimit("1005", "1006", 30, 60),
        // Every Teams request one session makes (src/teams.ts), sockets
        // opened included. The app reads each team every 20 seconds and each
        // channel's newest message every minute, so 600 a minute leaves room
        // for 50 teams and none for a script.
        TEAMS_LIMIT: rateLimit("1023", "1024", 600, 60),
        // Each request for cloud access, Teams or artifact sharing asks GitHub
        // about the account: 5 a minute per user and kind is room for retries
        // and none for a script.
        CLOUD_ACCESS_LIMIT: rateLimit("1007", "1008", 5, 60),
        // Each beta sign-up asks GitHub about the account, like a cloud access
        // request.
        BETA_LIMIT: rateLimit("1011", "1012", 5, 60),
        // Notices pushed to one native app's token: a busy computer sends a
        // few a minute; 30 leaves room for several computers and none for a
        // flood.
        PUSH_LIMIT: rateLimit("1013", "1014", 30, 60),
        // Feedback from the app, which needs no sign-in, so per client IP: a
        // person sends one now and then; 5 a minute leaves room for that and
        // none for a script. Widget reports, install counts and artifact
        // reports use it too, under keys of their own (widgets.ts,
        // artifact_reports.ts).
        FEEDBACK_LIMIT: rateLimit("1015", "1016", 5, 60),
        // The /linear calls one user makes: some ask Linear, so 30 a minute.
        LINEAR_LIMIT: rateLimit("1017", "1018", 30, 60),
        // Artifacts each account shares by link (src/artifact_shares.ts).
        // Each is a page of up to 10 MB written to R2: 10 a minute is more
        // than a person shares.
        ARTIFACT_SHARE_LIMIT: rateLimit("1025", "1026", 10, 60),
        // Cloud machines each account makes or wakes from its apps
        // (src/cloud_machines.ts). Each is a container's start: 10 a minute is
        // more than a person with three of them asks for, and none for a
        // script.
        CLOUD_MACHINE_LIMIT: rateLimit("1009", "1010", 10, 60),
      },
      // Every class with a live namespace, in place of Wrangler's migrations
      // history (v1 Relay, v2 Channel, v3 CloudMachine, v4 Events, all made
      // with SQLite storage). A class that goes later gets a tombstone here.
      exports: {
        Relay: exports.durableObject({ storage: "sqlite" }),
        Channel: exports.durableObject({ storage: "sqlite" }),
        CloudMachine: exports.durableObject({ storage: "sqlite", container }),
        Events: exports.durableObject({ storage: "sqlite" }),
      },
    },
  };
});
