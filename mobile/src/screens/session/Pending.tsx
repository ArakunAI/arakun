// A sent message shows at once, faded, until the computer's own copy of it
// arrives: each prompt entry after the moment of sending takes one away.
// What was written while the computer was away waits here and goes out once
// it is back, kept on the phone meanwhile. One the computer holds in its
// queue shows there instead. One that never reached a server's session
// stays, marked, to send again or take back. A port of the phone page's
// Pending.tsx.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { StyleSheet, View } from "react-native";

import { claimWaiting, keepWaiting, loadWaiting, sendWaiting } from "../../lib/drafts";
import type { Link } from "../../lib/link";
import type { Entry, Session } from "../../lib/model";
import { useTheme } from "../../theme";
import { Button, Text } from "../../ui";

export interface PendingMessage {
  text: string;
  /** The entry index the computer's copy will have at least. */
  after: number;
  /** Not sent yet: the computer was away. */
  queued: boolean;
  /** This phone's id for the prompt, which the computer names when it did not get there. */
  sent?: string;
  /** Why it did not reach the session; set, it waits for Retry or Take back. */
  failed?: string;
  /** Queued and kept on the phone: it goes out from there, by whichever screen claims it. */
  kept?: boolean;
}

/** A new id for a prompt this phone sends. */
export function sentId(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

/** `all` less those whose copy is among `entries` (from index `from`). */
function settle(all: PendingMessage[], entries: Entry[], from: number): PendingMessage[] {
  const first = all.find((p) => !p.failed);
  if (!first) return all;
  let users = 0;
  entries.forEach((e, i) => {
    if (e.type === "user" && from + i >= first.after) users++;
  });
  if (!users) return all;
  return all.filter((p) => p.failed || users-- <= 0);
}

/** The messages on their way for session `s`, and `add` for a new one. */
export function usePending(link: Link, s: Session) {
  // What waited when the session was left or the app closed waits again.
  const [pending, setPending] = useState<PendingMessage[]>(() =>
    loadWaiting(s.id).map((w) => ({ text: w.text, sent: w.sent, after: s.from + s.entries.length, queued: true, kept: true })),
  );
  // The newest list for the link's events; updaters must not send.
  const now = useRef(pending);
  useLayoutEffect(() => {
    now.current = pending;
  }, [pending]);

  // Settled by the user entries that came in after each was sent. Only news
  // from the computer settles: a message added here is not its own copy. A
  // failed one has no copy coming, so it is not counted.
  const { entries, from, id } = s;
  const [seen, setSeen] = useState(entries);
  if (seen !== entries) {
    setSeen(entries);
    setPending((all) => settle(all, entries, from));
  }

  useEffect(() => {
    // What is kept goes out from the phone's storage, claimed first, so
    // another screen on this session does not send it too; what could not be
    // kept, from here.
    const flush = () => {
      sendWaiting(id, (m) => link.send(m));
      if (!now.current.some((p) => p.queued)) return;
      for (const p of now.current) {
        if (p.queued && !p.kept) link.send({ type: "send", session: id, text: p.text, ...(p.sent ? { sent: p.sent } : {}) });
      }
      // Marked at once, so a second call before the next render sends nothing twice.
      now.current = now.current.map((p) => (p.queued ? { ...p, queued: false } : p));
      setPending((all) => all.map((p) => (p.queued ? { ...p, queued: false } : p)));
    };
    // Opened with the computer already there: nothing more will say it is back.
    if (link.getState().connected) flush();
    return link.subscribeEvents((e) => {
      if (e.type === "unsent") {
        if (e.session !== id) return;
        setPending((all) => all.map((p) => (p.sent === e.sent ? { ...p, failed: e.message || "Not sent" } : p)));
        return;
      }
      if (e.type === "wake-refused") {
        // The environment will not wake: what waited is marked, with the
        // service's reason, to send again or take back into the box.
        claimWaiting(id);
        const failed = (p: PendingMessage) => (p.queued ? { ...p, queued: false, kept: false, sent: p.sent ?? sentId(), failed: e.message } : p);
        now.current = now.current.map(failed);
        setPending((all) => all.map(failed));
        return;
      }
      if (e.type === "linked") flush();
    });
  }, [link, id]);

  const add = (p: PendingMessage) => {
    const kept = p.queued && keepWaiting(id, { text: p.text, sent: p.sent });
    setPending((all) => [...all, kept ? { ...p, kept } : p]);
  };
  // Taken back from the queue: its copy will never come.
  const drop = (text: string) =>
    setPending((all) => {
      const i = all.findIndex((p) => !p.queued && !p.failed && p.text === text);
      return i < 0 ? all : all.filter((_, k) => k !== i);
    });
  // A failed message taken off the list, for Retry or Take back.
  const take = (sent: string) => {
    const p = now.current.find((m) => m.failed && m.sent === sent);
    if (p) setPending((all) => all.filter((m) => m.sent !== sent));
    return p;
  };
  return { pending, add, drop, take };
}

export interface PendingProps {
  pending: PendingMessage[];
  /** What the computer's queue holds, shown over the composer and not here. */
  queued?: string[];
  onRetry: (p: PendingMessage) => void;
  onTakeBack: (p: PendingMessage) => void;
}

/** Under the last entry: what was sent and the computer has not shown yet. */
export function Pending({ pending, queued = [], onRetry, onTakeBack }: PendingProps) {
  const theme = useTheme();
  const held = [...queued];
  const shown = pending.filter((p) => {
    const i = p.queued || p.failed ? -1 : held.indexOf(p.text);
    if (i >= 0) held.splice(i, 1);
    return i < 0;
  });
  return (
    <>
      {shown.map((p, i) => (
        <View key={p.sent ?? i} style={[styles.mine, { gap: theme.space.xs, paddingHorizontal: theme.space.xl, paddingTop: theme.space.lg }]}>
          <View
            style={[
              styles.bubble,
              {
                backgroundColor: theme.color.fillSelected,
                borderRadius: theme.radius.xl,
                paddingVertical: theme.space.md,
                paddingHorizontal: theme.space.lg,
                borderColor: p.failed ? theme.color.error : "transparent",
              },
              !p.failed && styles.faded,
            ]}
          >
            <Text>{p.text}</Text>
          </View>
          {p.failed ? (
            <View style={[styles.line, { gap: theme.space.md }]}>
              <Text variant="caption" tone="error" style={styles.shrink}>
                {p.failed}
              </Text>
              <Button label="Take back" accessibilityLabel={`Take back: ${p.text}`} small kind="outline" onPress={() => onTakeBack(p)} />
              <Button label="Retry" accessibilityLabel={`Retry: ${p.text}`} small kind="outline" onPress={() => onRetry(p)} />
            </View>
          ) : (
            <Text variant="caption" tone="textFaint">
              {p.queued ? "Waiting to send · sends when reconnected" : "Sending…"}
            </Text>
          )}
        </View>
      ))}
    </>
  );
}

const styles = StyleSheet.create({
  mine: { alignItems: "flex-end" },
  bubble: { maxWidth: "88%", borderWidth: StyleSheet.hairlineWidth },
  faded: { opacity: 0.6 },
  line: { flexDirection: "row", alignItems: "center", flexWrap: "wrap", justifyContent: "flex-end" },
  shrink: { flexShrink: 1 },
});
