// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Cloudflare Access signs operators in before any request gets here. The
// Worker checks the Access token again on every /api request
// (worker/access.ts); the page itself holds no data.
import { guarded, nameService, requestFields } from "../../src/telemetry";
import { readOperator } from "./access";
import { page, proxy } from "./proxy";
import { error, json } from "./util";

nameService("arakun-admin");

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    return guarded("request failed", () => answer(request, env), requestFields(request));
  },
} satisfies ExportedHandler<Env>;

async function answer(request: Request, env: Env): Promise<Response> {
  const { pathname } = new URL(request.url);
  // Answered here for every method, never forwarded.
  if (pathname === "/api/me") {
    if (request.method !== "GET") return error(405, "method not allowed");
    const op = await readOperator(request, env, Math.floor(Date.now() / 1000));
    return op ? json({ email: op.email }) : error(401, "not signed in");
  }
  if (pathname.startsWith("/api/")) {
    const op = await readOperator(request, env, Math.floor(Date.now() / 1000));
    return op ? proxy(request, env, op) : error(401, "not signed in");
  }
  if (request.method !== "GET" && request.method !== "HEAD") return error(405, "method not allowed");
  return page(request, env);
}
