// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The bindings cloudflare.config.ts gives the Worker, in the shape the test runner's
// `env` is typed with.
declare namespace Cloudflare {
  interface Env {
    ASSETS: Fetcher;
    /// The pages of shared artifacts, by the ID in their link. The cloud
    /// Worker writes them; this Worker only reads.
    ARTIFACTS: R2Bucket;
    /// The cloud Worker, which keeps the reports, and the origin it is called at.
    CLOUD: Fetcher;
    CLOUD_ORIGIN: string;
    /// The host links name, such as `artifacts.arakun.ai`. Another host
    /// answers 301 to it. Unset: every host serves.
    CANONICAL_HOST?: string;
    /// The PostHog project errors are reported to (../../src/telemetry.ts).
    /// Unset outside production: errors are only logged.
    POSTHOG_TOKEN?: string;
    POSTHOG_HOST?: string;
  }
}

type Env = Cloudflare.Env;
