// A short line that goes by itself, as `toast()` in the old app.js. Anything
// can call `toast`; whatever draws it (the page's Toaster) subscribes here.

export interface Said {
  text: string;
  at: number;
}

let current: Said = { text: "", at: 0 };
const listeners = new Set<() => void>();

export function toast(text: string): void {
  current = { text, at: Date.now() };
  for (const fn of listeners) fn();
}

/** The last line said, for tests. */
export function lastToast(): string {
  return current.text;
}

/** The last line said and when: a new object on each `toast`, as useSyncExternalStore needs. */
export function currentToast(): Said {
  return current;
}

export function subscribeToast(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
