// A session's subagents: the card a Task or Agent call becomes, and the line
// over the composer while some run in the background. A computer that sends
// no subagents leaves its tool rows as they were. A port of the phone page's
// Subagents.tsx.

import { createContext, useContext, useEffect, useReducer } from "react";
import { View } from "react-native";

import { fmtElapsed, type SessionStatus } from "../../lib/format";
import { answersTo, type Entry, type Subagent, type SubagentTranscript } from "../../lib/model";
import { tokens, useTheme } from "../../theme";
import { Card, Icon, Text } from "../../ui";

/** What a subagent card needs from the screen. */
export interface SubagentHandlers {
  subagents: Subagent[];
  /** The entries the card's latest step is found in. */
  entries: Entry[];
  /** The transcript open, which knows the latest step of its own subagent. */
  open: SubagentTranscript | null;
}

export const SubagentContext = createContext<SubagentHandlers | null>(null);

const LABELS: Record<string, string> = { running: "Working", completed: "Done", failed: "Failed", cancelled: "Stopped" };

/** "Working", "Done", "Failed", "Stopped", as sessions say it. */
export function stateLabel(state: string): string {
  return LABELS[state] ?? state;
}

/** What a running subagent waits on you for, or "" when it works. */
export function asksFor(a: Subagent): string {
  return a.state === "running" && typeof a.asks === "string" ? a.asks.trim() : "";
}

/** "Needs you" while it waits for an answer, else its state. */
export function standingLabel(a: Subagent): string {
  return asksFor(a) ? "Needs you" : stateLabel(a.state);
}

/** How long it ran, or has run so far: "28s", "4m 12s". */
export function ranFor(a: Subagent, now: number = Date.now() / 1000): string {
  if (!a.started) return "";
  const end = a.ended ?? (a.state === "running" ? now : null);
  return end == null ? "" : fmtElapsed(Math.max(0, end - a.started) * 1000);
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

/** One line for what entry `e` does or says. */
function stepLine(e: Entry): string {
  switch (e.type) {
    case "tool":
      return e.command ? `Ran ${str(e.command)}` : str(e.title);
    case "thought":
      return "Thinking";
    case "agent":
      return str(e.text).trim().split("\n")[0] ?? "";
    default:
      return "";
  }
}

/**
 * The subagent's latest step: the end of its transcript when it is open, else
 * the last call made under it in the session (OpenCode's and Droid's Task).
 * Claude's run apart, so their steps are only known once opened.
 */
export function latestStep(a: Subagent, entries: Entry[], open: SubagentTranscript | null): string {
  const list = open && answersTo(a, open.id) ? open.entries : entries.filter((e) => e.type === "tool" && (e.parent === a.call || e.parent === a.id));
  for (let i = list.length - 1; i >= 0; i--) {
    const line = stepLine(list[i]);
    if (line) return line;
  }
  return "";
}

/** A tick each second while `on`, so a running clock moves. */
export function useTicking(on: boolean) {
  const [, tick] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    if (!on) return;
    const t = setInterval(tick, 1000);
    return () => clearInterval(t);
  }, [on]);
}

/** The tool row of a Task or Agent call, as a card that opens its subagent's transcript. */
export function SubagentCard({ a, onSubagent }: { a: Subagent; onSubagent?: (id: string) => void }) {
  const theme = useTheme();
  const h = useContext(SubagentContext);
  const running = a.state === "running";
  useTicking(running);
  const step = h ? latestStep(a, h.entries, h.open) : "";
  const name = a.name || "Subagent";
  const asks = asksFor(a);
  const state = [standingLabel(a), ranFor(a)].filter(Boolean).join(" · ");
  // While it waits, what it asks is the line to read, not what it was told.
  const line = asks || a.task;
  const body = (
    <View style={{ gap: theme.space.xs }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.md }}>
        <Text variant="bodyStrong" numberOfLines={1} style={{ flex: 1 }}>
          {name}
        </Text>
        <Text variant="caption" tone={a.state === "failed" ? "error" : asks ? tokens.status.needsYou : running ? "link" : "textSubtle"}>
          {state}
        </Text>
        {onSubagent ? <Icon name="arrow-right01" size={14} tone="textFaint" /> : null}
      </View>
      {line ? (
        <Text variant="callout" tone="textMuted" numberOfLines={2}>
          {line}
        </Text>
      ) : null}
      {step ? (
        <Text variant="caption" tone="textFaint" numberOfLines={1}>
          {step}
        </Text>
      ) : null}
    </View>
  );
  if (!onSubagent) return <Card>{body}</Card>;
  return (
    <Card onPress={() => onSubagent(a.id)} label={`${name}, ${asks ? `Needs you: ${asks}` : stateLabel(a.state)}. Open its transcript`}>
      {body}
    </Card>
  );
}

/** How many subagents run on once the turn is over, as the desktop footer says it. */
export function backgroundCount(subagents: Subagent[], status: SessionStatus): number {
  return status === "working" ? 0 : subagents.filter((a) => a.state === "running").length;
}

/** Over the composer: subagents left running after the turn was handed back. */
export function BackgroundLine({ subagents, status }: { subagents: Subagent[]; status: SessionStatus }) {
  const theme = useTheme();
  const n = backgroundCount(subagents, status);
  if (!n) return null;
  return (
    <View accessibilityLiveRegion="polite" style={{ paddingHorizontal: theme.space.xl, paddingVertical: theme.space.xs }}>
      <Text variant="caption" tone="textSubtle">
        {n === 1 ? "1 subagent running in the background" : `${n} subagents running in the background`}
      </Text>
    </View>
  );
}
