// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What the page asks of its Worker (worker/index.ts): only what a shared
// artifact is called. The artifact itself loads in a frame, from /raw/<id>.

/// GET /api/shares/<id>. Times are Unix seconds.
export interface Share {
  id: string;
  title: string;
  size: number;
  created_at: number;
}

/// The ID in a link, as the Worker takes it.
export const SHARE_ID = /^[a-z2-7]{24}$/;

/// The `sandbox` of the frame, the same list the Worker sends with the page
/// (SANDBOX in worker/index.ts). No `allow-same-origin`: the shared page gets
/// an origin of its own.
export const SANDBOX = "allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-modals allow-downloads allow-pointer-lock";

/// The shared artifact with this ID, or null when the link shows nothing:
/// no such ID, or it was removed. Throws when the server could not say.
export async function fetchShare(id: string): Promise<Share | null> {
  if (!SHARE_ID.test(id)) return null;
  const res = await fetch(`/api/shares/${id}`, { headers: { Accept: "application/json" } });
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`The server answered ${res.status}.`);
  return (await res.json()) as Share;
}
