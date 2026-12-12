// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { exports } from "cloudflare:workers";
import type { Frame } from "../src/model";

export const ORIGIN = "https://canvas.test";

export function api(path: string, init: RequestInit & { token?: string | null } = {}) {
  const { token = "owner-token", ...rest } = init;
  const headers = new Headers(rest.headers);
  if (token) headers.set("authorization", `Bearer ${token}`);
  if (typeof rest.body === "string" && !headers.has("content-type"))
    headers.set("content-type", "application/json");
  return exports.default.fetch(new Request(new URL(path, ORIGIN), { ...rest, headers }));
}

export async function apiJson<T = any>(path: string, init: Parameters<typeof api>[1] = {}) {
  const res = await api(path, init);
  return { status: res.status, body: (await res.json()) as T };
}

export async function newCanvas(name = "Test", token = "owner-token") {
  const r = await apiJson<{ id: string; pages: { id: string }[]; seq: number }>("/canvases", {
    method: "POST",
    body: JSON.stringify({ name }),
    token,
  });
  if (r.status !== 201) throw new Error(`create canvas: ${r.status} ${JSON.stringify(r.body)}`);
  return r.body;
}

export function ops(
  canvas: string,
  list: unknown[],
  extra: Record<string, unknown> = {},
  token = "owner-token",
) {
  return apiJson(`/canvases/${canvas}/ops`, {
    method: "POST",
    body: JSON.stringify({ ops: list, ...extra }),
    token,
  });
}

export async function frame(id: string, canvas?: string): Promise<Frame & { canvas: string }> {
  const r = await apiJson(`/frames/${id}${canvas ? `?canvas=${canvas}` : ""}`);
  if (r.status !== 200) throw new Error(`frame ${id}: ${r.status} ${JSON.stringify(r.body)}`);
  return r.body;
}
