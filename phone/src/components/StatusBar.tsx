import { useContext } from "react";
import { LinkContext, useLink } from "../../../mobile/src/lib/link";
import { offlineLine, offlineSince } from "../../../mobile/src/lib/offline";
import "./StatusBar.css";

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
