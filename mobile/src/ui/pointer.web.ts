// A browser can have either: a laptop's trackpad, or a phone's finger.
import { useSyncExternalStore } from "react";

export type { PressState } from "./pointer";

const query = () => (typeof matchMedia === "function" ? matchMedia("(pointer: fine)") : null);

function subscribe(fn: () => void): () => void {
  const q = query();
  q?.addEventListener("change", fn);
  return () => q?.removeEventListener("change", fn);
}

/** Whether a mouse or a trackpad is what points here. */
export function useFinePointer(): boolean {
  return useSyncExternalStore(subscribe, () => query()?.matches ?? false);
}
