// Artifacts shared by link, on the account host: pages someone made with
// Arakun on a computer and shared from there. Each has a link anyone can open,
// `artifacts.arakun.dev/<id>`. This page lists the account's own
// (GET /artifacts/shares), hands a link on, and takes one down
// (DELETE /artifacts/shares/<id>). Sharing itself happens in Arakun on the
// computer, where the artifact is.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ago } from "./format";

export interface Share {
  id: string;
  /** The link anyone can open. */
  url: string;
  title: string;
  /** Bytes of the page. */
  size: number;
  created_at: number;
}

/** A page's size as people read it. */
export function sizeText(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** What a row says under the title. */
export function shareLine(s: Share, now = Date.now() / 1000): string {
  const when = ago(s.created_at, now);
  const shared = when === "now" ? "Shared just now" : when ? `Shared ${when} ago` : "Shared";
  return `${shared} · ${sizeText(s.size)}`;
}

/** What the confirm asks before a link stops working. */
export function stopQuestion(title: string): string {
  return `Stop sharing “${title}”? Its link stops working for everyone who has it.`;
}

/** The service's reason when it gives one. */
async function why(res: Response, fallback: string): Promise<string> {
  try {
    const body = (await res.json()) as { error?: string };
    if (body.error) return body.error;
  } catch {
    // No body to read.
  }
  return fallback;
}

async function readShares(): Promise<Share[] | null> {
  const res = await fetch("/artifacts/shares", { cache: "no-store", credentials: "same-origin" });
  // Signed out, or a host without sharing: nothing to show.
  if (res.status === 401 || res.status === 404 || res.status === 503) return null;
  if (!res.ok) throw new Error(String(res.status));
  const body = (await res.json()) as { shares?: Share[] };
  return body.shares ?? [];
}

/** The account's shared artifacts, newest first; null where there is no sharing. Only on the account host. */
export function useShares(enabled: boolean) {
  return useQuery({ queryKey: ["artifact-shares"], queryFn: readShares, enabled, staleTime: 60_000, retry: false });
}

/** Stops sharing one: its link stops working. */
export function useStopSharing() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (share: Share): Promise<void> => {
      const res = await fetch(`/artifacts/shares/${encodeURIComponent(share.id)}`, { method: "DELETE", cache: "no-store", credentials: "same-origin" });
      // Gone already, from another device: the same end.
      if (!res.ok && res.status !== 404) throw new Error(await why(res, "Could not stop sharing. Try again."));
    },
    onSuccess: (_done, share) => {
      qc.setQueryData<Share[] | null>(["artifact-shares"], (list) => (list ? list.filter((s) => s.id !== share.id) : list));
    },
  });
}

/**
 * Hands the link on: the system's share sheet where there is one, the
 * clipboard elsewhere. Says which happened; "" when the person closed the sheet.
 */
export async function sendLink(share: Share): Promise<"shared" | "copied" | ""> {
  if (typeof navigator.share === "function") {
    try {
      await navigator.share({ title: share.title, url: share.url });
      return "shared";
    } catch (e) {
      // Closing the sheet is not a failure; anything else falls back to copying.
      if (e instanceof DOMException && e.name === "AbortError") return "";
    }
  }
  await navigator.clipboard.writeText(share.url);
  return "copied";
}
