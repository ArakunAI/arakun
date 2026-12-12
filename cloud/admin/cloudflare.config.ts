// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Arakun's operator panel, a second Worker behind Cloudflare Access: it checks
// the operator's Access token, forwards /api/* to the cloud Worker over the
// CLOUD service binding, and serves the React page that vite builds.
// `--mode prod` is the hosted Worker (`npm run deploy`); every other mode is
// the one for development and tests. Not `production`: Vite builds in that
// mode by default, and a plain build would then be the hosted Worker.
import { bindings, defineConfig, triggers } from "cf/config";

export default defineConfig(({ mode }) => {
  const prod = mode === "prod";
  return {
    worker: {
      name: prod ? "arakun-admin" : "arakun-admin-dev",
      compatibilityDate: "2026-11-01",
      entrypoint: "worker/index.ts",
      // The page is a single-page app: any path that is not a file gets
      // index.html. The Worker runs first for every request: it puts the page
      // policy on each page, and a path list would let the assets answer
      // without it. The Worker asks env.ASSETS, which still falls back to
      // index.html.
      assets: { notFoundHandling: "single-page-application", runWorkerFirst: true },
      ...(prod && {
        workersDev: false,
        // The cloud Worker's route is `*.arakun.dev/*`, which also matches
        // admin.arakun.dev. The more specific pattern wins, so this one takes
        // the host:
        // https://developers.cloudflare.com/workers/configuration/routing/routes/
        // ("When more than one route pattern could match a request URL, the
        // most specific route pattern wins.") admin.arakun.ai is the same
        // panel (docs/adr/0008).
        triggers: [
          triggers.fetch({ pattern: "admin.arakun.dev/*", zone: "arakun.dev" }),
          triggers.fetch({ pattern: "admin.arakun.ai/*", zone: "arakun.ai" }),
        ],
        // Logs and traces go to PostHog through the account's `posthog-logs`
        // and `posthog-traces` destinations, not kept in Cloudflare as well,
        // which would be billed. Traces for every request: only operators come
        // here.
        observability: {
          logs: { enabled: true, destinations: ["posthog-logs"], persist: false },
          traces: {
            enabled: true,
            destinations: ["posthog-traces"],
            headSamplingRate: 1,
            persist: false,
          },
        },
      }),
      env: {
        ASSETS: bindings.assets(),
        // The cloud Worker keeps the database and the /admin/* routes. The
        // browser never reaches it: this Worker adds the bearer secret,
        // ADMIN_SECRET, a Worker secret.
        CLOUD: bindings.worker({ worker: prod ? "arakun-cloud" : "arakun-cloud-dev" }),
        CLOUD_ORIGIN: bindings.text(prod ? "https://app.arakun.ai" : "http://localhost:8787"),
        // Access is not set up for the development Worker, so it has no
        // ACCESS_TEAM_DOMAIN or ACCESS_AUD: nobody gets in, except
        // DEV_OPERATOR_EMAIL from .dev.vars on localhost (worker/access.ts).
        // cf passes a .dev.vars value only when it is declared here. The
        // hosted Worker declares none: a declared secret that is not set fails
        // the deploy, and set secrets are kept without it.
        ...(!prod && {
          ADMIN_SECRET: bindings.secret(),
          DEV_OPERATOR_EMAIL: bindings.secret(),
        }),
        ...(prod && {
          // The Cloudflare Access application in front of admin.arakun.dev and
          // admin.arakun.ai: the team domain and the application's Audience
          // (AUD) tag, from Zero Trust, Access, Applications, the
          // application's Overview. Neither is a secret. The Worker checks
          // every request's Access token against both, so a host the
          // application does not cover yet lets nobody in. cloud-deploy.yml
          // skips this Worker while ACCESS_AUD is PLACEHOLDER, which a copy
          // without Access of its own keeps.
          ACCESS_TEAM_DOMAIN: bindings.text("arakun.cloudflareaccess.com"),
          ACCESS_AUD: bindings.text(
            "3bfc0774c27fc89343eb11e992df3ed62a82ca999fc9dda7a92c8624e8f38396",
          ),
          // Errors go to PostHog's error tracking (../src/telemetry.ts). The
          // project token is public.
          POSTHOG_TOKEN: bindings.text("phc_kXKrLfaWumKa3mfXcFVBCRpyKa6DZiUv7hCkQW2epLQZ"),
          POSTHOG_HOST: bindings.text("https://us.i.posthog.com"),
        }),
      },
    },
  };
});
