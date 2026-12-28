// All of an automation the session asks about: what starts it, every step with
// its prompt or command in full, where it runs and what allowing it means. It
// runs later with nobody watching, so nothing here is cut. When long it scrolls
// inside the card, which keeps the answers under it in reach.

import { useState } from "react";
import { ScrollView, StyleSheet, useWindowDimensions, View } from "react-native";

import type { AutomationAsked } from "../../lib/automations";
import { useTheme } from "../../theme";
import { Text } from "../../ui";

// A finger rarely stops on the last pixel.
const NEAR_END = 8;

export function AutomationAsk({ asked: a }: { asked: AutomationAsked }) {
  const theme = useTheme();
  const { height } = useWindowDimensions();
  const [room, setRoom] = useState(0);
  const [content, setContent] = useState(0);
  const [at, setAt] = useState(0);
  const more = room > 0 && content - room - at > NEAR_END;
  return (
    <View style={{ gap: theme.space.sm }}>
      <ScrollView
        testID="automation-asked"
        style={{ maxHeight: height * 0.4 }}
        contentContainerStyle={{ gap: theme.space.md, paddingBottom: theme.space.xs }}
        keyboardShouldPersistTaps="handled"
        persistentScrollbar
        scrollEventThrottle={64}
        onLayout={(e) => setRoom(e.nativeEvent.layout.height)}
        onContentSizeChange={(_, h) => setContent(h)}
        onScroll={(e) => setAt(e.nativeEvent.contentOffset.y)}
      >
        <View style={{ gap: theme.space.xs }}>
          <Text variant="callout" tone="textMuted">
            {a.title}
          </Text>
          <Text variant="bodyStrong">{a.name}</Text>
        </View>
        <View style={{ gap: theme.space.md, backgroundColor: theme.color.sunk, borderRadius: theme.radius.md, padding: theme.space.md }}>
          {a.lines.map((l, i) => (
            <View key={i} style={{ gap: theme.space.xxs }}>
              <Text variant="eyebrow" tone="textSubtle">
                {l.word}
              </Text>
              <Text variant="callout" selectable>
                {l.text}
              </Text>
            </View>
          ))}
        </View>
        {a.facts.map((f) => (
          <View key={f.label} style={[styles.fact, { columnGap: theme.space.md }]}>
            <Text variant="callout" tone="textSubtle">
              {f.label}
            </Text>
            <Text variant="callout" style={styles.value}>
              {f.value}
            </Text>
          </View>
        ))}
        {a.note ? (
          <Text variant="caption" tone="textMuted">
            {a.note}
          </Text>
        ) : null}
      </ScrollView>
      {/* The line stays when the end is reached, so the answers don't jump under a thumb. */}
      {content > room + NEAR_END ? (
        <Text variant="caption" tone="attention" style={!more && styles.gone} aria-hidden={!more}>
          Scroll to read all of it
        </Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  fact: { flexDirection: "row", flexWrap: "wrap" },
  value: { flexShrink: 1 },
  gone: { opacity: 0 },
});
