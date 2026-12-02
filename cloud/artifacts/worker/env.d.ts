// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The bindings wrangler.toml gives the Worker, in the shape the test runner's
// `env` is typed with.
declare namespace Cloudflare {
  interface Env {
    ASSETS: Fetcher;
    /// The pages of shared artifacts, by the ID in their link. The cloud
    /// Worker writes them; this Worker only reads.
    ARTIFACTS: R2Bucket;
  }
}

type Env = Cloudflare.Env;
