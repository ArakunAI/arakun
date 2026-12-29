// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { useId, useRef, useState, type FormEvent } from "react";
import { MAX_NOTE, REASONS, sendReport, type Reason } from "../api";

/// Tells Arakun about a page that should not be on its domain. The button is in
/// the bar, outside the frame, so the shared page can't cover or press it.
export function Report({ id }: { id: string }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useId();
  const [reason, setReason] = useState<Reason | null>(null);
  const [note, setNote] = useState("");
  const [state, setState] = useState<"asking" | "sending" | "sent">("asking");
  const [error, setError] = useState<string | null>(null);

  const send = async (e: FormEvent) => {
    e.preventDefault();
    if (!reason || state !== "asking") return;
    setState("sending");
    setError(null);
    try {
      await sendReport(id, reason, note);
      setState("sent");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setState("asking");
    }
  };
  const close = () => dialog.current?.close();

  return (
    <>
      <button type="button" className="bar-report" aria-haspopup="dialog" onClick={() => dialog.current?.showModal()}>
        Report
      </button>
      <dialog ref={dialog} className="report" aria-labelledby={title}>
        <h2 id={title}>{state === "sent" ? "Report sent" : "Report this artifact"}</h2>
        {state === "sent" ? (
          <>
            <p role="status">Thank you. Someone at Arakun will look at the artifact.</p>
            <div className="report-actions">
              <button type="button" className="button" onClick={close}>
                Close
              </button>
            </div>
          </>
        ) : (
          <form onSubmit={(e) => void send(e)}>
            <fieldset>
              <legend className="muted">What is wrong with it?</legend>
              {REASONS.map((r) => (
                <label key={r.key} className="report-reason">
                  <input type="radio" name="reason" value={r.key} checked={reason === r.key} onChange={() => setReason(r.key)} />
                  {r.label}
                </label>
              ))}
            </fieldset>
            <label className="report-note">
              <span className="muted">Anything to add? (optional)</span>
              <textarea rows={3} maxLength={MAX_NOTE} value={note} onChange={(e) => setNote(e.target.value)} />
            </label>
            {error && (
              <p className="report-error" role="alert">
                {error}
              </p>
            )}
            <div className="report-actions">
              <button type="button" className="button" onClick={close}>
                Cancel
              </button>
              <button type="submit" className="button primary" disabled={!reason || state === "sending"}>
                {state === "sending" ? "Sending…" : "Send report"}
              </button>
            </div>
          </form>
        )}
      </dialog>
    </>
  );
}
