// What the screens say about the rows of the inbox.

import type { Show } from "./listPrefs";
import type { InboxSession } from "./model";
import { pickedMachine } from "./account";
import { folded } from "./swarm";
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

/** The sessions that wait on the person, as the lists count them: a worker that failed is under its captain's row, and its captain's to see. */
export function waiting(inbox: InboxSession[]): InboxSession[] {
  return folded(inbox).rows.filter(needsYou);
}

// How far back the finished sessions of the inbox reach, in seconds.
const RECENT = 24 * 3600;

/**
 * The inbox split as the lists show it: what waits on you first (a failed run
 * too), then what runs, then what ended lately. `older` is the rest,
 * folded until asked for. `status` is the state a row counts in, its own
 * unless the list says otherwise: a captain's is its swarm's.
 */
export function inboxGroups(inbox: InboxSession[], status: (s: InboxSession) => InboxSession["status"] = (s) => s.status, now = Date.now() / 1000) {
  const finished = inbox.filter((s) => status(s) === "idle");
  const recent = finished.filter((s) => (s.updated ?? 0) >= now - RECENT).slice(0, 12);
  return {
    needs: inbox.filter((s) => needsYou({ status: status(s) })),
    working: inbox.filter((s) => status(s) === "working"),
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

/** Whether `s` matches what is typed in the search: its title, project, environment, agent or pull request. */
export function matches(s: InboxSession, query: string): boolean {
  const q = query.trim().toLowerCase();
  return !q || [s.title, s.project, s.env, s.agent, s.pr].some((x) => String(x || "").toLowerCase().includes(q));
}

/** A project, or a computer, that a list can be narrowed to, with what is in it. */
export interface Scope {
  name: string;
  count: number;
  needs: number;
  working: number;
}

/** What `rows` hold under each name `of` gives, in the order of the freshest row. A row without a name is in none. */
export function scopes<T>(rows: T[], of: (row: T) => { name?: string; s: Pick<InboxSession, "status"> }): Scope[] {
  const by = new Map<string, Scope>();
  for (const r of rows) {
    const { name, s } = of(r);
    if (!name) continue;
    let scope = by.get(name);
    if (!scope) by.set(name, (scope = { name, count: 0, needs: 0, working: 0 }));
    scope.count++;
    if (needsYou(s)) scope.needs++;
    else if (s.status === "working") scope.working++;
  }
  return [...by.values()];
}

/** Whether `s` is one of the sessions `show` asks for. */
export function inState(s: Pick<InboxSession, "status">, show: Show = "all"): boolean {
  if (show === "needs") return needsYou(s);
  if (show === "working") return s.status === "working";
  return show === "all" || (!needsYou(s) && s.status !== "working");
}

/**
 * `rows` narrowed to `scope` and `show`, with what the filters offer: every
 * scope, and how many rows each choice of `show` would list. A scope that is
 * no longer there narrows nothing. What needs you is never narrowed by scope:
 * a filter must not hide a session that waits.
 */
export function narrow<T>(rows: T[], of: (row: T) => { name?: string; s: Pick<InboxSession, "status"> }, scope = "", show: Show = "all") {
  const every = scopes(rows, of);
  const picked = every.some((s) => s.name === scope) ? scope : "";
  const inScope = picked ? rows.filter((r) => of(r).name === picked) : rows;
  const needs = rows.filter((r) => needsYou(of(r).s));
  const count = (want: Show) => inScope.filter((r) => inState(of(r).s, want)).length;
  return {
    rows: show === "needs" ? needs : inScope.filter((r) => inState(of(r).s, show)),
    scopes: every,
    scope: picked,
    counts: { all: inScope.length, needs: needs.length, working: count("working"), done: count("done") } satisfies Record<Show, number>,
  };
}

/** Why a narrowed list is empty: "No working sessions in arakun". */
export function noneLine(show: Show = "all", scope = ""): string {
  const what = { all: "No sessions", needs: "No sessions need you", working: "No working sessions", done: "No finished sessions" }[show];
  return scope ? `${what} in ${scope}` : what;
}

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/** How many days back the finished sessions show before "Show older": today, yesterday and five more. */
export const SHOWN_DAYS = 7;

// The start of the phone's own day `back` days before the one `now` is in.
function dayStart(now: number, back = 0): number {
  const d = new Date(now * 1000);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() - back).getTime() / 1000;
}

/** The heading a finished session is under: the day it ended while that is near, then its month. */
export function doneHeading(updated: number, now = Date.now() / 1000): string {
  if (updated >= dayStart(now)) return "Done today";
  if (updated >= dayStart(now, 1)) return "Done yesterday";
  if (updated >= dayStart(now, SHOWN_DAYS - 1)) return "Done this week";
  const d = new Date(updated * 1000);
  const year = d.getFullYear() === new Date(now * 1000).getFullYear() ? "" : ` ${d.getFullYear()}`;
  return `Done in ${MONTHS[d.getMonth()]}${year}`;
}

/** A heading and its rows. A `flat` group is of finished sessions, drawn one line each. */
export interface StateGroup<T> {
  name: string;
  /** How many, after the name of a group that is counted. */
  count?: number;
  needs?: boolean;
  flat?: boolean;
  data: T[];
}

/**
 * The list as every screen shows it: what needs you (a failed run too), what
 * works, then what is done under the day it ended. `rows` come newest first,
 * and `of` gives a row's session. Finished sessions older than a week are
 * only counted, in `older`, unless `all`. A session in `pins` that does not
 * need you is under Pinned instead, however old.
 */
export function stateGroups<T>(rows: T[], of: (row: T) => InboxSession, { all = false, now = Date.now() / 1000, pins = [] as string[] } = {}) {
  const needs = rows.filter((r) => needsYou(of(r)));
  const pinned = rows.filter((r) => !needsYou(of(r)) && pins.includes(of(r).id));
  const working = rows.filter((r) => of(r).status === "working" && !pinned.includes(r));
  const groups: StateGroup<T>[] = [
    { name: "Needs you", count: needs.length, needs: true, data: needs },
    { name: "Pinned", data: pinned },
    { name: "Working", count: working.length, data: working },
  ].filter((g) => g.data.length);
  const since = dayStart(now, SHOWN_DAYS - 1);
  let older = 0;
  for (const r of rows) {
    const s = of(r);
    if (needsYou(s) || s.status === "working" || pinned.includes(r)) continue;
    if (!all && (s.updated ?? 0) < since) {
      older++;
      continue;
    }
    const name = doneHeading(s.updated ?? 0, now);
    const last = groups.at(-1);
    if (last?.flat && last.name === name) last.data.push(r);
    else groups.push({ name, flat: true, data: [r] });
  }
  return { groups, older };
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
