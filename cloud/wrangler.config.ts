// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// How cf builds and runs the Worker of cloudflare.config.ts, through Wrangler.
import { defineWranglerConfig } from "wrangler/experimental-config";

export default defineWranglerConfig({
  // The phone page: the Expo app's web export, built into mobile/dist and committed.
  assetsDirectory: "../mobile/dist",
  // `cf dev` runs without the cloud machine's container: it would need Docker
  // and an image build on every run. `ctx.container` is then unset: machines
  // can be made, and a wake answers 503.
  dev: { enableContainers: false },
});
