import { useContext } from "react";
import { clock } from "../../../mobile/src/lib/format";
import { type Link, LinkContext, useLink } from "../../../mobile/src/lib/link";
import "./StatusBar.css";

// When each link last went down after it had been up, in unix seconds. A link
// that never came up has nothing to have lost: the screen says it is
// connecting instead.
const lost = new WeakMap<Link, { up: boolean; at: number | null }>();

function offlineSince(link: Link | null, connected: boolean): number | null {
  if (!link) return null;
  const seen = lost.get(link) ?? { up: false, at: null };
  if (connected) lost.set(link, { up: true, at: null });
  else if (seen.up && seen.at === null) lost.set(link, { up: true, at: Math.floor(Date.now() / 1000) });
  return connected ? null : (lost.get(link)?.at ?? null);
}

/** What the banner says, or "" while connected or before the first connection. */
export function offlineLine(s: { pcOffline: number | null; host: string }, since: number | null): string {
  if (s.pcOffline) return `Arakun on ${s.host || "the computer"} is away since ${clock(s.pcOffline)}`;
  return since ? `Offline since ${clock(since)}` : "";
}

/**
 * The room under the phone's own status bar, and the offline banner under
 * it: what is on screen stays as it was below, and the banner goes by itself
 * once the link is back. The live region is always there, so a screen
 * reader hears the banner come and go. `note` adds what it means here.
 */
export function StatusBar({ note }: { note?: string }) {
  const link = useContext(LinkContext);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const since = offlineSince(link, connected);
  const line = connected ? "" : offlineLine({ pcOffline, host }, since);
  return (
    <>
      <div className="statusbar" />
      <div className={`offbanner${line ? " on" : ""}`} role="status" aria-live="polite">
        {line ? (
          <>
            <span className="mark needs" aria-hidden="true" />
            <span className="grow">
              <span className="t">{line}</span>
              {note ? <span className="s">{note}</span> : null}
            </span>
          </>
        ) : null}
      </div>
    </>
  );
}
