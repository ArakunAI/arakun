// A swarm in the inbox: a captain and the workers it started, as the lists
// fold them. The computer's sidebar folds the same way (src/family.rs).

import type { InboxSession } from "./model";

type Status = NonNullable<InboxSession["status"]>;

/** A captain's row: the workers under it, and the state the row shows. */
export interface Swarm {
  /** The sessions it started and the ones those started, in the inbox's order, without the archived ones. */
  workers: InboxSession[];
  /** Its own state, or working while it rests and a worker has not finished. */
  status: Status;
}

/**
 * The sessions that opened `inbox[i]`, its own opener first, as places in
 * `inbox`. Empty with no opener in the inbox, one that was deleted, or one
 * that names itself. A loop, which only a hand edit on the computer makes, is
 * cut at its session that comes first in the inbox, as the computer cuts it.
 */
function openers(inbox: InboxSession[], at: Map<string, number>, i: number): number[] {
  const up = (k: number) => {
    const opener = inbox[k].opener;
    return opener && opener !== inbox[k].id ? at.get(opener) : undefined;
  };
  const path = [i];
  for (let next = up(i); next !== undefined; next = up(next)) {
    const seen = path.indexOf(next);
    if (seen >= 0) {
      path.length = path.indexOf(Math.min(...path.slice(seen))) + 1;
      break;
    }
    path.push(next);
  }
  return path.slice(1);
}

const places = (inbox: InboxSession[]) => new Map(inbox.map((s, i) => [s.id, i]));

/** The captain of session `id`: the first session of its line of openers. Undefined for a session nobody in the inbox started. */
export function captainOf(inbox: InboxSession[], id: string): InboxSession | undefined {
  const at = places(inbox);
  const i = at.get(id);
  const root = i === undefined ? undefined : openers(inbox, at, i).at(-1);
  return root === undefined ? undefined : inbox[root];
}

/** The workers of session `id`: the open sessions it started and the ones those started, in the inbox's order. */
export function workersOf(inbox: InboxSession[], id: string): InboxSession[] {
  const at = places(inbox);
  const mine = at.get(id);
  if (mine === undefined) return [];
  return inbox.filter((s, i) => !s.settled && openers(inbox, at, i).includes(mine));
}

const unfinished = (s: InboxSession) => s.status === "working" || s.status === "needs_input";

/**
 * The inbox as a list shows its swarms. `rows` are the open sessions with a
 * row of their own: all but the workers, which go under their captain's row.
 * A worker that asks something keeps its row, so the list answers it. An
 * archived captain folds nothing. `swarms` has each captain's workers under
 * the captain's id.
 */
export function folded(inbox: InboxSession[]): { rows: InboxSession[]; swarms: Map<string, Swarm> } {
  const at = places(inbox);
  const swarms = new Map<string, Swarm>();
  const rows: InboxSession[] = [];
  inbox.forEach((s, i) => {
    if (s.settled) return;
    const root = openers(inbox, at, i).at(-1);
    const captain = root === undefined || inbox[root].settled ? undefined : inbox[root];
    if (!captain) {
      rows.push(s);
      return;
    }
    const swarm = swarms.get(captain.id) ?? { workers: [], status: captain.status ?? "idle" };
    swarms.set(captain.id, swarm);
    swarm.workers.push(s);
    if (swarm.status === "idle" && unfinished(s)) swarm.status = "working";
    if (s.status === "needs_input") rows.push(s);
  });
  return { rows, swarms };
}

/** `s` as a list counts it: in its swarm's state when it leads one. */
export function asRow(s: InboxSession, swarm?: Swarm): InboxSession {
  return swarm && swarm.status !== s.status ? { ...s, status: swarm.status } : s;
}

/** Whether `s` leads a swarm: it was told to, or it has workers in the list. */
export function leads(s: Pick<InboxSession, "captain">, swarm?: Swarm): boolean {
  return !!s.captain || !!swarm?.workers.length;
}

/** What a captain's row says of its workers: "6 workers · 1 needs you · 3 working". */
export function workersLine(workers: Pick<InboxSession, "status">[]): string {
  const count = (status: Status) => workers.filter((w) => w.status === status).length;
  const needs = count("needs_input");
  const working = count("working");
  const failed = count("error");
  return [
    `${workers.length} worker${workers.length === 1 ? "" : "s"}`,
    needs ? `${needs} need${needs === 1 ? "s" : ""} you` : "",
    working ? `${working} working` : "",
    failed ? `${failed} failed` : "",
  ]
    .filter(Boolean)
    .join(" · ");
}
