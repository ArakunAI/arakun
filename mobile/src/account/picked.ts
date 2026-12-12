// The computer the app reaches: picked from the account's list, and kept so
// the next start connects to it at once. Its key comes with it, so the link
// can check the computer before the account's list has loaded.
import { useSyncExternalStore } from "react";

import type { SessionStore } from "./session";

/** One of the account's computers, as `/machines` lists it. */
export interface Computer {
  label: string;
  name: string;
  /** Its public key, which the relay's handshake must be signed with. */
  pub: string;
  kind?: string;
  online?: boolean;
  last_seen_at?: number;
}

let picked: Computer | null = null;
let store: SessionStore | null = null;
const listeners = new Set<() => void>();

function set(next: Computer | null): void {
  picked = next;
  for (const fn of listeners) fn();
}

/** Reads the one kept at the last start; `kept` is where it is kept from now on. */
export async function loadPicked(kept: SessionStore): Promise<void> {
  store = kept;
  const raw = await kept.load();
  if (!raw) return;
  try {
    const c = JSON.parse(raw) as Partial<Computer>;
    if (typeof c.label === "string" && typeof c.name === "string" && typeof c.pub === "string") set({ label: c.label, name: c.name, pub: c.pub, kind: c.kind });
  } catch {
    // Not what this app kept: nothing is picked.
  }
}

export function pickedComputer(): Computer | null {
  return picked;
}

/** Picks `c`, or none. */
export function pick(c: Computer | null): void {
  set(c ? { label: c.label, name: c.name, pub: c.pub, kind: c.kind } : null);
  void store?.save(picked ? JSON.stringify(picked) : null);
}

export function usePicked(): Computer | null {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    () => picked,
  );
}
