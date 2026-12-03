// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// A private ntfy server (https://ntfy.sh) for Arakun's staff: push
// notifications to the ntfy apps, from anything that can make an HTTP request.
// One Durable Object runs the one container (src/life.ts); every request goes
// to it, and a cron keeps it up so subscribers stay connected.

import { DurableObject } from "cloudflare:workers";
import { BACKSTOP_MS, NtfyLife, forwarded, type NtfyEnv } from "./life";

export interface Env extends NtfyEnv {
  NTFY: DurableObjectNamespace<NtfyServer>;
}

/// The one object's name: there is one server.
const SERVER = "server";

export class NtfyServer extends DurableObject<Env> {
  private readonly life: NtfyLife;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.life = new NtfyLife(ctx.container, env, ctx.storage);
    // The timeout does not outlive the object: after a deploy it restarts
    // without one, and the container would stop shortly after.
    const c = ctx.container;
    if (c?.running) void ctx.blockConcurrencyWhile(() => c.setInactivityTimeout(BACKSTOP_MS));
  }

  override fetch(req: Request): Promise<Response> {
    return this.life.fetch(req);
  }

  keepUp(): Promise<void> {
    return this.life.keepUp();
  }
}

export default {
  fetch(req, env) {
    // Rewritten here already: the stub refuses an https URL.
    return env.NTFY.getByName(SERVER).fetch(forwarded(req));
  },

  async scheduled(_event, env) {
    await env.NTFY.getByName(SERVER).keepUp();
  },
} satisfies ExportedHandler<Env>;
