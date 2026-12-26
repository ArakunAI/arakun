// A short line that goes by itself, as `toast()` in the old app.js. Anything
// can call `toast`; whatever draws it (the page's Toaster) subscribes here.

/** One thing to do about what a toast says: "Undo". */
export interface ToastAction {
  label: string;
  onPress: () => void;
}

export interface Said {
  text: string;
  at: number;
  action?: ToastAction;
}

let current: Said = { text: "", at: 0 };
const listeners = new Set<() => void>();

export function toast(text: string, action?: ToastAction): void {
  current = { text, at: Date.now(), action };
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
