// Plan limits: how much of each agent's plan the computer reads as used, a
// card per agent and a bar per window, as the phone page's Usage screen
// (phone/src/routes/usage.tsx) has them.
import { agentMark } from "../lib/places";
import { useContext, useEffect } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { usePicked } from "../account/picked";
import { ago } from "../lib/format";
import { LinkContext, useLink } from "../lib/link";
import { connecting } from "../lib/sessions";
import { useTheme, type Theme } from "../theme";
import { Card, IconButton, Loading, Text } from "../ui";
import { PageHead } from "./PageHead";

interface Limit {
  label: string;
  percent: number;
  detail?: string;
}

export interface AgentUsage {
  agent: string;
  name: string;
  plan?: string;
  signed_in?: boolean;
  rows?: Limit[];
  idle?: string[];
  balance?: string;
  note?: string;
  tone?: string;
  at?: number;
}

/** The bar's color: the text's, until the window is nearly or fully used. */
export function barTone(pct: number): "full" | "high" | "calm" {
  if (pct >= 100) return "full";
  if (pct >= 70) return "high";
  return "calm";
}

function barColor(theme: Theme, pct: number): string {
  const tone = barTone(pct);
  return tone === "full" ? theme.color.error : tone === "high" ? theme.color.attention : theme.color.textMuted;
}

/** Two letters for the agent: a computer newer than this app may send one it has no drawing for, and one letter made Claude Code and Codex the same. */
function Mark({ a }: { a: AgentUsage }) {
  const theme = useTheme();
  return (
    <View
      testID={`mark-${a.agent}`}
      style={[styles.mark, { width: theme.space.xl, height: theme.space.xl, borderRadius: theme.radius.sm, backgroundColor: theme.color.fillSelected }]}
    >
      <Text variant="caption" tone="textMuted">
        {agentMark(a.name || a.agent)}
      </Text>
    </View>
  );
}

function UsageCard({ a }: { a: AgentUsage }) {
  const theme = useTheme();
  const head = (sub: string | undefined) => (
    <View style={[styles.line, { gap: theme.space.md }]}>
      <Mark a={a} />
      <View style={styles.grow}>
        <Text variant="bodyStrong" accessibilityRole="header">
          {a.name}
        </Text>
        {sub ? (
          <Text variant="callout" tone="textSubtle">
            {sub}
          </Text>
        ) : null}
      </View>
    </View>
  );
  const noteTone = a.tone === "warn" ? "attention" : a.tone === "danger" ? "error" : "textFaint";
  return (
    <Card>
      <View testID="usage-card" style={{ gap: theme.space.lg, paddingVertical: theme.space.md }}>
        {head(a.signed_in ? a.plan : "Not signed in")}
        {a.signed_in
          ? (a.rows || []).map((r) => (
              <View key={r.label} style={{ gap: theme.space.sm }}>
                <View style={[styles.line, { gap: theme.space.md }]}>
                  <Text variant="callout" tone="textMuted" numberOfLines={1} style={styles.grow}>
                    {r.label}
                  </Text>
                  <Text variant="caption" tone="textSubtle">
                    {`${r.percent}%${r.detail ? ` · ${r.detail}` : ""}`}
                  </Text>
                </View>
                <View
                  accessible
                  accessibilityRole="progressbar"
                  accessibilityLabel={r.label}
                  accessibilityValue={{ min: 0, max: 100, now: Math.min(100, r.percent) }}
                  style={[styles.track, { height: theme.space.sm, borderRadius: theme.space.sm, backgroundColor: theme.color.fillSelected }]}
                >
                  <View
                    testID={`fill-${barTone(r.percent)}`}
                    style={{ width: `${Math.min(100, Math.max(0, r.percent))}%`, height: "100%", borderRadius: theme.space.sm, backgroundColor: barColor(theme, r.percent) }}
                  />
                </View>
              </View>
            ))
          : null}
        {a.signed_in && a.balance ? (
          <View style={[styles.line, { gap: theme.space.md }]}>
            <Text variant="callout" tone="textSubtle" style={styles.grow}>
              Extra usage balance
            </Text>
            <Text variant="callout" tone="textMuted">
              {a.balance}
            </Text>
          </View>
        ) : null}
        {a.signed_in && a.idle?.length ? (
          <Text variant="caption" tone="textFaint">
            {`Not active: ${a.idle.join(", ")}`}
          </Text>
        ) : null}
        {a.note ? (
          <Text variant="caption" tone={a.signed_in ? noteTone : "textFaint"}>
            {a.note}
          </Text>
        ) : null}
      </View>
    </Card>
  );
}

export function Usage() {
  const theme = useTheme();
  const link = useContext(LinkContext);
  const usage = useLink((s) => s.usage);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const through = usePicked();
  // A link that is not up drops the ask, so ask again once connected.
  useEffect(() => {
    if (connected) link?.send({ type: "usage" });
  }, [link, connected]);
  // Looking at the page keeps the numbers fresh: the computer reads them again when they are stale.
  useEffect(() => {
    if (!connected) return;
    const every = setInterval(() => link?.send({ type: "usage" }), 60_000);
    return () => clearInterval(every);
  }, [link, connected]);

  const agents = (usage?.agents || []) as AgentUsage[];
  const at = Math.max(0, ...agents.map((a) => a.at || 0));
  const when = ago(at);
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title="Plan limits" place>
        <IconButton icon="refresh01" label="Refresh" onPress={() => link?.send({ type: "usage" })} />
      </PageHead>
      <ScrollView contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.lg, paddingBottom: theme.space.xxxl }}>
        {usage ? (
          <>
            {agents.map((a) => (
              <UsageCard a={a} key={a.agent} />
            ))}
            <Text variant="caption" tone="textFaint">
              {`Read from the agents' own bookkeeping on the computer, same as the sidebar in Arakun.${at ? ` Updated ${when}${when === "now" ? "" : " ago"}.` : ""}`}
            </Text>
          </>
        ) : (
          <Loading what={connected ? "Reading plan limits" : connecting({ pcOffline, host }, through?.name)} />
        )}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  mark: { alignItems: "center", justifyContent: "center" },
  track: { overflow: "hidden" },
});
