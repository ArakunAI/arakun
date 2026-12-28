// The computers of the account with a link to each one that is online, for the
// screens that show all of them at once.
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";

import type { Link } from "../lib/link";
import type { LinkState } from "../lib/model";
import { useAccount } from "./AccountProvider";
import type { Computer } from "./picked";
import { holdLink, peekLink, poolVersion, releaseLink, subscribePool } from "./pool";

/** A computer of the account, with its link's state when one is up. */
export interface Place {
  computer: Computer;
  state: LinkState | null;
}

/** Holds a link to each online computer of `list` while it shows; the places, with each link's state. */
export function usePlaces(list: Computer[] | null): { places: Place[]; links: Map<string, Link> } {
  const { session, signedIn } = useAccount();
  const online = useMemo(() => (list ?? []).filter((c) => c.online), [list]);
  useEffect(() => {
    if (!session || !signedIn) return;
    for (const c of online) holdLink(c, session);
    return () => {
      for (const c of online) releaseLink(c.label);
    };
  }, [session, signedIn, online]);
  // A link that comes or goes, and anything a link hears, draws the list again.
  const version = useSyncExternalStore(subscribePool, poolVersion);
  const links = useMemo(() => {
    void version;
    const m = new Map<string, Link>();
    for (const c of online) {
      const l = peekLink(c.label);
      if (l) m.set(c.label, l);
    }
    return m;
  }, [online, version]);
  const [, redraw] = useState(0);
  useEffect(() => {
    const offs = [...links.values()].map((l) => l.subscribe(() => redraw((n) => n + 1)));
    return () => offs.forEach((off) => off());
  }, [links]);
  const places = (list ?? []).map((computer) => ({ computer, state: links.get(computer.label)?.getState() ?? null }));
  return { places, links };
}
