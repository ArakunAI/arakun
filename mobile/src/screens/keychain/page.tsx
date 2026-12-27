// What the screens of the keychain share: the page, its paragraphs, the numbers to compare.
import type { ReactNode } from "react";
import { useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import type { AccountClient, SessionToken } from "../../account/client";
import { useAccountCall } from "../../account/useAccountCall";
import type { CloudMachine } from "../../lib/cloud";
import { fontName, useTheme } from "../../theme";
import { Text, toast } from "../../ui";
import { PageHead } from "../PageHead";

export function Page({ title, children }: { title: string; children: ReactNode }) {
  const theme = useTheme();
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title={title} />
      <ScrollView
        keyboardShouldPersistTaps="handled"
        automaticallyAdjustKeyboardInsets
        contentContainerStyle={[styles.fill, { padding: theme.space.xl, gap: theme.space.xxl, paddingBottom: theme.space.xxxl }]}
      >
        {children}
      </ScrollView>
    </SafeAreaView>
  );
}

/** A heading with what it means under it, then what to do about it. */
export function Said({ title, lines, children }: { title?: string; lines: string[]; children?: ReactNode }) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.lg }}>
      {title ? (
        <Text variant="headline" accessibilityRole="header">
          {title}
        </Text>
      ) : null}
      {lines.map((line) => (
        <Text key={line} tone="textSubtle">
          {line}
        </Text>
      ))}
      {children}
    </View>
  );
}

/** Groups of signs to read out or write down, in rows of `row`. A screen reader hears them one group after the other. */
export function Signs({ groups, row, label }: { groups: readonly string[]; row: number; label: string }) {
  const theme = useTheme();
  const rows = Array.from({ length: Math.ceil(groups.length / row) }, (_, i) => groups.slice(i * row, (i + 1) * row));
  return (
    <View
      accessible
      accessibilityLabel={`${label}: ${groups.map((g) => [...g].join(" ")).join(", ")}`}
      style={[styles.signs, { gap: theme.space.md, padding: theme.space.xl, backgroundColor: theme.color.sunk, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg }]}
    >
      {rows.map((r) => (
        <Text key={r.join()} variant="title" style={[styles.sign, { fontFamily: fontName("mono", "500") }]}>
          {r.join("  ")}
        </Text>
      ))}
    </View>
  );
}

/** Runs one thing at a time. What failed is in `failed` until the next one, and in a toast when `aloud`. */
export function useRun(aloud: boolean) {
  const [busy, setBusy] = useState("");
  const [failed, setFailed] = useState("");
  const run = async (what: string, work: () => Promise<unknown>): Promise<boolean> => {
    if (busy) return false;
    setBusy(what);
    setFailed("");
    try {
      await work();
      return true;
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      setFailed(why);
      if (aloud) toast(why);
      return false;
    } finally {
      setBusy("");
    }
  };
  return { busy, failed, run };
}

/** Why what was just tried did not work, read out when it comes. */
export function Problem({ why }: { why: string }) {
  return (
    <View accessibilityLiveRegion="polite" accessibilityRole={why ? "alert" : undefined}>
      {why ? <Text tone="error">{why}</Text> : null}
    </View>
  );
}

const askMachines = (c: AccountClient, t: SessionToken) => c.cloudMachines(t);

/** The account's cloud environments, for their names. None until they are read. */
export function useEnvironments(): CloudMachine[] {
  const { answer } = useAccountCall(askMachines);
  return answer.k === "done" ? (answer.value ?? []) : [];
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  fill: { flexGrow: 1 },
  signs: { alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  sign: { textAlign: "center" },
});
