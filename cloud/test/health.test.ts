// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// GET /healthz: the database and the stop switch, read on each call, and
// nothing more than whether they answer.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { STOP_ALL_KEY } from "../src/cloud_meter";
import { health } from "../src/health";
import { call } from "./helpers";

describe("GET /healthz", () => {
  it("says the database answers and cloud machines may run", async () => {
    const res = await call("GET", "/healthz");
    expect(res.status).toBe(200);
    expect(res.headers.get("Cache-Control")).toBe("no-store");
    expect(await res.json()).toEqual({ ok: true, database: true, cloud_stopped: false });
  });

  it("says when the operator stopped every cloud machine, without the reason", async () => {
    await env.CONFIG.put(STOP_ALL_KEY, "maintenance until 05:00 UTC");
    const res = await call("GET", "/healthz");
    expect(res.status).toBe(200);
    const text = await res.text();
    expect(JSON.parse(text)).toEqual({ ok: true, database: true, cloud_stopped: true });
    expect(text).not.toContain("maintenance");
  });

  it("answers 503 when the database fails, without the error", async () => {
    const broken = {
      ...env,
      DB: {
        prepare: () => {
          throw new Error("D1_ERROR: secret detail");
        },
      },
    } as unknown as typeof env;
    const res = await health(broken);
    expect(res.status).toBe(503);
    const text = await res.text();
    expect(JSON.parse(text)).toEqual({ ok: false, database: false, cloud_stopped: false });
    expect(text).not.toContain("secret");
  });

  it("answers 503 when the stop switch cannot be read", async () => {
    const broken = { ...env, CONFIG: { get: () => Promise.reject(new Error("KV down")) } } as unknown as typeof env;
    const res = await health(broken);
    expect(res.status).toBe(503);
    expect(await res.json()).toEqual({ ok: false, database: true, cloud_stopped: null });
  });
});
