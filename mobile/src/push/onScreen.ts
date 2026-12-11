// The session on screen now: its notices say nothing new, so they stay quiet.
import { useEffect } from "react";

let onScreen: string | null = null;

export function isOnScreen(id: string): boolean {
  return onScreen === id;
}

/** Marks `id` as on screen while the calling screen shows it. */
export function useOnScreen(id: string): void {
  useEffect(() => {
    onScreen = id;
    return () => {
      if (onScreen === id) onScreen = null;
    };
  }, [id]);
}
