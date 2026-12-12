// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * Assets (images, fonts) in R2, content-addressed: the key is the SHA-256 of the bytes, so the
 * same file uploaded twice is stored once. Uploading is one request (POST /assets with the
 * bytes and their content type) that answers the URL to put in a frame.
 *
 * Reads are proxied by the Worker and need no session: lienzo fetches a frame's images like a
 * browser, without headers, and a 256-bit hash cannot be guessed, so the URL itself is the
 * capability. Responses are immutable and cached for a year.
 */

export const MAX_ASSET_BYTES = 25 * 1024 * 1024;

const EXT: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
  "image/avif": "avif",
  "image/svg+xml": "svg",
  "image/x-icon": "ico",
  "font/woff2": "woff2",
  "font/woff": "woff",
  "font/ttf": "ttf",
  "font/otf": "otf",
  "video/mp4": "mp4",
};

const TYPE_OF_EXT: Record<string, string> = Object.fromEntries(
  Object.entries(EXT).map(([t, e]) => [e, t]),
);
TYPE_OF_EXT.jpeg = "image/jpeg";

export function contentTypeForName(name: string): string | null {
  const ext = name.split(".").pop()?.toLowerCase() ?? "";
  return TYPE_OF_EXT[ext] ?? null;
}

/** The path a frame uses for an asset: `/assets/<sha256>.<ext>` (the extension is a hint). */
export function assetPath(hash: string, contentType: string): string {
  const ext = EXT[contentType.split(";")[0]?.trim().toLowerCase() ?? ""];
  return ext ? `/assets/${hash}.${ext}` : `/assets/${hash}`;
}

export const r2Key = (hash: string) => `assets/${hash}`;

export async function sha256Hex(data: ArrayBuffer | Uint8Array): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", data);
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export interface StoredAsset {
  hash: string;
  path: string;
  type: string;
  bytes: number;
  deduped: boolean;
}

export async function storeAsset(
  env: Pick<Env, "ASSETS" | "DB">,
  data: ArrayBuffer,
  contentType: string,
  name: string | null,
  account: string,
): Promise<StoredAsset> {
  const hash = await sha256Hex(data);
  const type = contentType.split(";")[0]?.trim().toLowerCase() || "application/octet-stream";
  const head = await env.ASSETS.head(r2Key(hash));
  if (!head)
    await env.ASSETS.put(r2Key(hash), data, {
      httpMetadata: { contentType: type, cacheControl: "public, max-age=31536000, immutable" },
      sha256: hash,
    });
  await env.DB.prepare(
    "INSERT INTO assets (hash, content_type, bytes, name, created_at, created_by) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (hash) DO NOTHING",
  )
    .bind(hash, type, data.byteLength, name, Date.now(), account)
    .run();
  return { hash, path: assetPath(hash, type), type, bytes: data.byteLength, deduped: !!head };
}

export async function serveAsset(env: Pick<Env, "ASSETS">, hash: string, request: Request) {
  // A matching hash proves the bytes, not that the asset is still here: it may be deleted.
  if (request.headers.get("if-none-match") === `"${hash}"`)
    return (await env.ASSETS.head(r2Key(hash)))
      ? new Response(null, { status: 304, headers: { etag: `"${hash}"` } })
      : new Response("not found", { status: 404 });
  const obj = await env.ASSETS.get(r2Key(hash));
  if (!obj) return new Response("not found", { status: 404 });
  return new Response(obj.body, {
    headers: {
      "content-type": obj.httpMetadata?.contentType ?? "application/octet-stream",
      "cache-control": "public, max-age=31536000, immutable",
      etag: `"${hash}"`,
      "x-content-type-options": "nosniff",
      // An SVG opened directly must not run scripts against this origin.
      "content-security-policy":
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox",
    },
  });
}
