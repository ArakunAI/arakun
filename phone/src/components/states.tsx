// The empty, loading and error states of docs/design.md "Patterns", one
// look for every screen of the page.

import { type ReactNode, useEffect, useState } from "react";
import { Icon } from "../lib/icons";
import { toast } from "../../../mobile/src/lib/toast";
import "./states.css";

// Most reads finish within this; a spinner that flashes reads as a glitch.
export const LOADING_DELAY_MS = 400;

/** Nothing for the first 400 ms, then a spinner and what is being read ("Reading sessions"). */
export function Loading({ what, hint }: { what: string; hint?: string }) {
  const [late, setLate] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setLate(true), LOADING_DELAY_MS);
    return () => clearTimeout(t);
  }, []);
  return (
    <div className="loading" role="status">
      {late ? (
        <>
          <div className="lrow">
            <span className="spin" />
            <span>{what}</span>
          </div>
          {hint ? <div className="lhint">{hint}</div> : null}
        </>
      ) : null}
    </div>
  );
}

/** A list with nothing in it yet: what is missing, how to add one, at most one button. */
export function Empty({ title, hint, action }: { title: string; hint?: string; action?: ReactNode }) {
  return (
    <div className="empty">
      <img className="mascot" src="mascot.svg" alt="" />
      <div className="etitle">{title}</div>
      {hint ? <div className="hint">{hint}</div> : null}
      {action}
    </div>
  );
}

/**
 * What failed, why when it is known, and Try again. Codes and output go
 * under Details, in mono, with a way to copy them.
 */
export function Failed({ title, why, onRetry, retryLabel = "Try again", details }: { title: string; why?: string; onRetry?: () => void; retryLabel?: string; details?: string }) {
  const copy = () => {
    void navigator.clipboard?.writeText(details ?? "").then(
      () => toast("Copied"),
      () => toast("Could not copy"),
    );
  };
  return (
    <div className="errstate" role="alert">
      <Icon name="alert" size={20} />
      <div className="ftitle">{title}</div>
      {why ? <div className="fwhy">{why}</div> : null}
      {onRetry ? (
        <button type="button" className="btn outline" onClick={onRetry}>
          {retryLabel}
        </button>
      ) : null}
      {details ? (
        <details className="fdetails">
          <summary>Details</summary>
          <pre>{details}</pre>
          <button type="button" className="btn ghost small" onClick={copy}>
            <Icon name="copy" size={14} />
            Copy
          </button>
        </details>
      ) : null}
    </div>
  );
}
