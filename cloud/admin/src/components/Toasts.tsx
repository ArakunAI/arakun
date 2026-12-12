// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Short lines that say a change went through. A failure stays next to the
// control that made it; a toast is only for what worked, or for something with
// no place of its own on the page.

import { useSyncExternalStore } from "react";

export interface ToastItem {
  id: number;
  text: string;
  tone: "success" | "error";
}

const SHOWN_MS = 5000;
const MOST = 4;

let items: ToastItem[] = [];
let nextId = 1;
const listeners = new Set<() => void>();

function set(next: ToastItem[]): void {
  items = next;
  for (const listener of listeners) listener();
}

function dismiss(id: number): void {
  set(items.filter((t) => t.id !== id));
}

/// Shows `text` for a few seconds. Callable from anywhere, so a change in
/// queries.ts can report itself without the screen passing anything down.
export function toast(text: string, tone: ToastItem["tone"] = "success"): void {
  const id = nextId++;
  set([...items, { id, text, tone }].slice(-MOST));
  setTimeout(() => dismiss(id), SHOWN_MS);
}

/// Drops every toast: for tests, which share the module between cases.
export function clearToasts(): void {
  set([]);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/// The stack of toasts, rendered once by the shell.
export function Toasts() {
  const shown = useSyncExternalStore(subscribe, () => items);
  return (
    // Polite: read after what the operator is doing, never over it.
    <div className="toasts" aria-live="polite" aria-label="Messages">
      {shown.map((t) => (
        <div key={t.id} className="toast" data-tone={t.tone}>
          <span className="toast-text">{t.text}</span>
          <button type="button" className="button quiet" onClick={() => dismiss(t.id)}>
            Dismiss
          </button>
        </div>
      ))}
    </div>
  );
}
