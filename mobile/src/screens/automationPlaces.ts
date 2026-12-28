// The computers whose automations the two screens show, each with its link:
// every computer of the account, or the one behind the link in local and demo
// mode, which has no account.
import { useIsFocused } from "expo-router";
import { useContext, useEffect, useMemo, useState } from "react";

import { useAccount } from "../account/AccountProvider";
import { usePicked, type Computer } from "../account/picked";
import type { AccountSession } from "../account/session";
import { useAccountCall, type Answer } from "../account/useAccountCall";
import { usePlaces } from "../account/usePlaces";
import { watchAutomations, type AutomationRow } from "../lib/automations";
import { LinkContext, useLink, type Link } from "../lib/link";
import type { LinkState } from "../lib/model";
import { askComputers } from "./Computers";

export interface AutomationPlace {
  /** The computer's label; "" without an account. */
  label: string;
  name: string;
  /** Null when there is no account. */
  computer: Computer | null;
  /** Null while the computer is not online. */
  link: Link | null;
  state: LinkState | null;
}

export function useAutomationPlaces(): { places: AutomationPlace[]; answer: Answer<Computer[]>; retry: () => void } {
  const { signedIn, demo } = useAccount();
  const account = signedIn && !demo;
  const { answer, retry } = useAccountCall(askComputers);
  const { places, links } = usePlaces(account && answer.k === "done" ? answer.value : null);
  const link = useContext(LinkContext);
  const own = useLink((s) => s);
  const picked = usePicked();
  if (!account) return { places: link ? [{ label: "", name: own.host || "the computer", computer: null, link, state: own }] : [], answer: { k: "done", value: [] }, retry };
  // The picked computer's link is up already: it shows before the account answers, and without it.
  if (answer.k !== "done") return { places: picked && link ? [{ label: picked.label, name: picked.name, computer: picked, link, state: own }] : [], answer, retry };
  return { places: places.map(({ computer, state }) => ({ label: computer.label, name: computer.name, computer, link: links.get(computer.label) ?? null, state })), answer, retry };
}

/** Watches the automations of `links` while the screen shows, and the history of `id` with one. */
export function useWatched(links: (Link | null)[], id?: number): void {
  const shown = useIsFocused();
  const up = links.filter((l) => l !== null);
  // The same links in a new array are no reason to ask again.
  const [held, setHeld] = useState(up);
  if (held.length !== up.length || held.some((l, i) => l !== up[i])) setHeld(up);
  useEffect(() => {
    if (!shown) return;
    const offs = held.map((l) => watchAutomations(l, id));
    return () => offs.forEach((off) => off());
  }, [shown, held, id]);
}

// What each computer said last, for when it can't be reached: in memory only,
// and only for the sign-in that heard it.
const heard = new WeakMap<AccountSession, Map<string, AutomationRow[]>>();

export function useLastHeard(places: AutomationPlace[]): (label: string) => AutomationRow[] | undefined {
  const { session } = useAccount();
  const kept = useMemo(() => {
    if (!session) return new Map<string, AutomationRow[]>();
    const m = heard.get(session) ?? new Map<string, AutomationRow[]>();
    heard.set(session, m);
    return m;
  }, [session]);
  useEffect(() => {
    for (const p of places) if (p.state?.automations && !p.state.automations.cannot) kept.set(p.label, p.state.automations.list);
  }, [places, kept]);
  return (label) => kept.get(label);
}

/** The time, again every half minute, for "Running for 4m". */
export function useNow(): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now() / 1000), 30_000);
    return () => clearInterval(t);
  }, []);
  return now;
}
