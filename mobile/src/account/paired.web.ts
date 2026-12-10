// Whether this browser is paired with the computer that served the page (its
// own server, without an account): it holds the token the computer gave it.
// Read once, then told when a pairing or the computer's "unpaired" changes it.
import { useSyncExternalStore } from "react";

import { loadToken } from "../lib/token";

let paired: boolean | null = null;
const listeners = new Set<() => void>();

export function isPaired(): boolean {
  if (paired === null) paired = !!loadToken();
  return paired;
}

export function setPaired(on: boolean): void {
  paired = on;
  for (const fn of listeners) fn();
}

export function usePaired(): boolean {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    isPaired,
  );
}
