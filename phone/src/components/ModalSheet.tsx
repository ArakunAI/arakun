// A sheet from the bottom that acts as a dialog: named, focus moved in and
// kept there, Escape and the scrim close it, and the focus goes back to
// what opened it.

import { type KeyboardEvent, type ReactNode, type RefObject, useEffect, useId, useRef } from "react";
import { createPortal } from "react-dom";
import "./ModalSheet.css";

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select, textarea, [tabindex]:not([tabindex="-1"])';

/** `returnTo` takes the focus back on close: Safari does not focus a button that is clicked. */
export function ModalSheet({ title, onClose, returnTo, children }: { title: ReactNode; onClose: () => void; returnTo: RefObject<HTMLElement | null>; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const close = useRef(onClose);
  close.current = onClose;

  useEffect(() => {
    const back = returnTo.current;
    box.current?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
    const onKey = (e: globalThis.KeyboardEvent) => e.key === "Escape" && close.current();
    addEventListener("keydown", onKey);
    return () => {
      removeEventListener("keydown", onKey);
      back?.focus();
    };
  }, [returnTo]);

  // Tab goes round inside the sheet.
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== "Tab" || !box.current) return;
    const all = [...box.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (!all.length) return;
    const first = all[0];
    const last = all[all.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };

  return createPortal(
    <div className="msheet">
      <div className="mscrim" onClick={onClose} />
      <div ref={box} className="mbody" role="dialog" aria-modal="true" aria-labelledby={titleId} onKeyDown={onKeyDown}>
        <div className="grab" />
        <h2 id={titleId} className="mtitle">
          {title}
        </h2>
        {children}
      </div>
    </div>,
    document.body,
  );
}
