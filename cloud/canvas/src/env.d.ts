// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The bindings cloudflare.config.ts gives the Worker, in the shape the test runner's
// `env` is typed with.
declare namespace Cloudflare {
  interface Env {
    DB: D1Database;
    /// Images, fonts and snapshots, by content hash (assets.ts).
    ASSETS: R2Bucket;
    /// One Durable Object per canvas (canvas-do.ts).
    CANVAS: DurableObjectNamespace<import("./canvas-do").CanvasDO>;
    OPS_LIMITER?: RateLimit;
    ASSET_LIMITER?: RateLimit;
    DEPLOY_ENV: string;
    /// The cloud Worker's origin; empty in development (auth.ts).
    ACCOUNT_ORIGIN: string;
    /// The cloud Worker, in production.
    ACCOUNT?: Fetcher;
    /// `token:account,…` sessions for development and tests, never production.
    DEV_TOKENS?: string;
    /** Bearer for /_transfer (../../src/transfer.ts), set only during a move to another account. */
    TRANSFER_SECRET?: string;
    /// The PostHog project errors are reported to (../../src/telemetry.ts).
    /// Unset outside production: errors are only logged.
    POSTHOG_TOKEN?: string;
    POSTHOG_HOST?: string;
  }
  // The main module's exports, for `exports.default` in the tests.
  interface GlobalProps {
    mainModule: typeof import("./index");
    durableNamespaces: "CanvasDO";
  }
}

type Env = Cloudflare.Env;
