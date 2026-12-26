// How the person narrowed a computer's session list: kept on the phone, per
// computer, so the list opens as it was left.
import { useSyncExternalStore } from "react";

/** Which sessions the list shows. */
export type Show = "all" | "needs" | "working" | "done";

export interface ListPrefs {
  /** The one project listed; none for all of them. */
  project?: string;
  show?: Show;
}

/** Where the choices are kept: the stores of src/account/store.ts. */
export interface PrefsStore {
  load(): Promise<string | null>;
  save(value: string | null): Promise<boolean>;
}

const NONE: ListPrefs = {};
let all: Record<string, ListPrefs> = {};
let store: PrefsStore | null = null;
const listeners = new Set<() => void>();

/** Reads what was kept at the last start; `kept` is where it is kept from now on. */
export async function loadListPrefs(kept: PrefsStore): Promise<void> {
  store = kept;
  try {
    const raw = JSON.parse((await kept.load()) || "{}") as unknown;
    if (raw && typeof raw === "object" && !Array.isArray(raw)) all = raw as Record<string, ListPrefs>;
  } catch {
    // Not what this app kept: nothing is narrowed.
  }
  for (const fn of listeners) fn();
}

/** Changes what is kept for computer `host`. */
export function setListPrefs(host: string, patch: ListPrefs): void {
  all = { ...all, [host]: { ...all[host], ...patch } };
  for (const fn of listeners) fn();
  void store?.save(JSON.stringify(all));
}

/** Forgets every computer's choices, as a test does between cases. */
export function resetListPrefs(): void {
  all = {};
  store = null;
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** How computer `host`'s list is narrowed. */
export function useListPrefs(host: string): ListPrefs {
  return useSyncExternalStore(
    subscribe,
    () => all[host] ?? NONE,
    () => NONE,
  );
}
