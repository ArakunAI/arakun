// What the screens say about the rows of the inbox.

import type { InboxSession } from "./model";
import { pickedMachine } from "./account";
import { mode } from "./start";
import { clock } from "./format";

/** Whether the session waits on the person: a question, a permission, or a failed run. */
export function needsYou(s: Pick<InboxSession, "status">): boolean {
  return s.status === "needs_input" || s.status === "error";
}

/** The sessions the lists show: the ones not archived on the computer. */
export function listed(inbox: InboxSession[]): InboxSession[] {
  return inbox.some((s) => s.settled) ? inbox.filter((s) => !s.settled) : inbox;
}

/** What a list shows for `query`: the open sessions, or every match, archived ones too. */
export function shown(inbox: InboxSession[], query = ""): InboxSession[] {
  return query.trim() ? inbox.filter((s) => matches(s, query)) : listed(inbox);
}

// How far back the finished sessions of the inbox reach, in seconds.
const RECENT = 24 * 3600;

/**
 * The inbox split as the lists show it: what waits on you first (a failed run
 * too), then what runs, then what ended lately. `older` is the rest,
 * folded until asked for.
 */
export function inboxGroups(inbox: InboxSession[], now = Date.now() / 1000) {
  const finished = inbox.filter((s) => s.status === "idle");
  const recent = finished.filter((s) => (s.updated ?? 0) >= now - RECENT).slice(0, 12);
  return {
    needs: inbox.filter(needsYou),
    working: inbox.filter((s) => s.status === "working"),
    recent,
    older: finished.filter((s) => !recent.includes(s)),
  };
}

/** Under a waiting session's title: what it asks, so the inbox alone says it. "" when it asks nothing. */
export function asksLine(s: Pick<InboxSession, "status" | "asks">): string {
  if (s.asks?.kind === "permission") return `Run: ${s.asks.text}`;
  if (s.asks?.kind === "secret") return `Asks for: ${s.asks.text}`;
  if (s.asks) return s.asks.text;
  if (s.status === "error") return "Stopped with an error";
  return "";
}

/** Projects in the order of their freshest session. */
export function projects(rows: InboxSession[]): string[] {
  const seen: string[] = [];
  for (const s of rows) if (s.project !== undefined && !seen.includes(s.project)) seen.push(s.project);
  return seen;
}

/** Whether `s` matches what is typed in the search: its title, project, environment, agent or pull request. */
export function matches(s: InboxSession, query: string): boolean {
  const q = query.trim().toLowerCase();
  return !q || [s.title, s.project, s.env, s.agent, s.pr].some((x) => String(x || "").toLowerCase().includes(q));
}

/**
 * The list as the home screen shows it: what needs you first (a failed run
 * too), then the rest under their project, the freshest project first. Only
 * the sessions that match `query`; without one, the archived sessions are
 * apart, in `archived`.
 */
export function listGroups(inbox: InboxSession[], query = "") {
  const found = shown(inbox, query);
  const rest = found.filter((s) => !needsYou(s));
  return {
    needs: found.filter(needsYou),
    projects: projects(rest).map((p) => ({ name: p, rows: rest.filter((s) => s.project === p) })),
    // A session the computer names no project for still shows, at the end.
    loose: rest.filter((s) => s.project === undefined),
    found: found.length,
    archived: query.trim() ? [] : inbox.filter((s) => s.settled),
  };
}

/**
 * What an empty screen says while the computer is not there. `through` is the
 * name of the computer reached through the relay, if it is: the page's own
 * pick on the account host by default; the native app says its own.
 */
export function connecting(s: { pcOffline: number | null; host: string }, through: string | null = mode() === "account" ? (pickedMachine()?.name ?? null) : null): string {
  if (s.pcOffline) return `Arakun on ${s.host || "the computer"} has been away since ${clock(s.pcOffline)}`;
  return through ? `Reaching ${through} through the relay` : `Connecting to ${page()?.hostname || "the computer"}`;
}

// The page's address; the app on iOS and Android has none.
const page = (): Location | undefined => (typeof location === "undefined" ? undefined : location);

/** What to check meanwhile; `relay` when the link goes through the relay, as on the account host. */
export function connectingHint(relay: boolean = mode() === "account"): string {
  if (relay) return "Arakun must be running on the computer, signed in to the same GitHub account.";
  if (page()?.protocol === "https:") return "Make sure Tailscale is on, on the phone and on the computer, and Arakun is running.";
  return "Make sure the phone is on the same network and Arakun is running.";
}
