// A swarm on the session screen. Under a captain's header: its workers,
// counted, which opens them as cards. Under a worker's: its captain. The
// computer's Session tab lists a swarm the same way.

import { useMemo, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";

import { agoText } from "../../lib/format";
import { useLink } from "../../lib/link";
import type { InboxSession } from "../../lib/model";
import { agentName } from "../../lib/places";
import { asksLine } from "../../lib/sessions";
import { captainOf, workersLine, workersOf } from "../../lib/swarm";
import { tokens, useTheme, type Colors } from "../../theme";
import { Card, Icon, Sheet, Text, type IconName, type PressState } from "../../ui";
import { placeLine } from "../SessionList";

type Status = NonNullable<InboxSession["status"]>;

// The order of the computer's Swarm section: what needs you, what works, what failed, what is done.
const ORDER: Status[] = ["needs_input", "working", "error", "idle"];
const WORD: Record<Status, string> = { needs_input: "Needs you", working: "Working", error: "Failed", idle: "Done" };
const TONE: Record<Status, keyof Colors> = { needs_input: tokens.status.needsYou, working: "link", error: "error", idle: "textSubtle" };

const titleOf = (s: InboxSession) => s.title || "Untitled session";

/** A captain's workers as its screen lists them: the ones that need you first. */
export function inOrder(workers: InboxSession[]): InboxSession[] {
  const rank = (w: InboxSession) => ORDER.indexOf(w.status ?? "idle");
  return [...workers].sort((a, b) => rank(a) - rank(b));
}

/** A worker's state, and when it ended once it has: "Working", "Done · 2m ago". */
export function workerState(w: InboxSession, now?: number): string {
  const status = w.status ?? "idle";
  const ended = status === "idle" || status === "error";
  return [WORD[status], ended && w.updated ? agoText(w.updated, now) : ""].filter(Boolean).join(" · ");
}

/** Under a worker's title: what it asks, else who runs it and where. */
export function workerLine(w: InboxSession): string {
  return (w.status === "needs_input" && asksLine(w)) || [w.agent ? agentName(w.agent) : "", placeLine(w)].filter(Boolean).join(" · ");
}

/** A worker, as the card a subagent has: its title, its state and what it asks or where it runs. It opens the worker's session. */
export function WorkerCard({ w, onOpen }: { w: InboxSession; onOpen: (id: string) => void }) {
  const theme = useTheme();
  const title = titleOf(w);
  const state = workerState(w);
  const line = workerLine(w);
  return (
    <Card onPress={() => onOpen(w.id)} label={`${title}, ${[state, line].filter(Boolean).join(", ")}. Open its session`}>
      <View style={{ gap: theme.space.xs }}>
        <View style={[styles.line, { gap: theme.space.md }]}>
          <Text variant="bodyStrong" numberOfLines={1} style={styles.grow}>
            {title}
          </Text>
          <Text variant="caption" tone={TONE[w.status ?? "idle"]}>
            {state}
          </Text>
          <Icon name="arrow-right01" size={14} tone="textFaint" />
        </View>
        {line ? (
          <Text variant="callout" tone="textMuted" numberOfLines={2}>
            {line}
          </Text>
        ) : null}
      </View>
    </Card>
  );
}

/** One line under the header that opens something: a helm, what it says, and an arrow. */
function HeadLink({ words, label, arrow, expanded, onPress }: { words: string; label: string; arrow: IconName; expanded?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={expanded === undefined ? undefined : { expanded }}
      onPress={onPress}
      hitSlop={theme.space.md}
      style={({ pressed, hovered }: PressState) => [styles.line, styles.link, { gap: theme.space.xs }, (pressed || hovered) && styles.lit]}
    >
      <Icon name="steering" size={12} tone="textSubtle" />
      <Text variant="caption" tone="textSubtle" numberOfLines={1} style={styles.shrink}>
        {words}
      </Text>
      <Icon name={arrow} size={12} tone="textFaint" />
    </Pressable>
  );
}

/**
 * Under the header of session `id`: its captain when an agent started it, and
 * its workers when it started some. Nothing for a session of no swarm.
 * `onOpen` goes to another session.
 */
export function SwarmLinks({ id, onOpen }: { id: string; onOpen: (id: string) => void }) {
  const theme = useTheme();
  const inbox = useLink((st) => st.inbox);
  const captain = useMemo(() => captainOf(inbox, id), [inbox, id]);
  const workers = useMemo(() => inOrder(workersOf(inbox, id)), [inbox, id]);
  const [open, setOpen] = useState(false);
  if (!captain && !workers.length) return null;
  const count = workersLine(workers);
  const go = (to: string) => {
    setOpen(false);
    onOpen(to);
  };
  return (
    <View style={[styles.line, styles.wrap, { columnGap: theme.space.xl, rowGap: theme.space.sm, paddingHorizontal: theme.space.xl, paddingVertical: theme.space.sm }]}>
      {captain ? <HeadLink words={`Worker of ${titleOf(captain)}`} label={`Worker of ${titleOf(captain)}. Open its captain`} arrow="arrow-right01" onPress={() => go(captain.id)} /> : null}
      {workers.length ? <HeadLink words={count} label={`${count}. Show them`} arrow="arrow-down01" expanded={open} onPress={() => setOpen(true)} /> : null}
      <Sheet open={open} title="Workers" onClose={() => setOpen(false)}>
        {open ? (
          <View style={{ gap: theme.space.sm }}>
            {workers.map((w) => (
              <WorkerCard key={w.id} w={w} onOpen={go} />
            ))}
          </View>
        ) : null}
      </Sheet>
    </View>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  wrap: { flexWrap: "wrap" },
  link: { maxWidth: "100%" },
  lit: { opacity: 0.7 },
  grow: { flex: 1, minWidth: 0 },
  shrink: { flexShrink: 1, minWidth: 0 },
});
