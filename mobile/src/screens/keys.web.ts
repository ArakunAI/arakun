// A browser's shortcuts and focus: the DOM has them, React Native does not.
import { useEffect, type RefObject } from "react";
import type { TextInputInstance } from "react-native";

const mac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

export const SEARCH_KEY = mac ? "⌘K" : "Ctrl K";

export function useSearchKey(box: RefObject<TextInputInstance | null>): void {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() !== "k" || !(mac ? e.metaKey : e.ctrlKey) || e.shiftKey || e.altKey) return;
      // An open sheet keeps the focus.
      if (document.querySelector('[aria-modal="true"]')) return;
      e.preventDefault();
      box.current?.focus();
    };
    // On the way down: a text box stops its keys from going up.
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [box]);
}

export function moveFocus(list: unknown, by: 1 | -1): boolean {
  if (!list) return false;
  const rows = [...(list as HTMLElement).querySelectorAll<HTMLElement>('[role="button"], button')];
  const at = rows.indexOf(document.activeElement as HTMLElement);
  const next = rows[at < 0 ? 0 : at + by];
  next?.focus();
  return !!next;
}
