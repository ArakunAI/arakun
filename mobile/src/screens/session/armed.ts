import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Two taps within `windowMs` for what is hard to undo, such as Stop: a
 * thumb brushes the screen too easily. `tap` gives true on the second one.
 */
export function useArmed(windowMs = 3000): [armed: boolean, tap: () => boolean, disarm: () => void] {
  const [at, setAt] = useState(0);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const disarm = useCallback(() => {
    clearTimeout(timer.current);
    setAt(0);
  }, []);
  const tap = useCallback(() => {
    clearTimeout(timer.current);
    if (at && Date.now() - at < windowMs) {
      setAt(0);
      return true;
    }
    setAt(Date.now());
    timer.current = setTimeout(() => setAt(0), windowMs);
    return false;
  }, [at, windowMs]);
  return [at !== 0, tap, disarm];
}
