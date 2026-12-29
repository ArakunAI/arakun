// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What the page asks of its Worker (worker/index.ts): what a shared artifact
// is called, and to pass a report on. The artifact itself loads in a frame,
// from /raw/<id>.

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

/// Why someone reports an artifact, as the cloud Worker takes it (REASONS in
/// ../../src/artifact_reports.ts), with the words the dialog shows.
export const REASONS = [
  { key: "misleading", label: "It pretends to be someone else or asks for a password" },
  { key: "harmful", label: "It is harmful or illegal" },
  { key: "private", label: "It shows private information" },
  { key: "copied", label: "It copies someone's work" },
  { key: "other", label: "Something else" },
] as const;
export type Reason = (typeof REASONS)[number]["key"];
/// The longest note, as the cloud Worker takes it.
export const MAX_NOTE = 500;

/// Reports a shared artifact to Arakun. Throws a sentence to show when it was
/// not taken.
export async function sendReport(id: string, reason: Reason, note: string): Promise<void> {
  let status: number;
  try {
    status = (await fetch("/api/report", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id, reason, note }) })).status;
  } catch {
    throw new Error("The report was not sent. Check your connection and try again.");
  }
  if (status === 202) return;
  if (status === 404) throw new Error("This artifact is no longer shared.");
  if (status === 429) throw new Error("Too many reports from your network. Try again in a minute.");
  throw new Error("The report was not sent. Try again.");
}
