// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The ntfy server's container: started on the first request or by the cron,
// kept up while the cron renews its inactivity timeout, and handed every
// request on port 80. ntfy reads its users only at a start, so the cron
// restarts it when the secrets it started with have changed. Apart from the Durable Object so the tests can stand in
// for `ctx.container`.

/// The image's name under `[containers.images]` in wrangler.toml.
export const IMAGE = "ntfy";
/// Where ntfy listens (server.yml).
export const PORT = 80;
/// 1/16 vCPU, 256 MiB and 2 GB of disk: ntfy for a handful of people needs
/// a few dozen MiB.
export const INSTANCE = "lite";
/// Cloudflare stops the container this long after the object last ran. The
/// cron renews it every 5 minutes, so it only runs out when the cron stops.
export const BACKSTOP_MS = 20 * 60 * 1000;
/// How long a start may take before the request gives up.
export const START_TIMEOUT_MS = 30_000;
/// How often a start asks ntfy whether it is up.
const POLL_MS = 250;

/// The part of `ctx.container` the server uses.
export type Box = Pick<Container, "running" | "images" | "start" | "monitor" | "destroy" | "getTcpPort" | "setInactivityTimeout">;

/// What the Worker knows that ntfy needs. The three auth values are ntfy's own
/// comma-separated lists (README.md); unset, the server has no users and
/// refuses everything.
export interface NtfyEnv {
  NTFY_BASE_URL: string;
  NTFY_AUTH_USERS?: string;
  NTFY_AUTH_ACCESS?: string;
  NTFY_AUTH_TOKENS?: string;
}

/// The variables ntfy starts with: the base URL and whichever auth lists are set.
export function startEnv(env: NtfyEnv): Record<string, string> {
  const vars: Record<string, string> = { NTFY_BASE_URL: env.NTFY_BASE_URL };
  for (const key of ["NTFY_AUTH_USERS", "NTFY_AUTH_ACCESS", "NTFY_AUTH_TOKENS"] as const) {
    const v = env[key]?.trim();
    if (v) vars[key] = v;
  }
  return vars;
}

/// A digest of what ntfy starts with, to tell whether the secrets changed
/// since the running container started without keeping them in storage.
export async function fingerprint(vars: Record<string, string>): Promise<string> {
  const bytes = new TextEncoder().encode(JSON.stringify(Object.entries(vars).sort()));
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/// The part of the object's storage the server uses.
export type Store = Pick<DurableObjectStorage, "get" | "put">;
/// Where the running container's fingerprint is kept.
const STARTED_WITH = "started_with";

/// The request as ntfy should see it: plain HTTP, which is all a container
/// port takes, and all the object's own fetch takes once it has a container (ntfy builds its links from NTFY_BASE_URL), and the client's IP
/// in X-Forwarded-For, replacing whatever the client sent there, so nobody
/// picks their own rate limit.
export function forwarded(req: Request): Request {
  const headers = new Headers(req.headers);
  const ip = req.headers.get("CF-Connecting-IP");
  if (ip) headers.set("X-Forwarded-For", ip);
  else headers.delete("X-Forwarded-For");
  // The port refuses a request that says it came over HTTPS, by its URL or
  // by these headers.
  headers.delete("X-Forwarded-Proto");
  headers.delete("CF-Visitor");
  const url = new URL(req.url);
  url.protocol = "http:";
  // `duplex` is for Node's fetch in the tests; workerd ignores it.
  const init = { method: req.method, headers, body: req.body, redirect: "manual", duplex: "half" } as RequestInit;
  return new Request(url, init);
}

export class NoContainer extends Error {
  constructor(why: string) {
    super(`ntfy has no container: ${why}`);
  }
}

export class NtfyLife {
  /// A start in progress, so requests that come during it wait for the same one.
  private starting: Promise<void> | null = null;

  constructor(
    private readonly box: Box | undefined,
    private readonly env: NtfyEnv,
    private readonly store: Store,
    private readonly sleep: (ms: number) => Promise<void> = (ms) => new Promise((r) => setTimeout(r, ms)),
  ) {}

  /// Starts ntfy if it is not running, and waits until it answers.
  async up(): Promise<Fetcher> {
    const box = this.box;
    if (!box) throw new NoContainer("no ctx.container (wrangler dev without --enable-containers?)");
    if (!box.running || this.starting) {
      this.starting ??= this.start(box).finally(() => {
        this.starting = null;
      });
      await this.starting;
    }
    return box.getTcpPort(PORT);
  }

  /// The cron's: up, started again if the secrets changed, and the inactivity
  /// timeout pushed out again. Only here, not on requests: a restart drops
  /// every subscriber for a few seconds, and the cron comes within 5 minutes.
  async keepUp(): Promise<void> {
    const box = this.box;
    if (box?.running && !this.starting) {
      const want = await fingerprint(startEnv(this.env));
      if ((await this.store.get<string>(STARTED_WITH)) !== want) {
        console.log("ntfy: the auth secrets changed, restarting");
        await box.destroy("auth secrets changed");
      }
    }
    await this.up();
    await this.box?.setInactivityTimeout(BACKSTOP_MS);
  }

  /// Hands one request to ntfy, or 503 when it cannot run.
  async fetch(req: Request): Promise<Response> {
    let port: Fetcher;
    try {
      port = await this.up();
    } catch (e) {
      console.error("ntfy did not start:", e);
      return new Response("ntfy is not running. Try again in a minute.\n", { status: 503, headers: { "Retry-After": "60" } });
    }
    return port.fetch(forwarded(req));
  }

  private async start(box: Box): Promise<void> {
    const image = box.images[IMAGE];
    if (!image) throw new NoContainer(`no image "${IMAGE}" in wrangler.toml`);
    const vars = startEnv(this.env);
    box.start({ image, instance: INSTANCE, enableInternet: true, env: vars });
    box.monitor().catch((e) => console.error("ntfy container exited:", e));
    try {
      await this.healthy(box.getTcpPort(PORT));
      await box.setInactivityTimeout(BACKSTOP_MS);
      await this.store.put(STARTED_WITH, await fingerprint(vars));
    } catch (e) {
      // Half started is worse than stopped: the next request tries again.
      if (box.running) await box.destroy("start failed");
      throw e;
    }
  }

  /// Waits for ntfy's health check. The port refuses connections until ntfy
  /// listens, so each try may throw.
  private async healthy(port: Fetcher): Promise<void> {
    const deadline = Date.now() + START_TIMEOUT_MS;
    for (;;) {
      try {
        const res = await port.fetch("http://ntfy/v1/health");
        if (res.ok) return;
      } catch {
        // Not listening yet.
      }
      if (Date.now() >= deadline) throw new Error(`ntfy did not answer within ${START_TIMEOUT_MS} ms`);
      await this.sleep(POLL_MS);
    }
  }
}
