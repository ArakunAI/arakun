// What the offline banner says, for the phone page and the app.

import { clock } from "./format";
import type { Link } from "./link";

// When each link last went down after it had been up, in unix seconds. A link
// that never came up has nothing to have lost: the screen says it is
// connecting instead.
const lost = new WeakMap<Link, { up: boolean; at: number | null }>();

/** Since when `link` has been down after being up; null while up or before it first came up. */
export function offlineSince(link: Link | null, connected: boolean): number | null {
  if (!link) return null;
  const seen = lost.get(link) ?? { up: false, at: null };
  if (connected) lost.set(link, { up: true, at: null });
  else if (seen.up && seen.at === null) lost.set(link, { up: true, at: Math.floor(Date.now() / 1000) });
  return connected ? null : (lost.get(link)?.at ?? null);
}

/**
 * What the banner says, or "" while connected or before the first connection.
 * A cloud environment asked to wake says so, or why the service would not.
 */
export function offlineLine(s: { pcOffline: number | null; host: string; waking?: boolean; wakeRefused?: string }, since: number | null): string {
  if (s.wakeRefused) return s.wakeRefused;
  if (s.waking) return `Waking ${s.host || "the cloud environment"}…`;
  if (s.pcOffline) return `Arakun on ${s.host || "the computer"} is away since ${clock(s.pcOffline)}`;
  return since ? `Offline since ${clock(since)}` : "";
}
