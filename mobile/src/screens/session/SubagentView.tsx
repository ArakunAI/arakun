// A subagent's transcript, opened from its card: read-only, over the session,
// with a way back to it. A port of the phone page's SubagentView.tsx and the
// session screen's useSubagents.

import { useCallback, useEffect, useMemo, useState } from "react";

import { useLink, type Link } from "../../lib/link";
import type { Session, Subagent, SubagentTranscript } from "../../lib/model";
import { useTheme } from "../../theme";
import { Overlay, Text } from "../../ui";
import { EntryContext, type EntryHandlers } from "./Entry";
import { ranFor, stateLabel, SubagentContext, useTicking, type SubagentHandlers } from "./Subagents";
import { Transcript } from "./Transcript";

/**
 * The session's subagents, and the one whose transcript is open. The
 * computer keeps the open one live until it closes.
 */
export function useSubagents(link: Link, id: string) {
  const [want, setWant] = useState<string | null>(null);
  const list = useLink((st) => st.subagents);
  const entries = useLink((st) => st.session?.entries ?? NONE);
  const watched = useLink((st) => st.subagent);
  const open = want && watched?.id === want ? watched : null;
  // Asked for what comes before `from` of this one; the answer moves `from`.
  const [askedOlder, setAskedOlder] = useState("");

  useEffect(() => {
    if (!want) return;
    link.send({ type: "subagent", session: id, subagent: want });
    return () => link.send({ type: "subagent", session: id });
  }, [link, id, want]);

  const back = useCallback(() => setWant(null), []);
  const from = open?.from ?? 0;
  const loadOlder = useCallback(() => {
    if (!open || from === 0) return;
    setAskedOlder(`${open.id}:${from}`);
    link.send({ type: "entries", session: id, subagent: open.id, from: Math.max(0, from - 50), to: from });
  }, [link, id, open, from]);

  const inSession: SubagentHandlers = useMemo(() => ({ subagents: list, entries, open: null }), [list, entries]);
  const inOpen: SubagentHandlers = useMemo(() => ({ subagents: list, entries: open?.entries ?? NONE, open }), [list, open]);
  return { list, open, onOpen: setWant, inSession, inOpen, back, loadOlder, loadingOlder: !!open && open.from > 0 && askedOlder === `${open.id}:${open.from}` };
}

const NONE: never[] = [];

export interface SubagentViewProps {
  /** The session's agent, to fall back on for a name. */
  agent: string;
  /** From the list; missing when the computer has not listed it (yet). */
  subagent: Subagent | undefined;
  transcript: SubagentTranscript;
  /** The session's, so its entries open what the session's do. */
  handlers: EntryHandlers;
  inOpen: SubagentHandlers;
  loadingOlder: boolean;
  onLoadOlder: () => void;
  onBack: () => void;
}

/** A subagent's transcript over the session, read-only, with a way back. It is drawn by the session's own Transcript. */
export function SubagentView({ agent, subagent: a, transcript: t, handlers, inOpen, loadingOlder, onLoadOlder, onBack }: SubagentViewProps) {
  const theme = useTheme();
  const running = a?.state === "running";
  useTicking(running);
  const name = a?.name || "Subagent";
  // The transcript draws a session; this one has no title or composer.
  const s: Session = useMemo(
    () => ({
      id: t.id,
      title: name,
      agent: name || agent,
      status: running ? "working" : "idle",
      count: t.count,
      from: t.from,
      entries: t.entries,
      permission: null,
      question: null,
      place: "",
    }),
    [t, name, agent, running],
  );
  const empty = !t.loaded ? "Loading…" : t.count ? "" : running ? "Waiting for its first step…" : "Nothing in it.";
  return (
    <Overlay open back closeLabel="Back to the session" title={name} detail={a ? [stateLabel(a.state), ranFor(a)].filter(Boolean).join(" · ") : ""} onClose={onBack}>
      {empty ? (
        <Text tone="textSubtle" style={{ padding: theme.space.xl }}>
          {empty}
        </Text>
      ) : null}
      <EntryContext.Provider value={handlers}>
        <SubagentContext.Provider value={inOpen}>
          <Transcript session={s} loadingOlder={loadingOlder} onLoadOlder={onLoadOlder} pending={null} onHoldBubble={noop} />
        </SubagentContext.Provider>
      </EntryContext.Provider>
    </Overlay>
  );
}

function noop() {}
