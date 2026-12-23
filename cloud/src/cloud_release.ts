// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The files of an `arakun-server` release a machine downloads at its first start
// (machine/update), kept in the COPIES bucket. GitHub limits requests without
// a token by address, and every machine's go out from the Worker's: a start
// that met the limit waited longer than an install may take. So each release
// comes from GitHub once. The machine checks the signature and the checksum
// whoever it got them from.

import { report } from "./telemetry";
import type { Env } from "./util";

/// Where they are in the bucket: `releases/<version>/<file>`. No machine's
/// label has this name.
export const RELEASES = "releases/";
const FILE = /^\/ArakunAI\/arakun\/releases\/download\/(v\d{1,4}\.\d{1,4}\.\d{1,4})\/(SHA256SUMS(?:\.minisig)?|arakun-server-v[\d.]+-linux-(?:x86_64|arm64)\.tar\.gz)$/;

/// The answer to a request on github.com for such a file, or null for any other.
export async function releaseFile(env: Env, ctx: Pick<ExecutionContext, "waitUntil">, request: Request): Promise<Response | null> {
  const url = new URL(request.url);
  const m = request.method === "GET" && env.COPIES ? FILE.exec(url.pathname) : null;
  if (!m) return null;
  const bucket = env.COPIES!;
  const key = `${RELEASES}${m[1]}/${m[2]}`;
  try {
    const kept = await bucket.get(key);
    if (kept) return new Response(kept.body, { headers: { "Content-Type": "application/octet-stream", "Content-Length": String(kept.size) } });
  } catch (e) {
    report("cloud release: could not read a kept file", e, { key });
  }
  const res = await fetch(`https://github.com${url.pathname}`);
  if (!res.ok || !res.body) return res;
  const [out, keep] = res.body.tee();
  // R2 refuses a body cut short: it knows the length GitHub gave.
  ctx.waitUntil(bucket.put(key, keep).catch((e) => report("cloud release: could not keep a file", e, { key })));
  return new Response(out, res);
}
