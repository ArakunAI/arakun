// The changes next to the session, where the window has room for both: the
// files on top, the picked one's diff under them, so a diff can be read while
// the session is answered. A narrower window has them in a sheet (Sheets.tsx).
import { useEffect, useRef, useState, type ComponentRef } from "react";
import { Platform, Pressable, ScrollView, StyleSheet, useWindowDimensions, View } from "react-native";

import type { ClientMessage, Session } from "../../lib/model";
import { useTheme } from "../../theme";
import { Empty, IconButton, Loading, Text, useFinePointer, type PressState } from "../../ui";
import { useSide } from "../pane";
import { Counts } from "./Entry";
import { History } from "./History";
import { DiffList, dirOf, turnLabel, useTurns, type Turn } from "./Sheets";

export const PANEL_WIDTH = 460;
// The sidebar, the panel, and a session between them that still reads well.
const ROOM = 1280;

/** Whether the window has room for the panel. */
export function usePanelRoom(): boolean {
  const { width } = useWindowDimensions();
  return useSide() && width >= ROOM;
}

type File = Turn["files"][number];

// A file by its turn and path, not its place in the list: the list grows while the agent works.
const keyOf = (t: Turn, f: File) => `${t.at ?? ""}:${t.text ?? ""}:${f.path}`;

function FileRow({ f, on, onPress }: { f: File; on: boolean; onPress: () => void }) {
  const theme = useTheme();
  const fine = useFinePointer();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={[f.name, dirOf(f.path)].filter(Boolean).join(", ")}
      accessibilityState={{ selected: on }}
      onPress={onPress}
      style={({ pressed, hovered }: PressState) => [
        styles.line,
        {
          gap: theme.space.md,
          minHeight: fine ? theme.size.input : theme.size.touch,
          paddingHorizontal: theme.space.md,
          borderRadius: theme.radius.md,
          backgroundColor: on ? theme.color.fillSelected : pressed || hovered ? theme.color.fillHover : undefined,
        },
      ]}
    >
      <Text variant="callout" numberOfLines={1} style={styles.shrink}>
        {f.name}
      </Text>
      <Text variant="caption" tone="textSubtle" numberOfLines={1} style={styles.grow}>
        {dirOf(f.path)}
      </Text>
      <Counts added={f.added} removed={f.removed} />
    </Pressable>
  );
}

export interface ChangesPanelProps {
  session: Session;
  send: (m: ClientMessage) => void;
  onClose: () => void;
  /** Opened by a press just now, not left open from the last session: it takes the focus. */
  focus: boolean;
}

export function ChangesPanel({ session: s, send, onClose, focus }: ChangesPanelProps) {
  const theme = useTheme();
  const turns = useTurns(s, send);
  const [picked, setPicked] = useState<string | null>(null);
  const box = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    if (focus && Platform.OS === "web") box.current?.focus();
  }, [focus]);
  useEffect(() => send({ type: "changes", session: s.id }), [send, s.id]);

  const files = (turns ?? []).flatMap((t) => t.files.map((f) => ({ key: keyOf(t, f), f })));
  // The first file until one is picked.
  const shown = files.find((x) => x.key === picked) ?? files[0];
  const wanted = shown ? JSON.stringify(shown.f.diffs) : "";
  useEffect(() => {
    if (wanted) for (const [entry, index] of JSON.parse(wanted) as [number, number][]) send({ type: "diff", session: s.id, entry, index });
  }, [wanted, send, s.id]);

  return (
    <View
      ref={box}
      role="complementary"
      aria-label="Changes"
      tabIndex={Platform.OS === "web" ? -1 : undefined}
      onKeyDown={(e) => {
        if (e.nativeEvent.key === "Escape") onClose();
      }}
      // It takes the focus so Escape works; the ring is for what a key would press.
      style={[styles.panel, { outlineWidth: 0, borderLeftWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }]}
    >
      <View style={[styles.line, { gap: theme.space.md, paddingHorizontal: theme.space.xl, paddingVertical: theme.space.md, borderBottomWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }]}>
        <View style={[styles.grow, { gap: theme.space.xxs }]}>
          <Text variant="headline" accessibilityRole="header">
            Changes
          </Text>
          <Text variant="callout" tone="textFaint">
            Read-only · edit on the computer
          </Text>
        </View>
        <IconButton icon="cancel01" label="Close the changes" onPress={onClose} />
      </View>
      {!turns ? (
        <Loading what="Reading the changes" />
      ) : !files.length ? (
        <ScrollView contentContainerStyle={{ padding: theme.space.md, gap: theme.space.xl }}>
          <Empty icon="checkmark-circle02" title="No files changed" />
          <History session={s} send={send} />
        </ScrollView>
      ) : (
        <>
          <ScrollView style={styles.files} contentContainerStyle={{ padding: theme.space.md, gap: theme.space.xxs }}>
            {turns.map((t, k) => (
              <View key={k} style={{ gap: theme.space.xxs }}>
                {/* One turn needs no heading: it is all there is. */}
                {turns.length > 1 ? (
                  <Text variant="eyebrow" accessibilityRole="header" numberOfLines={1} style={{ paddingHorizontal: theme.space.md, paddingTop: theme.space.md }}>
                    {turnLabel(t)}
                  </Text>
                ) : null}
                {t.files.map((f) => (
                  <FileRow key={f.path} f={f} on={shown?.key === keyOf(t, f)} onPress={() => setPicked(keyOf(t, f))} />
                ))}
              </View>
            ))}
            <View style={{ paddingTop: theme.space.md }}>
              <History session={s} send={send} />
            </View>
          </ScrollView>
          <ScrollView
            key={shown?.key}
            style={[styles.grow, { borderTopWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }]}
            contentContainerStyle={{ padding: theme.space.lg }}
          >
            {shown ? <DiffList diffs={shown.f.diffs} /> : null}
          </ScrollView>
        </>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  panel: { width: PANEL_WIDTH, flexShrink: 0 },
  line: { flexDirection: "row", alignItems: "center" },
  // Its own scroll, so a long list never pushes the diff away.
  files: { flexGrow: 0, flexShrink: 0, maxHeight: "40%" },
  shrink: { flexShrink: 1 },
  grow: { flex: 1, minWidth: 0 },
});
