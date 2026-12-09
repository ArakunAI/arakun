// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The canvas backend, a Worker of its own: the design canvases the Canvas tab and
// `arakun canvas` read and edit (see README.md). One Durable Object per canvas holds
// its contents, D1 the index and the permissions, R2 the assets and snapshots.
// Without `--mode` it is the Worker for `cf dev` and the tests; `--mode production`
// is the hosted one. D1 migrations are in migrations/, applied with
// `cf d1 migrations apply <database id> --dir migrations`.
import { bindings, defineConfig, exports, triggers } from "cf/config";

export default defineConfig((ctx) => {
  const production = ctx.mode === "production";
  return {
    worker: {
      name: production ? "arakun-canvas" : "arakun-canvas-dev",
      compatibilityDate: "2026-11-23",
      compatibilityFlags: ["nodejs_compat"],
      entrypoint: "src/index.ts",
      // Logs also go to PostHog Logs through the account's `posthog-logs`
      // destination (see the cloud Worker's config in ..). Workers Logs was on here
      // before, so Cloudflare keeps its copy too. Traces go to PostHog as well:
      // Cloudflare's own spans for each request and what it calls, one request
      // in ten.
      observability: production
        ? {
            logs: { enabled: true, destinations: ["posthog-logs"] },
            traces: {
              enabled: true,
              destinations: ["posthog-traces"],
              headSamplingRate: 0.1,
              persist: false,
            },
          }
        : { enabled: true },
      ...(production && {
        workersDev: false,
        domains: ["canvas.arakun.dev", "canvas.arakun.ai"],
        triggers: [triggers.fetch({ pattern: "canvas.arakun.dev/*", zone: "arakun.dev" })],
      }),
      env: {
        DEPLOY_ENV: bindings.text(production ? "production" : "development"),
        // Empty in development: sessions come from DEV_TOKENS (`.dev.vars`, not
        // committed). In production, the origin of the cloud Worker, which
        // answers GET /me for a session.
        ACCOUNT_ORIGIN: bindings.text(production ? "https://app.arakun.ai" : ""),
        ...(production && {
          // Errors go to PostHog's error tracking (../src/telemetry.ts). The
          // project token is public.
          POSTHOG_TOKEN: bindings.text("phc_kXKrLfaWumKa3mfXcFVBCRpyKa6DZiUv7hCkQW2epLQZ"),
          POSTHOG_HOST: bindings.text("https://us.i.posthog.com"),
          // On the same zone a Worker cannot fetch another Worker's route over
          // the internet, so the session check reaches the cloud Worker through
          // a service binding.
          ACCOUNT: bindings.worker({ worker: "arakun-cloud" }),
        }),
        // Rate limits with the same namespace in one account share their
        // counters, so every one is new (the cloud Worker's are in its
        // config in ..).
        OPS_LIMITER: bindings.rateLimit({
          namespace: production ? "2001" : "2003",
          simple: { limit: 600, period: 60 },
        }),
        ASSET_LIMITER: bindings.rateLimit({
          namespace: production ? "2002" : "2004",
          simple: { limit: 300, period: 60 },
        }),
        ASSETS: bindings.r2({
          name: production ? "arakun-canvas-assets" : "arakun-canvas-assets-dev",
        }),
        DB: production
          ? bindings.d1({ name: "arakun-canvas-db", id: "3e93f7c0-219b-412b-85c5-e9c4f53f5bd5" })
          : // Only ever local: no database has this ID.
            bindings.d1({
              name: "arakun-canvas-db-dev",
              id: "00000000-0000-4000-8000-000000000000",
            }),
        CANVAS: bindings.durableObject({
          worker: production ? "arakun-canvas" : "arakun-canvas-dev",
          exportName: "CanvasDO",
        }),
      },
      // In place of Wrangler's migrations history, whose one tag made CanvasDO
      // with SQLite storage.
      exports: {
        CanvasDO: exports.durableObject({ storage: "sqlite" }),
      },
    },
  };
});
