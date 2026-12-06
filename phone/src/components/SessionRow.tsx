import { useNavigate } from "@tanstack/react-router";
import { useContext } from "react";
import { agoText, type SessionStatus } from "../../../mobile/src/lib/format";
import { Icon } from "../lib/icons";
import { LinkContext } from "../../../mobile/src/lib/link";
import type { InboxSession } from "../../../mobile/src/lib/model";
import { useMuted } from "../../../mobile/src/lib/mute";
import { agentName } from "../../../mobile/src/lib/places";
import { asksLine } from "../../../mobile/src/lib/sessions";
import { openSession } from "../../../mobile/src/lib/start";
import "./SessionRow.css";

/** Who runs a session, as a tile: Claude's mark, the cloud for Workers AI, else the agent's first letter. */
export function AgentAvatar({ agent }: { agent?: string }) {
  const a = String(agent || "").toLowerCase();
  if (a.includes("claude"))
    return (
      <span className="av claude">
        <Icon name="claude" size={20} />
      </span>
    );
  if (a.includes("workers"))
    return (
      <span className="av">
        <Icon name="cloud" size={20} />
      </span>
    );
  return <span className="av">{(a[0] || "?").toUpperCase()}</span>;
}

/** Opens a session from a list: through the link first, so the screen finds it open. */
export function useOpenSession(): (id: string) => void {
  const link = useContext(LinkContext);
  const navigate = useNavigate();
  return (id) => {
    if (link) openSession(link, id);
    void navigate({ to: "/s/$session", params: { session: id } });
  };
}

/** A session's mark as docs/design.md "Status" draws it; done has none. The word goes next to it. */
export function StatusMark({ status }: { status: SessionStatus }) {
  const kind = { working: "working", needs_input: "needs", error: "failed", idle: "" }[status];
  return kind ? <span className={`mark ${kind}`} aria-hidden="true" /> : null;
}

/** The line under a row's title: the state's word first, then what it asks, who runs it or when. */
export function rowLine(s: InboxSession): string {
  const agent = s.agent ? agentName(s.agent) : "";
  const when = agoText(s.updated ?? 0);
  switch (s.status ?? "idle") {
    case "needs_input":
      return ["Needs you", asksLine(s)].filter(Boolean).join(" · ");
    case "working":
      return ["Working", agent].filter(Boolean).join(" · ");
    case "error":
      return [agent, when].filter(Boolean).join(" · ");
    default:
      return ["Done", when].filter(Boolean).join(" · ");
  }
}

/** A session in the list: its mark and title, "Failed" when it failed, and its line. */
export function SessionRow({ s }: { s: InboxSession }) {
  const openRow = useOpenSession();
  const muted = useMuted().includes(s.id);
  const status = s.status ?? "idle";
  return (
    <button type="button" className={`srow ${status}`} onClick={() => openRow(s.id)}>
      <span className="sline">
        <StatusMark status={status} />
        <span className="t">{s.title || "Untitled session"}</span>
        {muted ? (
          <span className="muted" role="img" aria-label="Muted">
            <Icon name="bell-off" size={12} />
          </span>
        ) : null}
        {status === "error" ? <span className="fword">Failed</span> : null}
      </span>
      <span className="s">{rowLine(s)}</span>
    </button>
  );
}
