// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/// <reference types="vite/client" />
declare module "cloudflare:test" {
  interface ProvidedEnv extends Env {}
}
type D1Migration = import("cloudflare:test").D1Migration;
