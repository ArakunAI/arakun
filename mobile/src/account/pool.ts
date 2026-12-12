// The relay links open now, one per computer of the account. The computer
// picked holds one; the list of all computers holds one to each online
// computer. A link is shared by whoever holds it, so opening a session from
// the list of all computers reaches it on the link already up, and a link
// let go of stays a moment in case it is wanted again at once (a screen
// that hands over to the next).
import type { Link, WakeAnswer } from "../lib/link";
import { AccountError } from "./client";
import type { Computer } from "./picked";
import { relayLink } from "./relay";
import type { AccountSession } from "./session";

/** How long a link nobody holds stays up. */
export const LINGER_MS = 3_000;

interface Held {
  link: Link;
  holders: number;
  closing?: ReturnType<typeof setTimeout>;
}

const held = new Map<string, Held>();
let owner: AccountSession | null = null;
let version = 0;
const listeners = new Set<() => void>();

function changed(): void {
  version++;
  for (const fn of listeners) fn();
}

export function subscribePool(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Changes whenever a link comes or goes, for `useSyncExternalStore`. */
export function poolVersion(): number {
  return version;
}

/** The link to `label` if one is up, without holding it. */
export function peekLink(label: string): Link | null {
  return held.get(label)?.link ?? null;
}

/** Holds the link to `computer`, opening it when there is none; `releaseLink` lets go. */
export function holdLink(computer: Computer, session: AccountSession): Link {
  // Another sign-in: nothing of the last one's links is kept.
  if (owner !== session) closeAll();
  owner = session;
  const h = held.get(computer.label);
  if (h) {
    clearTimeout(h.closing);
    h.closing = undefined;
    h.holders++;
    return h.link;
  }
  const wake = async (): Promise<WakeAnswer> => {
    try {
      return await session.call((c, t) => c.wakeCloud(t, computer.label));
    } catch (e) {
      if (e instanceof AccountError && e.kind === "signedOut") return { signedOut: true };
      throw e;
    }
  };
  const link = relayLink(computer, session.client.base, () => session.token, wake);
  held.set(computer.label, { link, holders: 1 });
  changed();
  return link;
}

export function releaseLink(label: string): void {
  const h = held.get(label);
  if (!h || --h.holders > 0) return;
  h.closing = setTimeout(() => {
    if (held.get(label) !== h || h.holders > 0) return;
    held.delete(label);
    h.link.close();
    changed();
  }, LINGER_MS);
}

/** Closes every link at once: signed out, or signed in as someone else. */
export function closeAll(): void {
  if (!held.size) return;
  for (const h of held.values()) {
    clearTimeout(h.closing);
    h.link.close();
  }
  held.clear();
  owner = null;
  changed();
}
