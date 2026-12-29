// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Arakun's artifact share server, a third Worker: it serves the artifacts
// people shared by link, at `artifacts.arakun.ai/<id>`. The cloud Worker
// writes each page into the R2 bucket (../src/artifact_shares.ts); this one
// only reads it, and passes reports about a page to the cloud Worker. It has no
// database, no session and no secret, on a host of its own: a shared page is
// script we did not write.
// `--mode prod` is the hosted Worker (`npm run deploy`); every other mode is
// the one for development and tests. Not `production`: Vite builds in that
// mode by default, and a plain build would then be the hosted Worker.
import { bindings, defineConfig, triggers } from "cf/config";

export default defineConfig(({ mode }) => {
  const prod = mode === "prod";
  return {
    worker: {
      name: prod ? "arakun-artifacts" : "arakun-artifacts-dev",
      compatibilityDate: "2026-11-01",
      entrypoint: "worker/index.ts",
      // The page is a single-page app: any path that is not a file gets
      // index.html. The Worker runs first for every request: it answers /api
      // and /raw itself and puts the page policy on each page.
      assets: { notFoundHandling: "single-page-application", runWorkerFirst: true },
      ...(prod && {
        workersDev: false,
        // The cloud Worker's route is `*.arakun.dev/*`, which also matches
        // artifacts.arakun.dev. The more specific pattern wins, so this one
        // takes the host, as admin.arakun.dev does. artifacts.arakun.ai serves
        // the same pages (docs/adr/0008).
        triggers: [
          triggers.fetch({ pattern: "artifacts.arakun.dev/*", zone: "arakun.dev" }),
          triggers.fetch({ pattern: "artifacts.arakun.ai/*", zone: "arakun.ai" }),
        ],
        // Logs and traces go to PostHog through the account's `posthog-logs`
        // and `posthog-traces` destinations, not kept in Cloudflare as well,
        // which would be billed. Traces for one request in ten.
        observability: {
          logs: { enabled: true, destinations: ["posthog-logs"], persist: false },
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
        // The same bucket the cloud Worker writes to.
        ARTIFACTS: bindings.r2({ name: prod ? "arakun-artifacts" : "arakun-artifacts-dev" }),
        // Where a report about a page goes (../src/artifact_reports.ts).
        CLOUD: bindings.worker({ worker: prod ? "arakun-cloud" : "arakun-cloud-dev" }),
        CLOUD_ORIGIN: bindings.text(prod ? "https://app.arakun.ai" : "http://localhost:8787"),
        ...(prod && {
          // Links name artifacts.arakun.ai (the cloud Worker's
          // ARTIFACTS_ORIGIN), so artifacts.arakun.dev sends each request
          // there, path and query kept.
          CANONICAL_HOST: bindings.text("artifacts.arakun.ai"),
          // Errors go to PostHog's error tracking (../src/telemetry.ts). The
          // project token is public.
          POSTHOG_TOKEN: bindings.text("phc_kXKrLfaWumKa3mfXcFVBCRpyKa6DZiUv7hCkQW2epLQZ"),
          POSTHOG_HOST: bindings.text("https://us.i.posthog.com"),
        }),
      },
    },
  };
});
