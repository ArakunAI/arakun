// The line `toast()` says (mobile/src/lib/toast.ts), at the bottom of the
// screen until it goes by itself. The root shows it.

import { useEffect, useState, useSyncExternalStore } from "react";
import { currentToast, subscribeToast } from "../../../mobile/src/lib/toast";
import "./toast.css";

const SHOW_MS = 2200;

export function Toaster() {
  const said = useSyncExternalStore(subscribeToast, currentToast);
  const [shown, setShown] = useState(false);
  useEffect(() => {
    if (!said.text) return;
    setShown(true);
    const t = setTimeout(() => setShown(false), SHOW_MS);
    return () => clearTimeout(t);
  }, [said]);
  return (
    <div className={`toast${shown ? " show" : ""}`} role="status">
      {said.text}
    </div>
  );
}
